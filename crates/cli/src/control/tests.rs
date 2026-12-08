use super::*;
use crate::mcp::Backend;
use anicraft_engine::Session;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct App {
    port: u16,
    stop: Arc<AtomicBool>,
    loop_thread: Option<std::thread::JoinHandle<Session>>,
}

impl App {
    fn start(session: Session) -> Self {
        let server = listen(0, TOKEN.into(), Arc::new(|| {})).unwrap();
        let port = server.port;
        let stop = Arc::new(AtomicBool::new(false));
        let wake = stop.clone();
        let loop_thread = std::thread::spawn(move || {
            let mut session = session;
            while !wake.load(Ordering::SeqCst) {
                while let Some(r) = server.try_recv() { r.run(&mut session); }
                std::thread::sleep(Duration::from_millis(2));
            }
            session
        });
        Self { port, stop, loop_thread: Some(loop_thread) }
    }
    fn session(mut self) -> Session {
        self.stop.store(true, Ordering::SeqCst);
        self.loop_thread.take().unwrap().join().unwrap()
    }
    fn request(&self, message: &Value) -> (u16, Value) {
        self.raw(&format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: {MCP_VERSION}\r\nContent-Length: {}\r\n\r\n{message}", self.port, message.to_string().len()))
    }
    fn raw(&self, request: &str) -> (u16, Value) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut reader = BufReader::new(s);
        let status = read_http_line(&mut reader).unwrap();
        let code = status.split_whitespace().nth(1).unwrap().parse::<u16>().unwrap();
        let mut len = None;
        loop {
            let line = read_http_line(&mut reader).unwrap();
            if line.is_empty() { break; }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") { len = value.trim().parse::<usize>().ok(); }
            }
        }
        let mut body = vec![0; len.unwrap()];
        reader.read_exact(&mut body).unwrap();
        (code, if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap() })
    }
}

impl Drop for App {
    fn drop(&mut self) { self.stop.store(true, Ordering::SeqCst); }
}

fn rpc(method: &str, id: u64, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params})
}

#[test]
fn tokens_must_match_exactly_and_are_fresh() {
    assert!(token_matches(Some(TOKEN), TOKEN));
    assert!(!token_matches(Some(&TOKEN[..63]), TOKEN));
    assert!(!token_matches(Some(""), ""));
    assert!(!token_matches(Some(&TOKEN.replace('f', "e")), TOKEN));
    let a = new_token().unwrap();
    let b = new_token().unwrap();
    assert_eq!(a.len(), 64);
    assert!(a.bytes().all(|x| x.is_ascii_hexdigit()));
    assert_ne!(a, b);
}

#[test]
fn settings_and_endpoint_round_trip() {
    let file = ControlFile { port: 9878, token: TOKEN.into(), pid: 1234, version: "0.3.0".into() };
    let json = file.to_json();
    assert_eq!(json["transport"], "streamable-http");
    assert_eq!(json["endpoint"], "http://127.0.0.1:9878/mcp");
    assert_eq!(ControlFile::parse(&json.to_string()), Ok(file));
    assert!(ControlFile::parse("{}").is_err());
    assert!(ControlFile::parse(r#"{"port":0,"token":"x"}"#).is_err());
    assert!(parse_port("9878").is_ok());
    assert!(parse_port("0").is_err());
    assert!(parse_port("65536").is_err());
    assert!(parse_bridge_target("192.168.1.1:9878").is_err());
}

#[test]
fn token_discovery_uses_environment_then_file() {
    let dir = std::env::temp_dir().join(format!("anicraft-mcp-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(CONTROL_FILE);
    std::fs::write(&file, ControlFile { port: 9878, token: "from-file".into(), pid: 1, version: String::new() }.to_json().to_string()).unwrap();
    assert_eq!(find_token(Some("from-env".into()), Some(&file)), Ok("from-env".into()));
    assert_eq!(find_token(None, Some(&file)), Ok("from-file".into()));
    assert!(find_token(None, None).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unauthorized_invalid_origin_and_remote_host_do_not_run_tools() {
    let app = App::start(Session::default());
    let body = rpc("tools/call", 1, json!({"name":"anicraft_run", "arguments":{"command":"draw.rect","params":{"x":0,"y":0,"w":5,"h":5}}})).to_string();
    let base = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n", app.port, body.len());
    assert_eq!(app.raw(&format!("{base}\r\n{body}")).0, 401);
    assert_eq!(app.raw(&format!("{base}Authorization: Bearer wrong\r\n\r\n{body}")).0, 401);
    assert_eq!(app.raw(&format!("{base}Authorization: Bearer {TOKEN}\r\nOrigin: https://hostile.example\r\n\r\n{body}")).0, 403);
    assert_eq!(app.raw(&format!("POST /mcp HTTP/1.1\r\nHost: hostile.example\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{body}", body.len())).0, 403);
    assert!(app.session().visible_elements().is_empty());
}

#[test]
fn supports_actual_mcp_handshake_notifications_and_tools() {
    let app = App::start(Session::default());
    let (status, init) = app.request(&rpc("initialize", 1, json!({"protocolVersion":MCP_VERSION, "capabilities":{}, "clientInfo":{"name":"VectorCraft","version":"1"}})));
    assert_eq!(status, 200);
    assert_eq!(init["result"]["protocolVersion"], MCP_VERSION);
    let notification = json!({"jsonrpc":"2.0", "method":"notifications/initialized"});
    assert_eq!(app.request(&notification), (202, Value::Null));
    let list = app.request(&rpc("tools/list", 2, json!({})));
    assert_eq!(list.0, 200);
    assert_eq!(list.1["result"]["tools"], mcp::tools());
    let capabilities = app.request(&rpc("tools/call", 3, json!({"name":"anicraft_bridge_capabilities", "arguments":{}})));
    assert_eq!(capabilities.1["result"]["isError"], false, "{capabilities:?}");
    let args = json!({"command":"draw.rect","params":{"x":10,"y":10,"w":50,"h":40,"fill":"#ff0000"}});
    let edited = app.request(&rpc("tools/call", 4, json!({"name":"anicraft_run", "arguments":args})));
    assert_eq!(edited.1["result"]["isError"], false, "{edited:?}");
    let invalid = app.request(&rpc("tools/call", 5, json!({"name":"unknown"})));
    assert_eq!(invalid.1["error"]["code"], -32602);
    assert_eq!(app.request(&rpc("other/method", 6, json!({}))).1["error"]["code"], -32601);
    assert_eq!(app.session().visible_elements().len(), 1);
}

#[test]
fn rejects_oversize_and_wrong_http_methods_without_executing() {
    let app = App::start(Session::default());
    let get = format!("GET /mcp HTTP/1.1\r\nHost: localhost:{}\r\nAuthorization: Bearer {TOKEN}\r\n\r\n", app.port);
    assert_eq!(app.raw(&get).0, 405);
    let big = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n", app.port, MAX_BODY + 1);
    assert_eq!(app.raw(&big).0, 413);
    let line = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: 1\r\n\r\n[", app.port);
    assert_eq!(app.raw(&line).1["error"]["code"], -32600);
    assert!(app.session().visible_elements().is_empty());
}

#[test]
fn chunked_http_and_protocol_negotiation() {
    let app = App::start(Session::default());
    let msg = rpc("initialize", 9, json!({"protocolVersion":"2099-01-01"})).to_string();
    let request = format!("POST /mcp HTTP/1.1\r\nHost: localhost:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:X}\r\n{msg}\r\n0\r\n\r\n", app.port, msg.len());
    let (_, init) = app.raw(&request);
    assert_eq!(init["result"]["protocolVersion"], MCP_VERSION);
    let old = rpc("initialize", 10, json!({"protocolVersion":"2025-06-18"}));
    assert_eq!(app.request(&old).1["result"]["protocolVersion"], "2025-06-18");
    let wrong_version = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: 3000-01-01\r\nContent-Length: 2\r\n\r\n{{}}", app.port);
    assert_eq!(app.raw(&wrong_version).0, 400);
}

#[test]
fn calls_stay_inside_declared_automation_roots() {
    let r = crate::tests::Roots3::new("mcp-http");
    let app = App::start(Session::default());
    let execute = |roots: Option<Value>, path: String| {
        let mut params = json!({"name":"anicraft_run","arguments":{"command":"file.save_as","params":{"path":path,"confirm":true}}});
        if let Some(roots) = roots { params["_meta"] = json!({"anicraft/roots":roots}); }
        app.request(&rpc("tools/call", 1, params)).1
    };
    let saved = r.path(&["out", "ok.anicraft"]);
    let no_roots = execute(None, saved.clone());
    assert_eq!(no_roots["result"]["isError"], true);
    let roots = json!({"read":[r.path(&["work"])], "write":r.path(&["out"])});
    assert_eq!(execute(Some(roots.clone()), saved)["result"]["isError"], false);
    assert_eq!(execute(Some(roots), r.path(&["secret", "no.anicraft"]))["result"]["isError"], true);
    assert_eq!(execute(Some(json!({"read":["relative"]})), r.path(&["out", "bad.anicraft"]))["error"]["code"], -32602);
    let _ = app.session();
}

#[test]
fn the_optional_cli_client_also_uses_standard_http() {
    let dir = std::env::temp_dir().join(format!("anicraft-optional-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("control.json");
    let app = App::start(Session::default());
    std::fs::write(&file, ControlFile { port: app.port, token: TOKEN.into(), pid: 1, version: String::new() }.to_json().to_string()).unwrap();
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, app.port));
    let mut cli = Bridge::with_token_file(addr, Some(file.clone()));
    assert_eq!(cli.call("anicraft_run", &json!({"command":"draw.rect", "params":{"x":0,"y":0,"w":9,"h":9}})).unwrap()["isError"], false);
    assert_eq!(cli.call("anicraft_document", &json!({})).unwrap()["isError"], false);
    assert_eq!(app.session().visible_elements().len(), 1);
    assert!(cli.call_tool("anicraft_document", &json!({})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn timeout_does_not_allow_late_document_edit() {
    let (reply, rx) = channel();
    let req = Request { roots: Arc::new(Roots::none()), name:"anicraft_run".into(),
        arguments:json!({"command":"draw.rect","params":{"x":1,"y":1,"w":10,"h":10}}), deadline:Instant::now(), reply };
    let mut session = Session::default();
    req.run(&mut session);
    assert_eq!(rx.recv().unwrap(), Err(BUSY.to_string()));
    assert!(session.visible_elements().is_empty());
}

#[test]
fn dropping_server_frees_port_and_silent_connections_time_out() {
    let server = listen_with(0, TOKEN.into(), Arc::new(|| {}), Duration::from_millis(100)).unwrap();
    let port = server.port;
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let mut expired_reply = Vec::new();
    s.read_to_end(&mut expired_reply).unwrap();
    assert!(String::from_utf8_lossy(&expired_reply).starts_with("HTTP/1.1 400"), "idle clients must be closed");
    drop(server);
    let freed = (0..600).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        TcpListener::bind(("127.0.0.1", port)).is_ok()
    });
    assert!(freed);
}
