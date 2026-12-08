//! The in-process AniCraft MCP Streamable HTTP server. A GUI client connects directly to
//! `http://127.0.0.1:<port>/mcp`; no command-line process or private TCP protocol is involved.
//! Tool execution is delegated to the GUI frame loop through `Server::try_recv`.
//!
//! This module also retains an optional HTTP MCP client for the headless CLI's `--bridge` mode.

use crate::mcp;
use anicraft_engine::access::Roots;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

pub const DEFAULT_PORT: u16 = 9878;
/// The maximum size of a single MCP HTTP request. Larger SVG payloads use the upload tools.
pub const MAX_BODY: usize = 4 * 1024 * 1024;
pub const MAX_CONNECTIONS: usize = 16;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const GRACE: Duration = Duration::from_secs(10);
pub const FIRST_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
pub const TOKEN_ENV: &str = "ANICRAFT_CONTROL_TOKEN";
pub const FILE_ENV: &str = "ANICRAFT_CONTROL_FILE";
pub const PORT_ENV: &str = "ANICRAFT_CONTROL_PORT";
pub const CONTROL_FILE: &str = "control.json";
pub const MCP_PATH: &str = "/mcp";
pub const MCP_VERSION: &str = "2025-11-25";
const HTTP_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_HEADER_LINE: usize = 8192;
const MAX_HEADERS: usize = 16 * 1024;
const MAX_RESPONSE: usize = 16 * 1024 * 1024;

pub fn settings_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        env("APPDATA").map(|p| p.join("AniCraft"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|p| p.join("Library").join("Application Support").join("AniCraft"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).map(|p| p.join("anicraft"))
    }
}

pub fn control_file() -> Option<PathBuf> {
    std::env::var_os(FILE_ENV).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| settings_dir().map(|d| d.join(CONTROL_FILE)))
}

pub fn token_from_env() -> Option<String> {
    std::env::var(TOKEN_ENV).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && t.bytes().all(|b| (0x21..=0x7e).contains(&b)))
}

pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random numbers from the system: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn parse_port(s: &str) -> Result<u16, String> {
    match s.trim().parse::<u16>() {
        Ok(p) if p > 0 => Ok(p),
        _ => Err(format!("'{s}' is not a port: use a number from 1 to 65535, such as {DEFAULT_PORT}")),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ControlFile {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
}

impl ControlFile {
    pub fn to_json(&self) -> Value {
        json!({"port": self.port, "token": self.token, "pid": self.pid, "version": self.version,
            "transport": "streamable-http", "endpoint": format!("http://127.0.0.1:{}{MCP_PATH}", self.port),
            "protocolVersion": MCP_VERSION})
    }
    pub fn parse(text: &str) -> Result<ControlFile, String> {
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{CONTROL_FILE} is not JSON: {e}"))?;
        let token = v.get("token").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(|| format!("{CONTROL_FILE} has no token"))?;
        let port = v.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).ok_or_else(|| format!("{CONTROL_FILE} has no port"))?;
        let pid = v.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
        let version = v.get("version").and_then(Value::as_str).unwrap_or("").to_string();
        Ok(ControlFile { port, token: token.to_string(), pid, version })
    }
}

/// Constant-time comparison, including a refusal for an empty expected token.
pub fn token_matches(given: Option<&str>, expected: &str) -> bool {
    let Some(given) = given else { return false };
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    a.len() == b.len() && !b.is_empty() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub const BUSY: &str = "AniCraft was busy for 60 s, so this MCP call was not run. Try again.";

pub struct Request {
    pub name: String,
    pub arguments: Value,
    roots: Arc<Roots>,
    deadline: Instant,
    reply: Sender<Result<Value, String>>,
}

impl Request {
    pub fn changes_document(&self) -> bool { mcp::tool_changes_document(&self.name) }
    pub fn expired(&self) -> bool { Instant::now() >= self.deadline }
    pub fn run<H: mcp::Host + ?Sized>(self, host: &mut H) {
        let result = if self.expired() { Err(BUSY.to_string()) } else { mcp::call_tool_in(host, &self.name, &self.arguments, Some(&self.roots)) };
        let _ = self.reply.send(result);
    }
    pub fn refuse(self, why: &str) { let _ = self.reply.send(Err(why.to_string())); }
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct Server {
    pub port: u16,
    rx: Receiver<Request>,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port)), Duration::from_secs(1));
    }
}

impl Server {
    pub fn try_recv(&self) -> Option<Request> { self.rx.try_recv().ok() }
}

pub fn listen(port: u16, token: String, wake: Wake) -> std::io::Result<Server> {
    listen_with(port, token, wake, FIRST_REQUEST_TIMEOUT)
}

pub fn listen_with(port: u16, token: String, wake: Wake, first_request: Duration) -> std::io::Result<Server> {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
    let port = listener.local_addr()?.port();
    let (tx, rx) = channel();
    let token: Arc<str> = token.into();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new().name("anicraft-mcp-http".into()).spawn(move || accept_loop(&listener, &token, &tx, &wake, &stopped, first_request))?;
    Ok(Server { port, rx, stop })
}

fn accept_loop(listener: &TcpListener, token: &Arc<str>, tx: &Sender<Request>, wake: &Wake, stop: &AtomicBool, first_request: Duration) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) { return; }
        let Ok(stream) = stream else { continue };
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (token, tx, wake, active2) = (token.clone(), tx.clone(), wake.clone(), active.clone());
        let spawned = std::thread::Builder::new().name("anicraft-mcp-conn".into()).spawn(move || {
            serve_http(stream, &token, &tx, &wake, first_request);
            active2.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() { active.fetch_sub(1, Ordering::SeqCst); }
    }
}

/// The automation roots for a tool call, transmitted as MCP `_meta["anicraft/roots"]`.
/// When absent, no filesystem access is allowed; inline VectorCraft SVG needs no roots.
pub fn parse_roots(v: Option<&Value>) -> Result<Roots, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(Roots::none()) };
    let bad = || "anicraft/roots must be {\"read\": [folder, …], \"write\": folder} with absolute paths".to_string();
    if !v.is_object() { return Err(bad()); }
    let absolute = |v: &Value| v.as_str().map(PathBuf::from).filter(|p| p.is_absolute()).ok_or_else(bad);
    let read = match v.get("read") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(absolute).collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(bad()),
    };
    let write = match v.get("write") {
        None | Some(Value::Null) => None,
        Some(w) => Some(absolute(w)?),
    };
    Roots::new(&read, write.as_deref())
}

#[derive(Debug)]
struct HttpRequest {
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

#[derive(Debug)]
struct HttpFailure { status: u16, message: String }

impl HttpFailure {
    fn new(status: u16, message: impl Into<String>) -> Self { Self { status, message: message.into() } }
}

fn read_http_line<R: BufRead>(reader: &mut R) -> Result<String, HttpFailure> {
    let mut line = Vec::new();
    let n = reader.take((MAX_HEADER_LINE + 2) as u64).read_until(b'\n', &mut line).map_err(|_| HttpFailure::new(400, "incomplete HTTP headers"))?;
    if n == 0 || line.last() != Some(&b'\n') || n > MAX_HEADER_LINE + 1 { return Err(HttpFailure::new(431, "HTTP header line too long")); }
    line.pop();
    if line.last() == Some(&b'\r') { line.pop(); }
    String::from_utf8(line).map_err(|_| HttpFailure::new(400, "HTTP headers must be ASCII/UTF-8"))
}

fn read_http(reader: &mut BufReader<TcpStream>, port: u16, token: &str) -> Result<HttpRequest, HttpFailure> {
    let first = read_http_line(reader)?;
    let words: Vec<_> = first.split(' ').collect();
    if words.len() != 3 || words[2] != "HTTP/1.1" { return Err(HttpFailure::new(400, "HTTP/1.1 required")); }
    let (method, path) = (words[0].to_string(), words[1].to_string());
    let mut headers = BTreeMap::new();
    let mut total = first.len();
    loop {
        let line = read_http_line(reader)?;
        total += line.len() + 2;
        if total > MAX_HEADERS { return Err(HttpFailure::new(431, "HTTP headers too large")); }
        if line.is_empty() { break; }
        let Some((k, v)) = line.split_once(':') else { return Err(HttpFailure::new(400, "malformed HTTP header")) };
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { return Err(HttpFailure::new(400, "invalid HTTP header name")); }
        if headers.insert(k.to_ascii_lowercase(), v.trim().to_string()).is_some() { return Err(HttpFailure::new(400, "duplicate HTTP header")); }
    }
    let host = headers.get("host").map(String::as_str).unwrap_or_default().to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return Err(HttpFailure::new(403, "loopback Host required"));
    }
    if let Some(origin) = headers.get("origin") {
        let origin = origin.to_ascii_lowercase();
        if origin != format!("http://127.0.0.1:{port}") && origin != format!("http://localhost:{port}") {
            return Err(HttpFailure::new(403, "Origin not allowed"));
        }
    }
    if path != MCP_PATH { return Err(HttpFailure::new(404, "MCP endpoint is /mcp")); }
    let bearer = headers.get("authorization").and_then(|v| v.strip_prefix("Bearer "));
    if !token_matches(bearer, token) { return Err(HttpFailure::new(401, "Unauthorized")); }
    if method != "POST" { return Err(HttpFailure::new(405, "only POST is supported; SSE GET is not available")); }
    let ct = headers.get("content-type").map(|v| v.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()).unwrap_or_default();
    if ct != "application/json" { return Err(HttpFailure::new(415, "Content-Type: application/json required")); }
    let accept = headers.get("accept").map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    if !accept.contains("application/json") || !accept.contains("text/event-stream") {
        return Err(HttpFailure::new(406, "Accept must include application/json and text/event-stream"));
    }
    // The desktop always receives bounded, complete requests, not streaming request bodies.
    // MCP clients normally send Content-Length; chunked HTTP requests are also supported.
    let chunked = headers.get("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    if headers.contains_key("transfer-encoding") && !chunked { return Err(HttpFailure::new(400, "unsupported Transfer-Encoding")); }
    if chunked && headers.contains_key("content-length") { return Err(HttpFailure::new(400, "conflicting HTTP body lengths")); }
    let body = if chunked {
        read_chunked(reader)?
    } else {
        let len = headers.get("content-length").ok_or_else(|| HttpFailure::new(411, "Content-Length required"))?
            .parse::<usize>().map_err(|_| HttpFailure::new(400, "bad Content-Length"))?;
        if len > MAX_BODY { return Err(HttpFailure::new(413, "MCP request exceeds 4 MiB; use chunked SVG upload tools")); }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).map_err(|_| HttpFailure::new(400, "incomplete HTTP body"))?;
        body
    };
    Ok(HttpRequest { headers, body })
}

fn read_chunked(reader: &mut BufReader<TcpStream>) -> Result<Vec<u8>, HttpFailure> {
    let mut out = Vec::new();
    loop {
        let line = read_http_line(reader)?;
        let hex = line.split(';').next().unwrap_or_default();
        let n = usize::from_str_radix(hex, 16).map_err(|_| HttpFailure::new(400, "invalid chunk length"))?;
        if n == 0 {
            // Trailer fields are not used; consume them under the same bounded header policy.
            let mut total = 0;
            loop {
                let trailer = read_http_line(reader)?;
                total += trailer.len() + 2;
                if total > MAX_HEADERS { return Err(HttpFailure::new(431, "trailers too large")); }
                if trailer.is_empty() { return Ok(out); }
            }
        }
        if n > MAX_BODY.saturating_sub(out.len()) { return Err(HttpFailure::new(413, "MCP request exceeds 4 MiB")); }
        let old = out.len();
        out.resize(old + n, 0);
        reader.read_exact(&mut out[old..]).map_err(|_| HttpFailure::new(400, "incomplete HTTP chunk"))?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).map_err(|_| HttpFailure::new(400, "incomplete HTTP chunk delimiter"))?;
        if crlf != *b"\r\n" { return Err(HttpFailure::new(400, "invalid HTTP chunk delimiter")); }
    }
}

fn respond(out: &mut TcpStream, status: u16, body: Option<&Value>) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK", 202 => "Accepted", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden",
        404 => "Not Found", 405 => "Method Not Allowed", 406 => "Not Acceptable", 411 => "Length Required",
        413 => "Content Too Large", 415 => "Unsupported Media Type", 431 => "Request Header Fields Too Large",
        500 => "Internal Server Error", 503 => "Service Unavailable", _ => "Error",
    };
    let data = body.map(Value::to_string).unwrap_or_default();
    write!(out, "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n", data.len())?;
    if status == 401 { write!(out, "WWW-Authenticate: Bearer\r\n")?; }
    if status == 405 { write!(out, "Allow: POST\r\n")?; }
    write!(out, "\r\n{data}")?;
    out.flush()
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message.into()}})
}

fn rpc_ok(id: Value, result: Value) -> Value { json!({"jsonrpc":"2.0", "id":id, "result":result}) }

fn dispatch_rpc(req: &Value, tx: &Sender<Request>, wake: &Wake) -> Option<Value> {
    let Some(obj) = req.as_object() else { return Some(rpc_error(Value::Null, -32600, "JSON-RPC request must be an object")) };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_error(obj.get("id").cloned().unwrap_or(Value::Null), -32600, "jsonrpc must be 2.0"));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else { return Some(rpc_error(Value::Null, -32600, "missing method")) };
    let Some(id) = obj.get("id").cloned() else {
        // MCP notifications never receive responses or execute tools.
        return None;
    };
    if !id.is_string() && !id.is_number() { return Some(rpc_error(Value::Null, -32600, "invalid request id")); }
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = HTTP_VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(MCP_VERSION);
            json!({"protocolVersion":version, "capabilities":{"tools":{"listChanged":false}},
                "serverInfo":{"name":"anicraft", "title":"AniCraft", "version":env!("CARGO_PKG_VERSION")},
                "instructions":mcp::INSTRUCTIONS})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":mcp::tools()}),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else { return Some(rpc_error(id, -32602, "tools/call requires name")) };
            let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !arguments.is_object() { return Some(rpc_error(id, -32602, "tool arguments must be an object")); }
            let roots = match parse_roots(params.get("_meta").and_then(|v| v.get("anicraft/roots"))) {
                Ok(r) => Arc::new(r), Err(e) => return Some(rpc_error(id, -32602, e)),
            };
            let (reply, rx) = channel();
            let request = Request { name: name.to_string(), arguments, roots, deadline: Instant::now() + REQUEST_TIMEOUT, reply };
            if tx.send(request).is_err() { return Some(rpc_error(id, -32000, "AniCraft is closing")); }
            wake();
            match rx.recv_timeout(REQUEST_TIMEOUT + GRACE) {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => return Some(rpc_error(id, -32602, e)),
                Err(RecvTimeoutError::Timeout) => return Some(rpc_error(id, -32000, "AniCraft did not answer; check operation status before retrying")),
                Err(RecvTimeoutError::Disconnected) => return Some(rpc_error(id, -32000, "AniCraft closed")),
            }
        }
        _ => return Some(rpc_error(id, -32601, format!("method not found: {method}"))),
    };
    Some(rpc_ok(id, result))
}

fn serve_http(mut stream: TcpStream, token: &str, tx: &Sender<Request>, wake: &Wake, first_request: Duration) {
    let _ = stream.set_read_timeout(Some(first_request));
    let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT + GRACE + Duration::from_secs(5)));
    let Ok(read_half) = stream.try_clone() else { return };
    let port = stream.local_addr().map(|a| a.port()).unwrap_or(DEFAULT_PORT);
    let mut reader = BufReader::new(read_half);
    let req = match read_http(&mut reader, port, token) {
        Ok(req) => req,
        Err(e) => { let _ = respond(&mut stream, e.status, Some(&rpc_error(Value::Null, -32600, e.message))); return; }
    };
    let Some(v) = serde_json::from_slice::<Value>(&req.body).ok() else {
        let _ = respond(&mut stream, 400, Some(&rpc_error(Value::Null, -32700, "invalid JSON")));
        return;
    };
    if let Some(v) = req.headers.get("mcp-protocol-version") {
        if !HTTP_VERSIONS.contains(&v.as_str()) {
            let _ = respond(&mut stream, 400, Some(&rpc_error(Value::Null, -32600, "unsupported MCP-Protocol-Version")));
            return;
        }
    }
    let response = dispatch_rpc(&v, tx, wake);
    let status = if response.is_some() { 200 } else { 202 };
    let _ = respond(&mut stream, status, response.as_ref());
}

/// Parses a loopback-only MCP endpoint for the optional stdio CLI HTTP client.
pub fn parse_bridge_target(s: &str) -> Result<SocketAddr, String> {
    let s = s.trim();
    let (host, port) = match s.rsplit_once(':') { Some((h, p)) => (h, p), None => ("127.0.0.1", s) };
    if !matches!(host, "127.0.0.1" | "localhost") { return Err("MCP control accepts only 127.0.0.1 or localhost".into()); }
    Ok(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, parse_port(port)?)))
}

pub fn find_token(env: Option<String>, file: Option<&Path>) -> Result<String, String> {
    if let Some(t) = env { return Ok(t); }
    let Some(file) = file else { return Err(not_running(None)) };
    match std::fs::read_to_string(file) {
        Ok(text) => ControlFile::parse(&text).map(|c| c.token),
        Err(_) => Err(not_running(None)),
    }
}

fn not_running(port: Option<u16>) -> String {
    format!("AniCraft is not open with MCP control enabled. Set {PORT_ENV}={} and start AniCraft.", port.unwrap_or(DEFAULT_PORT))
}

#[derive(Debug, PartialEq)]
pub enum BridgeError { NotRunning(String), Lost(String), Refused(String) }

/// Optional CLI stdio-to-HTTP MCP client; never needed for VectorCraft or GUI-to-GUI exchange.
pub struct Bridge {
    addr: SocketAddr,
    next_id: u64,
    token_file: Option<PathBuf>,
    roots: Value,
}

impl Bridge {
    pub fn new(addr: SocketAddr) -> Bridge { Bridge { addr, next_id: 1, token_file: control_file(), roots: Value::Null } }
    pub fn with_token_file(addr: SocketAddr, file: Option<PathBuf>) -> Bridge { Bridge { addr, next_id: 1, token_file: file, roots: Value::Null } }
    pub fn with_roots(mut self, roots: &Roots) -> Result<Bridge, String> {
        let text = |p: &Path| p.to_str().map(str::to_string).ok_or_else(|| format!("{}: automation root must be Unicode", p.display()));
        let read = roots.read().iter().map(|p| text(p)).collect::<Result<Vec<_>, _>>()?;
        let write = roots.write().map(text).transpose()?;
        self.roots = json!({"read":read, "write":write});
        Ok(self)
    }
    fn post(&mut self, token: &str, message: &Value) -> Result<Value, BridgeError> {
        let mut stream = TcpStream::connect_timeout(&self.addr, Duration::from_secs(3)).map_err(|_| BridgeError::NotRunning(not_running(Some(self.addr.port()))))?;
        let _ = stream.set_read_timeout(Some(REQUEST_TIMEOUT + GRACE + Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
        let body = message.to_string();
        write!(stream, "POST {MCP_PATH} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: {MCP_VERSION}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", self.addr.port(), body.len()).map_err(|e| BridgeError::Lost(e.to_string()))?;
        stream.flush().map_err(|e| BridgeError::Lost(e.to_string()))?;
        let mut reader = BufReader::new(stream);
        let status = read_http_line(&mut reader).map_err(|e| BridgeError::Lost(e.message))?;
        let mut len = None;
        loop {
            let line = read_http_line(&mut reader).map_err(|e| BridgeError::Lost(e.message))?;
            if line.is_empty() { break; }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") { len = value.trim().parse::<usize>().ok(); }
            }
        }
        if !status.starts_with("HTTP/1.1 200 ") && !status.starts_with("HTTP/1.1 202 ") {
            return Err(BridgeError::Refused(format!("MCP HTTP request refused: {status}")));
        }
        let n = len.ok_or_else(|| BridgeError::Lost("MCP response has no length".into()))?;
        if n > MAX_RESPONSE { return Err(BridgeError::Lost("MCP response too large".into())); }
        let mut bytes = vec![0u8; n];
        reader.read_exact(&mut bytes).map_err(|e| BridgeError::Lost(e.to_string()))?;
        if n == 0 { return Ok(Value::Null); }
        let reply: Value = serde_json::from_slice(&bytes).map_err(|e| BridgeError::Lost(e.to_string()))?;
        if let Some(error) = reply.get("error") { return Err(BridgeError::Refused(error.get("message").and_then(Value::as_str).unwrap_or("MCP error").to_string())); }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }
    fn call_once(&mut self, name: &str, args: &Value) -> Result<Value, BridgeError> {
        let token = find_token(token_from_env(), self.token_file.as_deref()).map_err(BridgeError::NotRunning)?;
        self.next_id += 1;
        let init = json!({"jsonrpc":"2.0", "id":self.next_id, "method":"initialize", "params":{
            "protocolVersion":MCP_VERSION, "capabilities":{}, "clientInfo":{"name":"anicraft-cli", "version":env!("CARGO_PKG_VERSION")}}});
        let negotiated = self.post(&token, &init)?;
        if negotiated.get("protocolVersion").and_then(Value::as_str).is_none() { return Err(BridgeError::Refused("not an MCP server".into())); }
        let _ = self.post(&token, &json!({"jsonrpc":"2.0", "method":"notifications/initialized"}))?;
        self.next_id += 1;
        let params = if self.roots.is_null() {
            json!({"name":name, "arguments":args})
        } else {
            json!({"name":name, "arguments":args, "_meta":{"anicraft/roots":self.roots}})
        };
        self.post(&token, &json!({"jsonrpc":"2.0", "id":self.next_id, "method":"tools/call", "params":params}))
    }
    pub fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, BridgeError> {
        let retries = if mcp::tool_changes_document(name) { 0 } else { 1 };
        let mut attempt = 0;
        loop {
            match self.call_once(name, args) {
                Err(BridgeError::Lost(_)) if attempt < retries => attempt += 1,
                other => return other,
            }
        }
    }
}

pub const BRIDGE_INSTRUCTIONS: &str = "These MCP tools act on the AniCraft window the person has open; file access is confined to configured automation roots. No separate network protocol is used.";

impl mcp::Backend for Bridge {
    fn instructions(&self) -> &'static str { BRIDGE_INSTRUCTIONS }
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match self.call_tool(name, args) {
            Ok(v) => Ok(v),
            Err(BridgeError::Refused(e)) => Err(e),
            Err(BridgeError::NotRunning(e)) => Ok(mcp::text_result(&Value::String(e), true)),
            Err(BridgeError::Lost(e)) => {
                let what = if mcp::tool_changes_document(name) { " The operation might have run: inspect the document before retrying." } else { "" };
                Ok(mcp::text_result(&Value::String(format!("MCP connection lost ({e}).{what}")), true))
            }
        }
    }
}

#[cfg(test)]
mod tests;
