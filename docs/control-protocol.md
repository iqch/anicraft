# AniCraft GUI MCP endpoint (R116)

The open AniCraft GUI is itself an **MCP Streamable HTTP server**. There is no auxiliary
`anicraft-cli` process and no proprietary JSON-lines TCP control protocol involved in transfers
between AniCraft and VectorCraft.

## Activate and discover

`ANICRAFT_CONTROL_PORT=7980` (or the higher-priority GUI flag `--control 7980`) causes the GUI to
listen **only on 127.0.0.1:7980**, at **`http://127.0.0.1:7980/mcp`**. No variable/flag means
no listening socket. The menu shows `MCP :7980` when the server has started successfully.
The server stops when AniCraft closes.

The GUI creates `%APPDATA%/AniCraft/control.json` on Windows (equivalently its AniCraft settings
directory on macOS/Linux), or the configured portable location. It is private to the user and
contains `port`, `token`, `pid`, `version`, `transport: "streamable-http"`, `endpoint`, and
`protocolVersion: "2025-11-25"`. VectorCraft should read it, check the process is still alive,
then connect directly. The token is 32 random bytes encoded as hex; **never log or serialize it
into a project**. `ANICRAFT_CONTROL_TOKEN` is a deliberate override for local tests.

## Standard MCP over HTTP

* POST `/mcp` with `Content-Type: application/json` and
  `Accept: application/json, text/event-stream`.
* `Authorization: Bearer <token>` on **every** request. The token is the value of `control.json.token`.
* Each JSON request is a JSON-RPC 2.0 object; the server implements `initialize`,
  `notifications/initialized`, `ping`, `tools/list`, `tools/call`.
* `initialize` negotiates 2025-11-25 (also accepts clients asking 2025-06-18 or 2025-03-26).
  It returns the standard `serverInfo`, `capabilities.tools`, and `protocolVersion`.
* Send `MCP-Protocol-Version: <negotiated version>` after initialization. If a newer unknown
  version was requested, **use the version returned by initialize**, not the requested version.
* A request gets HTTP 200 with `application/json` and one JSON-RPC result/error body.
  Notifications get HTTP 202 without a response body.
* The server is **stateless** at the transport level, so it does not issue a session ID.
  SSE GET is not needed for the current client-driven tools; GET/DELETE return 405.
  One HTTP connection per request is supported, including `Transfer-Encoding: chunked` requests.
* Maximum body: 4 MiB. For large SVG use `anicraft_bridge_upload_begin/chunk/finish`, followed
  by `anicraft_bridge_import` or `anicraft_bridge_apply_batch` with the resulting `payloadId`.
* `tools/list` advertises all the R115 `anicraft_bridge_*` tools and the original AniCraft tools.
  The same `mcp::call_tool_in` dispatcher handles the GUI and headless tools.

Example message (the token is intentionally not shown):

```http
POST /mcp HTTP/1.1
Host: 127.0.0.1:7980
Authorization: Bearer <control.json.token>
Accept: application/json, text/event-stream
Content-Type: application/json
MCP-Protocol-Version: 2025-11-25
Content-Length: ...

{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}
```

## File operation policy

Calls that only change the in-memory document, such as inline SVG synchronization, **do not need
filesystem roots**. File-touching tools need per-call automation roots provided as an optional MCP
extension `params._meta["anicraft/roots"]`:

```json
{"read":["C:/work/inputs"],"write":"C:/work/outputs"}
```

If absent, `Roots::none()` prevents file access. A client without the local Bearer token cannot
submit tools or roots. Roots are checked by the existing AniCraft engine access layer.

## Lifecycle and hardening

* The socket is loopback IPv4 only. HTTP/1.1 Host must be `localhost:PORT` or `127.0.0.1:PORT`.
  If Origin is sent it must be the corresponding loopback HTTP origin. Cross-site browser requests
  are refused; no CORS header is issued.
* The token is checked against the `Authorization` header using a constant-time comparison.
  Other schemes or missing tokens get HTTP 401. Path and host are validated before dispatch.
* Strict limits: 16 concurrent HTTP connections; header sizes 16 KiB total / 8 KiB per line;
  body 4 MiB; tool wait 60 seconds. The HTTP parser does not accept multiple requests on a socket.
* During a GUI gesture, mutating MCP tools queue without merging into the person's undo action.
  All tools run on the GUI frame thread, not in the HTTP listener thread.
* On disconnect, **never blindly retry a mutating operation**. Use `requestId` and
  `anicraft_bridge_operation` for imports. A timed-out queued request is discarded before execution.
* No network bind outside localhost. `control.json` is removed on normal shutdown if still owned
  by this instance; clients should rediscover after a restart.

## Testing

Use a standard Streamable HTTP MCP client: initialize, send `notifications/initialized`,
then `tools/list` and `tools/call`. Verify discovery, unauthenticated refusal, invalid Origin/Host,
import `update/copy/raw`, chunked payloads and atomic batch, request replay, app restart and
port cleanup. This document describes the **R116 implementation**, pending Cargo/Windows
integration validation; do not claim GUI-to-GUI parity before running the two applications.


## Bone bind region metadata (AC-R342)

AC-R342 — Bind Regions: select two ordinary closed single-contour NURBS (without attachments), then select one bone. Properties > Create Bind Region captures independent pre-skinning contour snapshots in timeline coordinates in the current bone key. Each region has Active (true), Value (1.0), Mode (Add/Mult/Replace; Add default), and Remove. Commands bone.bind_region_add/set/remove are undoable. Existing documents default to an empty region list. No skinning or pose changes are performed by these commands.

- `bone.bind_region_add`: `{bone, natives:[first,second]}`
- `bone.bind_region_set`: `{bone,index,active?,value?,mode?:add|mult|replace}`
- `bone.bind_region_remove`: `{bone,index}`

Indices are zero-based. The contour pair preserves selection order.
