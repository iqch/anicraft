//! VectorCraft exchange over the existing authenticated MCP connection.
//! Staging is process-local, bounded, and never writes files or modifies a document.
//! All actual imports go through one atomic engine command.
use super::{Host, text_result};
use anicraft_doc::{SymbolId, base64_decode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const MAX_ASSET: usize = 48 * 1024 * 1024;
const MAX_MEMORY: usize = 128 * 1024 * 1024;
const MAX_UPLOADS: usize = 4;
const CHUNK_BYTES: usize = 256 * 1024;
const UPLOAD_TTL: Duration = Duration::from_secs(15 * 60);
const OP_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_OPERATIONS: usize = 256;
const SOURCE_META: &str = "_vectorcraft_symbol_sources_v1";

struct Upload {
    document: u64,
    request_id: String,
    expected_bytes: usize,
    sha256: String,
    bytes: Vec<u8>,
    complete: bool,
    created: Instant,
}
struct Operation {
    fingerprint: String,
    result: Value,
    failed: bool,
    revision: u64,
    created: Instant,
}
#[derive(Default)]
struct State {
    uploads: HashMap<String, Upload>,
    operations: HashMap<(u64, String), Operation>,
}
impl State {
    fn clean(&mut self) {
        self.uploads.retain(|_, up| up.created.elapsed() < UPLOAD_TTL);
        self.operations.retain(|_, op| op.created.elapsed() < OP_TTL);
    }
    fn memory(&self) -> usize {
        self.uploads.values().map(|up| up.expected_bytes).sum()
    }
}
static STATE: OnceLock<Mutex<State>> = OnceLock::new();
fn state() -> Result<MutexGuard<'static, State>, String> {
    let mut guard = STATE.get_or_init(|| Mutex::new(State::default())).lock().map_err(|_| "bridge state is unavailable".to_string())?;
    guard.clean();
    Ok(guard)
}
fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn required<'a>(args: &'a Value, field: &str) -> Result<&'a str, String> {
    args.get(field).and_then(Value::as_str).filter(|v| !v.is_empty()).ok_or_else(|| format!("{field} must be nonempty text"))
}
fn request_id(args: &Value) -> Result<String, String> {
    let id = required(args, "requestId")?;
    if id.len() > 128 || id.chars().any(|c| c.is_control()) { return Err("requestId must be 1..128 printable characters".into()); }
    Ok(id.to_owned())
}
fn doc_id<H: Host + ?Sized>(host: &H, args: &Value) -> Result<u64, String> {
    let current = host.session().object_document_id;
    if let Some(document) = args.get("document") {
        if document.as_u64() != Some(current) { return Err("document_changed: inspect anicraft_document again".into()); }
    }
    Ok(current)
}
fn new_id(prefix: &str) -> Result<String, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|e| format!("cannot create upload identifier: {e}"))?;
        return Ok(format!("{prefix}{}", random.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = prefix;
        Err("chunked bridge upload requires native AniCraft".into())
    }
}
fn error(message: impl Into<String>) -> Value {
    text_result(&json!({"code": "bridge_error", "message": message.into(), "retryable": false}), true)
}

pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({"name":"anicraft_bridge_capabilities","title":"VectorCraft bridge capabilities","description":"Discover supported SVG modes, MCP limits, chunk size, application version and Python runtime without secrets.","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_sources","title":"VectorCraft source links","description":"Look up existing linked Graphic Symbol IDs for a stable VectorCraft sourceDocument/sourceObject pair, without exposing document metadata.","inputSchema":{"type":"object","properties":{"document":{"type":"integer"},"sourceDocument":{"type":"string"},"sourceObject":{"type":"integer","minimum":1}},"required":["sourceDocument","sourceObject"]},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_import","title":"Import or refresh one VectorCraft root","description":"Atomic single SVG import: mode update, copy or raw. Requires active document ID, expected revision and requestId; provide exactly one of svg or finalized payloadId. Copy and raw groups do not create source links.","inputSchema":{"type":"object","properties":{"document":{"type":"integer"},"revision":{"type":"integer"},"requestId":{"type":"string"},"mode":{"type":"string","enum":["update","copy","raw"]},"svg":{"type":"string"},"payloadId":{"type":"string"},"sourceDocument":{"type":"string"},"sourceObject":{"type":"integer"},"sourceName":{"type":"string"},"isGroup":{"type":"boolean"},"x":{"type":"number"},"y":{"type":"number"},"scene":{"type":"integer"},"layer":{"type":"integer"},"frame":{"type":"integer"}},"required":["document","revision","requestId","mode"]},"annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_upload_begin","title":"Begin SVG upload","description":"Reserve bounded memory for one SVG payload; sha256 is the hex SHA-256 of original UTF-8 bytes. Nothing is imported yet.","inputSchema":{"type":"object","properties":{"document":{"type":"integer"},"requestId":{"type":"string"},"format":{"type":"string","enum":["svg"]},"totalBytes":{"type":"integer","minimum":1},"sha256":{"type":"string"}},"required":["document","requestId","format","totalBytes","sha256"]},"annotations":{"readOnlyHint":false,"idempotentHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_upload_chunk","title":"Append SVG bytes","description":"Upload one Base64 chunk of at most 256 KiB at exact byte offset; repeated chunks at an already accepted offset are acknowledged if identical.","inputSchema":{"type":"object","properties":{"uploadId":{"type":"string"},"offset":{"type":"integer"},"dataBase64":{"type":"string"},"chunkSha256":{"type":"string"}},"required":["uploadId","offset","dataBase64"]},"annotations":{"readOnlyHint":false,"idempotentHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_upload_finish","title":"Finish SVG upload","description":"Verify byte count and whole-payload SHA-256, then return payloadId; does not alter a document.","inputSchema":{"type":"object","properties":{"uploadId":{"type":"string"}},"required":["uploadId"]},"annotations":{"readOnlyHint":false,"idempotentHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_upload_abort","title":"Discard staged SVG","description":"Discard a staging upload or completed payload without editing the document.","inputSchema":{"type":"object","properties":{"uploadId":{"type":"string"},"payloadId":{"type":"string"}}},"annotations":{"readOnlyHint":false,"idempotentHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_apply_batch","title":"Atomic VectorCraft sync","description":"Apply 1..128 SVG imports as one undoable change; all-or-nothing, with document revision precondition and requestId replay protection. Each item has bridge_import's per-item arguments.","inputSchema":{"type":"object","properties":{"document":{"type":"integer"},"expectedRevision":{"type":"integer"},"requestId":{"type":"string"},"items":{"type":"array","minItems":1,"maxItems":128,"items":{"type":"object"}}},"required":["document","expectedRevision","requestId","items"]},"annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_bridge_operation","title":"Look up VectorCraft sync result","description":"Get a previous committed or failed requestId result after disconnect, scoped to active document; unknown means the server has no record (for example after restart).","inputSchema":{"type":"object","properties":{"document":{"type":"integer"},"requestId":{"type":"string"}},"required":["requestId"]},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
        json!({"name":"anicraft_runtime_info","title":"AniCraft runtime details","description":"Read Python runtime and application version; no remote Python execution.","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
    ]
}

fn from_upload(document: u64, id: &str) -> Result<String, String> {
    let guard = state()?;
    let up = guard.uploads.get(id).ok_or_else(|| "payload_not_found or expired".to_string())?;
    if up.document != document || !up.complete { return Err("payload is not finalized for this document".into()); }
    String::from_utf8(up.bytes.clone()).map_err(|_| "SVG payload must be valid UTF-8".into())
}
fn item(document: u64, arg: &Value) -> Result<Value, String> {
    let mut value = arg.as_object().ok_or("batch item must be an object")?.clone();
    let svg = value.remove("svg");
    let payload = value.remove("payloadId");
    let markup = match (svg, payload) {
        (Some(Value::String(text)), None) => text,
        (None, Some(Value::String(id))) => from_upload(document, &id)?,
        _ => return Err("exactly one of svg and payloadId is required".into()),
    };
    if markup.is_empty() || markup.len() > MAX_ASSET { return Err("SVG must have 1..48 MiB of UTF-8 data".into()); }
    if !matches!(value.get("mode").and_then(Value::as_str), Some("update" | "copy" | "raw")) { return Err("mode must be update, copy, or raw".into()); }
    // Targeting a different scene/layer/frame must not silently import into the active one.
    value.insert("svg".into(), Value::String(markup));
    Ok(Value::Object(value))
}
fn check_target<H: Host + ?Sized>(host: &H, entry: &Value) -> Result<(), String> {
    let s = host.session();
    for (field, current) in [("scene", s.scene as u64), ("layer", s.layer.0), ("frame", u64::from(s.frame))] {
        if let Some(value) = entry.get(field) && value.as_u64() != Some(current) {
            return Err(format!("target_{field}_changed: select the intended {field} using anicraft_run before importing"));
        }
    }
    Ok(())
}
fn apply<H: Host + ?Sized>(host: &mut H, args: &Value, inputs: &[Value], revision_key: &str, roots: Option<&std::sync::Arc<anicraft_engine::access::Roots>>) -> Result<Value, String> {
    let document = doc_id(host, args)?;
    let id = request_id(args)?;
    let fingerprint = digest(args.to_string().as_bytes());
    let key = (document, id.clone());
    {
        let guard = state()?;
        if let Some(op) = guard.operations.get(&key) {
            if op.fingerprint != fingerprint { return Ok(error("request_id_conflict: same requestId with different parameters")); }
            return Ok(text_result(&op.result, op.failed));
        }
    }
    let current = host.session().revision;
    let expected = args.get(revision_key).and_then(Value::as_u64).ok_or_else(|| format!("{revision_key} must be a revision number"))?;
    if expected != current { return Ok(error(format!("revision_conflict: expected {expected}, current {current}"))); }
    let mut entries = Vec::with_capacity(inputs.len());
    let mut total_bytes = 0usize;
    if inputs.is_empty() || inputs.len() > 128 { return Err("1..128 imports per batch".into()); }
    for value in inputs {
        check_target(host, value)?;
        let root = item(document, value)?;
        total_bytes = total_bytes.saturating_add(root.get("svg").and_then(Value::as_str).map_or(0, str::len));
        if total_bytes > 96 * 1024 * 1024 { return Err("batch SVG data exceeds 96 MiB".into()); }
        entries.push(root);
    }
    let command = json!({"document":document,"expectedRevision":expected,"items":entries});
    let result = crate::execute_in(roots, || host.execute("bridge.import_batch", &command));
    let (data, failed) = match result {
        Ok(v) => (json!({"result":v,"document":document,"revision":host.session().revision,"requestId":id}), false),
        Err(message) => (json!({"code":"import_failed","message":message,"document":document,"requestId":id}), true),
    };
    let mut guard = state()?;
    if guard.operations.len() >= MAX_OPERATIONS { guard.operations.clear(); }
    guard.operations.insert(key, Operation { fingerprint, result:data.clone(), failed, revision:host.session().revision, created:Instant::now() });
    Ok(text_result(&data, failed))
}

pub(super) fn call<H: Host + ?Sized>(host: &mut H, name: &str, args: &Value, roots: Option<&std::sync::Arc<anicraft_engine::access::Roots>>) -> Result<Value, String> {
    // Keep validation failures inside the closure so every tool error is returned as
    // an MCP result with isError=true, not a JSON-RPC transport failure.
    let result: Result<Value, String> = (|| { match name {
        "anicraft_bridge_capabilities" => Ok(json!({
            "bridgeProtocolVersion":1,"serverVersion":env!("CARGO_PKG_VERSION"),"document":host.session().object_document_id,
            "revision":host.session().revision,"modes":["update","copy","raw"],"formats":["svg"],
            "maxInlineBytes":3 * 1024 * 1024,"maxAssetBytes":MAX_ASSET,"chunkBytes":CHUNK_BYTES,
            "supportsEmbeddedImages":true,"supportsAtomicBatch":true,"supportsRequestReplay":true,
            "nativeNurbsV1":false,"port":host.control_port(),"python":host.runtime_info(),"frameBase":0
        })),
        "anicraft_runtime_info" => Ok(json!({"version":env!("CARGO_PKG_VERSION"),"python":host.runtime_info()})),
        "anicraft_bridge_sources" => {
            doc_id(host,args)?;
            let sd = required(args,"sourceDocument")?;
            let obj = args.get("sourceObject").and_then(Value::as_u64).filter(|id| *id>0).ok_or("sourceObject must be positive")?;
            let key = json!([sd,obj]).to_string();
            let s = host.session();
            let symbols:Vec<u64> = s.doc.user_metadata.get(SOURCE_META).and_then(|v| v.get(&key)).and_then(Value::as_array)
                .into_iter().flat_map(|v| v.iter()).filter_map(Value::as_u64)
                .filter(|id|s.doc.symbol(SymbolId(*id)).is_some()).collect();
            let linked = !symbols.is_empty();
            Ok(json!({"document":s.object_document_id,"revision":s.revision,"sourceDocument":sd,"sourceObject":obj,"symbols":symbols,"linked":linked}))
        },
        "anicraft_bridge_upload_begin" => {
            let document = doc_id(host,args)?;
            let request = request_id(args)?;
            if required(args,"format")? != "svg" { return Ok(error("only SVG is supported")); }
            let total = args.get("totalBytes").and_then(Value::as_u64).and_then(|v|usize::try_from(v).ok()).filter(|n|*n>0 && *n<=MAX_ASSET).ok_or("totalBytes must be 1..48 MiB")?;
            let hash = required(args,"sha256")?.to_ascii_lowercase();
            if hash.len()!=64 || !hash.bytes().all(|c|c.is_ascii_hexdigit()) { return Ok(error("sha256 must be 64 hex digits")); }
            let mut guard = state()?;
            if let Some((id, up)) = guard.uploads.iter().find(|(_, up)| up.document == document && up.request_id == request) {
                if up.expected_bytes != total || up.sha256 != hash { return Ok(error("request_id_conflict: upload metadata differs")); }
                return Ok(json!({"uploadId":id,"chunkBytes":CHUNK_BYTES,"receivedBytes":up.bytes.len(),"complete":up.complete,"replayed":true}));
            }
            if guard.uploads.len()>=MAX_UPLOADS || guard.memory().saturating_add(total)>MAX_MEMORY { return Ok(error("upload quota exceeded")); }
            let id = new_id("upload_")?;
            guard.uploads.insert(id.clone(), Upload { document, request_id:request, expected_bytes:total, sha256:hash, bytes:Vec::new(), complete:false, created:Instant::now() });
            Ok(json!({"uploadId":id,"chunkBytes":CHUNK_BYTES,"expiresInSeconds":UPLOAD_TTL.as_secs()}))
        },
        "anicraft_bridge_upload_chunk" => {
            let id = required(args,"uploadId")?;
            let offset = args.get("offset").and_then(Value::as_u64).and_then(|n|usize::try_from(n).ok()).ok_or("offset must be non-negative")?;
            let encoded = required(args,"dataBase64")?;
            if encoded.len()>CHUNK_BYTES*4/3+8 { return Ok(error("chunk exceeds negotiated size")); }
            let bytes = base64_decode(encoded).ok_or("dataBase64 is invalid")?;
            if bytes.is_empty() || bytes.len()>CHUNK_BYTES { return Ok(error("chunk must contain 1..256 KiB")); }
            if let Some(hash) = args.get("chunkSha256").and_then(Value::as_str) && !hash.eq_ignore_ascii_case(&digest(&bytes)) { return Ok(error("chunk checksum mismatch")); }
            let mut guard=state()?;
            let up=guard.uploads.get_mut(id).ok_or("upload not found or expired")?;
            if up.document!=host.session().object_document_id || up.complete {return Ok(error("wrong upload document or already finished"));}
            let next=up.bytes.len();
            if offset<next && up.bytes.get(offset..offset.saturating_add(bytes.len()))==Some(bytes.as_slice()) {
                Ok(json!({"uploadId":id,"receivedBytes":next,"replayed":true}))
            } else if offset!=next || offset.saturating_add(bytes.len())>up.expected_bytes { Ok(error("upload offset mismatch or size exceeded")) }
            else { up.bytes.extend_from_slice(&bytes); Ok(json!({"uploadId":id,"receivedBytes":up.bytes.len()})) }
        },
        "anicraft_bridge_upload_finish" => {
            let id=required(args,"uploadId")?;
            let mut guard=state()?;
            let up=guard.uploads.get_mut(id).ok_or("upload not found or expired")?;
            if up.document!=host.session().object_document_id { return Ok(error("wrong upload document")); }
            if up.bytes.len()!=up.expected_bytes || digest(&up.bytes)!=up.sha256 { return Ok(error("incomplete upload or SHA-256 mismatch")); }
            if std::str::from_utf8(&up.bytes).is_err() { return Ok(error("SVG must be UTF-8")); }
            up.complete=true;
            Ok(json!({"payloadId":id,"bytes":up.expected_bytes,"sha256":up.sha256}))
        },
        "anicraft_bridge_upload_abort" => {
            let id=args.get("uploadId").or_else(||args.get("payloadId")).and_then(Value::as_str).ok_or("uploadId or payloadId required")?;
            let mut guard=state()?;
            if guard.uploads.get(id).is_some_and(|u|u.document==host.session().object_document_id) { guard.uploads.remove(id); }
            Ok(json!({"discarded":true}))
        },
        "anicraft_bridge_import" => apply(host,args,std::slice::from_ref(args),"revision",roots),
        "anicraft_bridge_apply_batch" => {
            let entries=args.get("items").and_then(Value::as_array).ok_or("items must be an array")?;
            apply(host,args,entries,"expectedRevision",roots)
        },
        "anicraft_bridge_operation" => {
            let document=doc_id(host,args)?;
            let id=request_id(args)?;
            let guard=state()?;
            Ok(match guard.operations.get(&(document,id.clone())) {
                Some(op) => json!({"requestId":id,"state":if op.failed {"failed"} else {"committed"},"revision":op.revision,"result":op.result}),
                None => json!({"requestId":id,"state":"unknown"}),
            })
        },
        _ => return Err(format!("unknown bridge MCP tool {name}")),
    } })();
    match result {
        Ok(v) => if v.get("content").is_some() && v.get("isError").is_some() {Ok(v)} else {Ok(text_result(&v,false))},
        Err(message) => Ok(error(message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_engine::Session;

    fn test_svg(fill: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20" fill="{fill}"/></svg>"#)
    }
    fn content(v: Value) -> Value {
        let text=v["content"][0]["text"].as_str().expect("MCP text result");
        serde_json::from_str(text).expect("JSON content")
    }
    #[test]
    fn copy_is_not_auto_updated_and_retries_are_idempotent() {
        let mut s=Session::default();
        let doc=s.object_document_id;
        let base=json!({"document":doc,"revision":s.revision,"requestId":"link-1","mode":"update","sourceDocument":"test-doc","sourceObject":42,"svg":test_svg("red")});
        let first=content(call(&mut s,"anicraft_bridge_import",&base,None).unwrap());
        let linked=first["result"]["results"][0]["symbol"].as_u64().unwrap();
        let after_first=s.revision;
        assert_eq!(first,content(call(&mut s,"anicraft_bridge_import",&base,None).unwrap()));
        assert_eq!(s.revision,after_first,"a replay never creates a second symbol");
        let copy=json!({"document":doc,"revision":s.revision,"requestId":"copy-2","mode":"copy","svg":test_svg("blue")});
        let independent=content(call(&mut s,"anicraft_bridge_import",&copy,None).unwrap());
        let copy_id=independent["result"]["results"][0]["symbol"].as_u64().unwrap();
        assert_ne!(copy_id,linked);
        let links=content(call(&mut s,"anicraft_bridge_sources",&json!({"document":doc,"sourceDocument":"test-doc","sourceObject":42}),None).unwrap());
        assert_eq!(links["symbols"],json!([linked]));
        let update=json!({"document":doc,"revision":s.revision,"requestId":"link-3","mode":"update","sourceDocument":"test-doc","sourceObject":42,"svg":test_svg("green")});
        let refreshed=content(call(&mut s,"anicraft_bridge_import",&update,None).unwrap());
        assert_eq!(refreshed["result"]["results"][0]["updatedSymbols"],json!([linked]));
        assert_eq!(refreshed["result"]["results"][0]["createdSymbols"],json!([]));
        assert!(s.doc.symbol(SymbolId(copy_id)).is_some(),"copy is still in the library");
        let conflict=call(&mut s,"anicraft_bridge_import",&json!({"requestId":"link-1","document":doc,"revision":0,"mode":"raw","svg":test_svg("black")}),None).unwrap();
        assert_eq!(conflict["isError"],true);
    }
    #[test]
    fn a_failed_batch_leaves_no_partial_artwork_or_undo_step() {
        let mut s=Session::default();
        let original=s.doc.clone();
        let revision=s.revision;
        let history=s.history_len();
        let args=json!({"document":s.object_document_id,"expectedRevision":revision,"requestId":"bad-batch","items":[
            {"mode":"raw","svg":test_svg("red")},
            {"mode":"raw","svg":"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"></svg>"}
        ]});
        let response=call(&mut s,"anicraft_bridge_apply_batch",&args,None).unwrap();
        assert_eq!(response["isError"],true);
        assert_eq!(s.doc,original);
        assert_eq!(s.revision,revision);
        assert_eq!(s.history_len(),history);
    }
    #[test]
    fn chunks_verify_hash_before_becoming_importable() {
        let mut s=Session::default();
        let svg=test_svg("red");
        let data=svg.as_bytes();
        let document = s.object_document_id;
        let begin=content(call(&mut s,"anicraft_bridge_upload_begin",&json!({"document":document,"requestId":"upload-1","format":"svg","totalBytes":data.len(),"sha256":digest(data)}),None).unwrap());
        let up=begin["uploadId"].as_str().unwrap();
        let replay=content(call(&mut s,"anicraft_bridge_upload_begin",&json!({"document":document,"requestId":"upload-1","format":"svg","totalBytes":data.len(),"sha256":digest(data)}),None).unwrap());
        assert_eq!(replay["uploadId"],begin["uploadId"]);
        assert_eq!(replay["replayed"],true);
        let first=anicraft_doc::base64_encode(&data[..data.len()/2]);
        let second=anicraft_doc::base64_encode(&data[data.len()/2..]);
        for (offset,chunk) in [(0,first.clone()),(data.len()/2,second)] {
            let ack=content(call(&mut s,"anicraft_bridge_upload_chunk",&json!({"uploadId":up,"offset":offset,"dataBase64":chunk}),None).unwrap());
            assert!(ack["receivedBytes"].as_u64().unwrap()>=offset as u64);
        }
        let finished=content(call(&mut s,"anicraft_bridge_upload_finish",&json!({"uploadId":up}),None).unwrap());
        assert_eq!(finished["sha256"],digest(data));
        let revision = s.revision;
        let imported=call(&mut s,"anicraft_bridge_import",&json!({"document":document,"revision":revision,"requestId":"payload-1","mode":"raw","payloadId":up}),None).unwrap();
        assert_eq!(imported["isError"],false);
        let _=call(&mut s,"anicraft_bridge_upload_abort",&json!({"payloadId":up}),None).unwrap();
    }
}
