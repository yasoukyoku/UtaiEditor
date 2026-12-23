// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a peer can make an endpoint keep, the single hello of a session, and how often a message is parsed.
use serde_json::{Value, json};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use utai_ipc::{Endpoint, *};
use utai_protocol::{methods::*, runtime, types::*};
#[allow(
    dead_code,
    reason = "The common suite is shared by separate test binaries"
)]
#[path = "support/runner.rs"]
mod suite;
use utai_ipc::transport::Transport;

/// Counts the bytes that the current thread allocates, so that a test can see how often a message is copied.
struct Counting;
thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}
fn count(bytes: usize) {
    let _ = ALLOCATED.try_with(|total| total.set(total.get() + bytes));
}
// SAFETY: Every call is forwarded to the system allocator unchanged; the counter neither allocates nor unwinds.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: The caller's layout is passed on as it is.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: The pointer came from System with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size.saturating_sub(layout.size()));
        // SAFETY: The pointer came from System with this layout; the caller guarantees the new size.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;
/// Bytes that `f` allocates on this thread, growth of buffers included, and its result.
fn allocated<T>(f: impl FnOnce() -> T) -> (usize, T) {
    let before = ALLOCATED.with(Cell::get);
    let value = f();
    (ALLOCATED.with(Cell::get) - before, value)
}

fn frame(body: &[u8]) -> Vec<u8> {
    Frame::Json(body.to_vec()).encode()
}

/// Bodies of every class of input that feed answers, each with what it answered before the endpoint parsed a body
/// once. Requests with long ids and later hellos are not here: their answers changed on purpose.
fn malformed_corpus() -> Vec<Vec<u8>> {
    let error = |code: Value, message: &str, detail: &str| json!({"jsonrpc":"2.0","id":4,"error":{"code":code,"message":message,"data":{"code":"C","params":{},"englishDetail":detail}}});
    let mut deep = String::from(
        r#"{"jsonrpc":"2.0","id":9,"method":"settings.set","params":{"key":"k","value":"#,
    );
    deep += &"[".repeat(130);
    deep += &"]".repeat(130);
    deep += "}}";
    let mut bodies: Vec<Vec<u8>> = [
        r#"{"#,
        r#"42"#,
        r#"[]"#,
        r#"{"jsonrpc":"1.0","id":1,"method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"id":1,"method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"task.cancel","params":{"taskId":null}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"task.cancel"}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"task.cancel","result":1}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":5}"#,
        r#"{"jsonrpc":"2.0","method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"session.heartbeat","params":{"seq":1,"sentQpc":1}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"future.method","params":5}"#,
        r#"{"jsonrpc":"2.0","id":9007199254740992,"method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":1.5,"method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":null,"method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":true,"method":"future.x","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":4}"#,
        r#"{"jsonrpc":"2.0","result":1}"#,
        r#"{"jsonrpc":"2.0","id":4,"result":1,"error":{}}"#,
        r#"{"jsonrpc":"2.0","id":4,"error":5}"#,
        r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32600,"message":"x"}}"#,
        r#"{"jsonrpc":"2.0","id":"a","method":"task.cancel","params":{"taskId":"a"},"result":null}"#,
        r#"{"jsonrpc":"2.0","method":"session.heartbeat","params":{"seq":-1,"sentQpc":1}}"#,
        r#"{"jsonrpc":"2.0","method":"future.note","params":[1]}"#,
        r#"{"jsonrpc":"2.0","method":"future.note","params":[1]}"#,
        r#"{"jsonrpc":"2.0","method":"future.note","params":"no"}"#,
        r#"{"jsonrpc":"2.0","id":"s","method":"future.req","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":"s","method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"session.stats","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"task.cancel","params":{"taskId":"a","more":1},"extra":1}"#,
        r#"{"jsonrpc":"2.0","id":-5,"method":"task.cancel","params":{"taskId":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"settings.set","params":{"key":"k","value":1e400}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"settings.set","params":{"key":"k","value":9007199254740993}}"#,
        r#"{"jsonrpc":"2.0","id":10,"method":"settings.get","params":{"key":"\ud83c"}}"#,
        r#"{"jsonrpc":"2.0","method":"session.protocolError","params":{"error":{"code":"X","params":{"n":1},"englishDetail":"d"}}}"#,
        r#"{"jsonrpc":"2.0","id":77,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":50,"result":{"accepted":"no"}}"#,
        r#"{"jsonrpc":"2.0","id":51,"result":{"accepted":true,"more":2}}"#,
        r#"{"jsonrpc":"2.0","id":52,"error":{"code":1,"message":"m","data":{"code":"C","params":{},"englishDetail":"m","x":1}}}"#,
        r#"{"jsonrpc":"2.0","id":"","method":"future.req","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"future.req","params":{},"jsonrpc2":1}"#,
    ]
    .iter()
    .map(|body| body.as_bytes().to_vec())
    .collect();
    for value in [
        error(json!(-32600), "x", "y"),
        error(json!(7), "x", "x"),
        error(json!("x"), "x", "x"),
        error(json!(-32600), "x", "x"),
        json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"x","data":{"code":"C","params":{},"englishDetail":"x"}}}),
        json!({"jsonrpc":"2.0","id":77,"error":{"code":-32700,"message":"x","data":{"code":"C","params":{},"englishDetail":"x"}}}),
    ] {
        bodies.push(serde_json::to_vec(&value).unwrap());
    }
    bodies.push(deep.into_bytes());
    bodies.push(b"{\"jsonrpc\":\"2.0\",\"method\":\"\xff\"}".to_vec());
    bodies.push(b"   ".to_vec());
    bodies
}

/// Feeds the corpus through one endpoint, and through another in one chunk, and describes everything it answered.
fn answers() -> String {
    let mut endpoint = Endpoint::new(10000, 3, "core", Some("audio"));
    for id in [4, 50, 51, 52] {
        endpoint
            .send_request::<TaskCancelMethod>(
                Id::Number(id),
                &TaskCancel {
                    task_id: "t".into(),
                },
            )
            .unwrap();
    }
    let mut out = String::new();
    let mut chunk = Vec::new();
    for body in malformed_corpus() {
        let wire = frame(&body);
        chunk.extend_from_slice(&wire);
        out += &format!("{:?}\n", endpoint.feed(&wire));
    }
    let mut oversized = frame(&[b'x'; 10001]);
    oversized.extend_from_slice(b"Content-Length: 3\r\nContent-Type: text/plain\r\n\r\n{}x");
    oversized.extend_from_slice(b"Content-Length: no\r\n\r\n");
    out += &format!("{:?}\n", endpoint.feed(&oversized));
    out += &format!(
        "{:?} {} {}\n",
        endpoint.stats.result(),
        endpoint.unknown_fields,
        endpoint.peer_role()
    );
    let mut whole = Endpoint::new(10000, 3, "core", None);
    let hello = whole
        .send_request::<SessionHelloMethod>(Id::Number(0), &hello("openRole"))
        .unwrap();
    let mut endpoint = Endpoint::new(10000, 3, "core", None);
    let mut bytes = hello;
    bytes.extend_from_slice(&chunk);
    out += &format!("{:?}\n", endpoint.feed(&bytes));
    out += &format!("{:?} {}\n", endpoint.stats.result(), endpoint.peer_role());
    out
}

fn hello(role: &str) -> Hello {
    Hello {
        protocol: ProtocolVersion { major: 0, minor: 1 },
        role: Role(role.into()),
        instance: "one".into(),
        pid: 1,
        process_start_time: "1".into(),
        build_id: "test".into(),
        capabilities: vec!["common".into()],
        max_message_bytes: 10000,
        qpc_frequency: 10000000,
    }
}

#[test]
fn feed_answers_every_class_of_malformed_input_as_before() {
    let actual = answers();
    if std::env::var_os("UTAI_PRINT_ANSWERS").is_some() {
        println!("BEGIN ANSWERS\n{actual}END ANSWERS");
    }
    let expected = ANSWERS;
    assert_eq!(actual, expected);
}

const ANSWERS: &str = r###"[Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: EOF while parsing an object at line 1 column 1", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: EOF while parsing an object at line 1 column 1" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: EOF while parsing an object at line 1 column 1" })]
[Reply(Error { id: None, error: RpcError { code: -32600, message: "JSON-RPC must be an object", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC must be an object" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC must be an object" })]
[Reply(Error { id: None, error: RpcError { code: -32600, message: "JSON-RPC must be an object", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC must be an object" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC must be an object" })]
[Reply(Error { id: Some(Number(1)), error: RpcError { code: -32600, message: "JSON-RPC version must be 2.0", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC version must be 2.0" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC version must be 2.0" })]
[Reply(Error { id: Some(Number(1)), error: RpcError { code: -32600, message: "JSON-RPC version must be 2.0", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC version must be 2.0" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON-RPC version must be 2.0" })]
[Reply(Error { id: Some(Number(1)), error: RpcError { code: -32602, message: "missing or null required field taskId", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "missing or null required field taskId" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "missing or null required field taskId" })]
[Reply(Error { id: Some(Number(1)), error: RpcError { code: -32602, message: "missing or null required field taskId", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "missing or null required field taskId" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "missing or null required field taskId" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "ambiguous request envelope" })]
[Reply(Error { id: Some(Number(1)), error: RpcError { code: -32600, message: "method must be a string", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "method must be a string" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "method must be a string" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "method direction mismatch" })]
[Reply(Error { id: Some(Number(2)), error: RpcError { code: -32602, message: "method direction mismatch", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "method direction mismatch" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "method direction mismatch" })]
[Reply(Error { id: Some(Number(3)), error: RpcError { code: -32600, message: "invalid unknown method params", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid unknown method params" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid unknown method params" })]
[Reply(Error { id: None, error: RpcError { code: -32600, message: "unsafe request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsafe request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsafe request identifier" })]
[Reply(Error { id: None, error: RpcError { code: -32600, message: "unsafe request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsafe request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsafe request identifier" })]
[Reply(Error { id: None, error: RpcError { code: -32600, message: "invalid request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid request identifier" })]
[Reply(Error { id: None, error: RpcError { code: -32600, message: "invalid request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid request identifier" })]
[Reply(Error { id: Some(Number(4)), error: RpcError { code: -32600, message: "response requires exactly one result or error", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "response requires exactly one result or error" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "response requires exactly one result or error" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "response requires id" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "response requires exactly one result or error" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "error must be an object" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "error requires data" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "ambiguous request envelope" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid u64, width or safe JSON range" })]
[UnknownNotification { method: "future.note", first: true }]
[UnknownNotification { method: "future.note", first: false }]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid unknown method params" })]
[Reply(Error { id: Some(String("s")), error: RpcError { code: -32601, message: "unknown request method", data: ErrorObject { code: "IPC_METHOD_NOT_FOUND", params: {"component": String("core"), "method": String("future.req")}, english_detail: "unknown request method" } } })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "duplicate incoming request id" })]
[Reply(Response { id: Number(5), result: Object {"byMethod": Object {"<protocol>": Object {"bytesIn": Number(64), "bytesOut": Number(0), "maxBytes": Number(35), "msgsIn": Number(5), "msgsOut": Number(0)}, "future.method": Object {"bytesIn": Number(60), "bytesOut": Number(0), "maxBytes": Number(60), "msgsIn": Number(1), "msgsOut": Number(0)}, "future.note": Object {"bytesIn": Number(106), "bytesOut": Number(0), "maxBytes": Number(53), "msgsIn": Number(2), "msgsOut": Number(0)}, "future.req": Object {"bytesIn": Number(60), "bytesOut": Number(0), "maxBytes": Number(60), "msgsIn": Number(1), "msgsOut": Number(0)}, "future.x": Object {"bytesIn": Number(59), "bytesOut": Number(0), "maxBytes": Number(59), "msgsIn": Number(1), "msgsOut": Number(0)}, "session.heartbeat": Object {"bytesIn": Number(84), "bytesOut": Number(0), "maxBytes": Number(84), "msgsIn": Number(1), "msgsOut": Number(0)}, "session.stats": Object {"bytesIn": Number(61), "bytesOut": Number(0), "maxBytes": Number(61), "msgsIn": Number(1), "msgsOut": Number(0)}, "task.cancel": Object {"bytesIn": Number(551), "bytesOut": Number(287), "maxBytes": Number(86), "msgsIn": Number(8), "msgsOut": Number(4)}}, "sinceQpc": Number(3)} })]
[Message(Request { id: Number(6), method: "task.cancel", params: Object {"taskId": String("a")} })]
[Message(Request { id: Number(-5), method: "task.cancel", params: Object {"taskId": String("a")} })]
[Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: number out of range at line 1 column 81", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: number out of range at line 1 column 81" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: number out of range at line 1 column 81" })]
[Reply(Error { id: Some(Number(8)), error: RpcError { code: -32602, message: "integer outside safe JSON range", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "integer outside safe JSON range" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "integer outside safe JSON range" })]
[Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: unexpected end of hex escape at line 1 column 73", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: unexpected end of hex escape at line 1 column 73" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: unexpected end of hex escape at line 1 column 73" })]
[Message(Notification { method: "session.protocolError", params: Object {"error": Object {"code": String("X"), "englishDetail": String("d"), "params": Object {"n": Number(1)}}} })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsolicited response" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid bool, width or safe JSON range" })]
[Message(Response { id: Number(51), result: Object {"accepted": Bool(true)} })]
[Message(Error { id: Some(Number(52)), error: RpcError { code: 1, message: "m", data: ErrorObject { code: "C", params: {}, english_detail: "m" } } })]
[Reply(Error { id: Some(String("")), error: RpcError { code: -32601, message: "unknown request method", data: ErrorObject { code: "IPC_METHOD_NOT_FOUND", params: {"component": String("core"), "method": String("future.req")}, english_detail: "unknown request method" } } })]
[Reply(Error { id: Some(Number(11)), error: RpcError { code: -32601, message: "unknown request method", data: ErrorObject { code: "IPC_METHOD_NOT_FOUND", params: {"component": String("core"), "method": String("future.req")}, english_detail: "unknown request method" } } })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "error message must equal English detail" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsupported JSON-RPC error mapping" })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid type: string \"x\", expected i32" })]
[Message(Error { id: Some(Number(4)), error: RpcError { code: -32600, message: "x", data: ErrorObject { code: "C", params: {}, english_detail: "x" } } })]
[Message(Error { id: None, error: RpcError { code: -32700, message: "x", data: ErrorObject { code: "C", params: {}, english_detail: "x" } } })]
[ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsolicited error response" })]
[Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: recursion limit exceeded at line 1 column 202", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: recursion limit exceeded at line 1 column 202" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: recursion limit exceeded at line 1 column 202" })]
[Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: invalid unicode code point at line 1 column 28", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: invalid unicode code point at line 1 column 28" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: invalid unicode code point at line 1 column 28" })]
[Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: EOF while parsing a value at line 1 column 3", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: EOF while parsing a value at line 1 column 3" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "JSON parse error: EOF while parsing a value at line 1 column 3" })]
[Reply(Notification { method: "session.protocolError", params: Object {"error": Object {"code": String("IPC_MESSAGE_TOO_LARGE"), "englishDetail": String("message exceeds configured maximum"), "params": Object {"limit_bytes": Number(10000), "size_bytes": Number(10001)}}} }), ProtocolError(ErrorObject { code: "IPC_MESSAGE_TOO_LARGE", params: {"limit_bytes": Number(10000), "size_bytes": Number(10001)}, english_detail: "message exceeds configured maximum" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "unsupported content type" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("audio")}, english_detail: "invalid or duplicate content length" })]
SessionStatsResult { since_qpc: 3, by_method: {"<protocol>": MethodStats { msgs_in: 10, bytes_in: 593, msgs_out: 0, bytes_out: 0, max_bytes: 338 }, "future.method": MethodStats { msgs_in: 1, bytes_in: 60, msgs_out: 0, bytes_out: 0, max_bytes: 60 }, "future.note": MethodStats { msgs_in: 2, bytes_in: 106, msgs_out: 0, bytes_out: 0, max_bytes: 53 }, "future.req": MethodStats { msgs_in: 3, bytes_in: 191, msgs_out: 0, bytes_out: 0, max_bytes: 72 }, "future.x": MethodStats { msgs_in: 1, bytes_in: 59, msgs_out: 0, bytes_out: 0, max_bytes: 59 }, "session.heartbeat": MethodStats { msgs_in: 1, bytes_in: 84, msgs_out: 0, bytes_out: 0, max_bytes: 84 }, "session.protocolError": MethodStats { msgs_in: 1, bytes_in: 119, msgs_out: 0, bytes_out: 0, max_bytes: 119 }, "session.stats": MethodStats { msgs_in: 1, bytes_in: 61, msgs_out: 0, bytes_out: 0, max_bytes: 61 }, "settings.set": MethodStats { msgs_in: 1, bytes_in: 94, msgs_out: 0, bytes_out: 0, max_bytes: 94 }, "task.cancel": MethodStats { msgs_in: 13, bytes_in: 1004, msgs_out: 4, bytes_out: 287, max_bytes: 116 }} } 5 audio
[Message(Request { id: Number(0), method: "session.hello", params: Object {"buildId": String("test"), "capabilities": Array [String("common")], "instance": String("one"), "maxMessageBytes": Number(10000), "pid": Number(1), "processStartTime": String("1"), "protocol": Object {"major": Number(0), "minor": Number(1)}, "qpcFrequency": Number(10000000), "role": String("openRole")} }), Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: EOF while parsing an object at line 1 column 1", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: EOF while parsing an object at line 1 column 1" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: EOF while parsing an object at line 1 column 1" }), Reply(Error { id: None, error: RpcError { code: -32600, message: "JSON-RPC must be an object", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC must be an object" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC must be an object" }), Reply(Error { id: None, error: RpcError { code: -32600, message: "JSON-RPC must be an object", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC must be an object" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC must be an object" }), Reply(Error { id: Some(Number(1)), error: RpcError { code: -32600, message: "JSON-RPC version must be 2.0", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC version must be 2.0" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC version must be 2.0" }), Reply(Error { id: Some(Number(1)), error: RpcError { code: -32600, message: "JSON-RPC version must be 2.0", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC version must be 2.0" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON-RPC version must be 2.0" }), Reply(Error { id: Some(Number(1)), error: RpcError { code: -32602, message: "missing or null required field taskId", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "missing or null required field taskId" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "missing or null required field taskId" }), Reply(Error { id: Some(Number(1)), error: RpcError { code: -32602, message: "missing or null required field taskId", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "missing or null required field taskId" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "missing or null required field taskId" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "ambiguous request envelope" }), Reply(Error { id: Some(Number(1)), error: RpcError { code: -32600, message: "method must be a string", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "method must be a string" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "method must be a string" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "method direction mismatch" }), Reply(Error { id: Some(Number(2)), error: RpcError { code: -32602, message: "method direction mismatch", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "method direction mismatch" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "method direction mismatch" }), Reply(Error { id: Some(Number(3)), error: RpcError { code: -32600, message: "invalid unknown method params", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid unknown method params" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid unknown method params" }), Reply(Error { id: None, error: RpcError { code: -32600, message: "unsafe request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsafe request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsafe request identifier" }), Reply(Error { id: None, error: RpcError { code: -32600, message: "unsafe request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsafe request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsafe request identifier" }), Reply(Error { id: None, error: RpcError { code: -32600, message: "invalid request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid request identifier" }), Reply(Error { id: None, error: RpcError { code: -32600, message: "invalid request identifier", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid request identifier" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid request identifier" }), Reply(Error { id: Some(Number(4)), error: RpcError { code: -32600, message: "response requires exactly one result or error", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "response requires exactly one result or error" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "response requires exactly one result or error" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "response requires id" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "response requires exactly one result or error" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "error must be an object" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "error requires data" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "ambiguous request envelope" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid u64, width or safe JSON range" }), UnknownNotification { method: "future.note", first: true }, UnknownNotification { method: "future.note", first: false }, ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid unknown method params" }), Reply(Error { id: Some(String("s")), error: RpcError { code: -32601, message: "unknown request method", data: ErrorObject { code: "IPC_METHOD_NOT_FOUND", params: {"component": String("core"), "method": String("future.req")}, english_detail: "unknown request method" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "duplicate incoming request id" }), Reply(Response { id: Number(5), result: Object {"byMethod": Object {"<protocol>": Object {"bytesIn": Number(64), "bytesOut": Number(0), "maxBytes": Number(35), "msgsIn": Number(5), "msgsOut": Number(0)}, "future.method": Object {"bytesIn": Number(60), "bytesOut": Number(0), "maxBytes": Number(60), "msgsIn": Number(1), "msgsOut": Number(0)}, "future.note": Object {"bytesIn": Number(106), "bytesOut": Number(0), "maxBytes": Number(53), "msgsIn": Number(2), "msgsOut": Number(0)}, "future.req": Object {"bytesIn": Number(60), "bytesOut": Number(0), "maxBytes": Number(60), "msgsIn": Number(1), "msgsOut": Number(0)}, "future.x": Object {"bytesIn": Number(59), "bytesOut": Number(0), "maxBytes": Number(59), "msgsIn": Number(1), "msgsOut": Number(0)}, "session.heartbeat": Object {"bytesIn": Number(84), "bytesOut": Number(0), "maxBytes": Number(84), "msgsIn": Number(1), "msgsOut": Number(0)}, "session.hello": Object {"bytesIn": Number(250), "bytesOut": Number(0), "maxBytes": Number(250), "msgsIn": Number(1), "msgsOut": Number(0)}, "session.stats": Object {"bytesIn": Number(61), "bytesOut": Number(0), "maxBytes": Number(61), "msgsIn": Number(1), "msgsOut": Number(0)}, "task.cancel": Object {"bytesIn": Number(551), "bytesOut": Number(0), "maxBytes": Number(86), "msgsIn": Number(8), "msgsOut": Number(0)}}, "sinceQpc": Number(3)} }), Message(Request { id: Number(6), method: "task.cancel", params: Object {"taskId": String("a")} }), Message(Request { id: Number(-5), method: "task.cancel", params: Object {"taskId": String("a")} }), Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: number out of range at line 1 column 81", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: number out of range at line 1 column 81" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: number out of range at line 1 column 81" }), Reply(Error { id: Some(Number(8)), error: RpcError { code: -32602, message: "integer outside safe JSON range", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "integer outside safe JSON range" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "integer outside safe JSON range" }), Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: unexpected end of hex escape at line 1 column 73", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: unexpected end of hex escape at line 1 column 73" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: unexpected end of hex escape at line 1 column 73" }), Message(Notification { method: "session.protocolError", params: Object {"error": Object {"code": String("X"), "englishDetail": String("d"), "params": Object {"n": Number(1)}}} }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsolicited response" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsolicited response" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsolicited response" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsolicited error response" }), Reply(Error { id: Some(String("")), error: RpcError { code: -32601, message: "unknown request method", data: ErrorObject { code: "IPC_METHOD_NOT_FOUND", params: {"component": String("core"), "method": String("future.req")}, english_detail: "unknown request method" } } }), Reply(Error { id: Some(Number(11)), error: RpcError { code: -32601, message: "unknown request method", data: ErrorObject { code: "IPC_METHOD_NOT_FOUND", params: {"component": String("core"), "method": String("future.req")}, english_detail: "unknown request method" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "error message must equal English detail" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsupported JSON-RPC error mapping" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "invalid type: string \"x\", expected i32" }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsolicited error response" }), Message(Error { id: None, error: RpcError { code: -32700, message: "x", data: ErrorObject { code: "C", params: {}, english_detail: "x" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "unsolicited error response" }), Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: recursion limit exceeded at line 1 column 202", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: recursion limit exceeded at line 1 column 202" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: recursion limit exceeded at line 1 column 202" }), Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: invalid unicode code point at line 1 column 28", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: invalid unicode code point at line 1 column 28" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: invalid unicode code point at line 1 column 28" }), Reply(Error { id: None, error: RpcError { code: -32700, message: "JSON parse error: EOF while parsing a value at line 1 column 3", data: ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: EOF while parsing a value at line 1 column 3" } } }), ProtocolError(ErrorObject { code: "IPC_FRAME_MALFORMED", params: {"component": String("openRole")}, english_detail: "JSON parse error: EOF while parsing a value at line 1 column 3" })]
SessionStatsResult { since_qpc: 3, by_method: {"<protocol>": MethodStats { msgs_in: 10, bytes_in: 593, msgs_out: 0, bytes_out: 0, max_bytes: 338 }, "future.method": MethodStats { msgs_in: 1, bytes_in: 60, msgs_out: 0, bytes_out: 0, max_bytes: 60 }, "future.note": MethodStats { msgs_in: 2, bytes_in: 106, msgs_out: 0, bytes_out: 0, max_bytes: 53 }, "future.req": MethodStats { msgs_in: 3, bytes_in: 191, msgs_out: 0, bytes_out: 0, max_bytes: 72 }, "future.x": MethodStats { msgs_in: 1, bytes_in: 59, msgs_out: 0, bytes_out: 0, max_bytes: 59 }, "session.heartbeat": MethodStats { msgs_in: 1, bytes_in: 84, msgs_out: 0, bytes_out: 0, max_bytes: 84 }, "session.hello": MethodStats { msgs_in: 1, bytes_in: 250, msgs_out: 0, bytes_out: 0, max_bytes: 250 }, "session.protocolError": MethodStats { msgs_in: 1, bytes_in: 119, msgs_out: 0, bytes_out: 0, max_bytes: 119 }, "session.stats": MethodStats { msgs_in: 1, bytes_in: 61, msgs_out: 0, bytes_out: 0, max_bytes: 61 }, "settings.set": MethodStats { msgs_in: 1, bytes_in: 94, msgs_out: 0, bytes_out: 0, max_bytes: 94 }, "task.cancel": MethodStats { msgs_in: 10, bytes_in: 713, msgs_out: 0, bytes_out: 0, max_bytes: 90 }} } openRole
"###;

/// The encoder as it was when it serialized an envelope, parsed it again, projected it and serialized it once more.
fn encode_by_round_trip(envelope: &Envelope, component: &str) -> Result<Vec<u8>, ErrorObject> {
    let v = match envelope {
        Envelope::Request { id, method, params } => {
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        }
        Envelope::Notification { method, params } => {
            json!({"jsonrpc":"2.0","method":method,"params":params})
        }
        Envelope::Response { id, result } => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Envelope::Error { id, error } => json!({"jsonrpc":"2.0","id":id,"error":error}),
    };
    runtime::project("JsonValue", v.clone()).map_err(|e| malformed(component, e.detail))?;
    let bytes = serde_json::to_vec(&v).map_err(|e| malformed(component, e.to_string()))?;
    let decoded = envelope::decode(&bytes, None, component)?;
    if let Envelope::Request { method, .. } | Envelope::Notification { method, .. } =
        &decoded.envelope
        && lookup(method).is_none()
    {
        return Err(malformed(component, "outbound method is not generated"));
    }
    match decoded.envelope {
        Envelope::Request { id, method, params } => {
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
                .map_err(|e| malformed(component, e.to_string()))
        }
        Envelope::Notification { method, params } => {
            serde_json::to_vec(&json!({"jsonrpc":"2.0","method":method,"params":params}))
                .map_err(|e| malformed(component, e.to_string()))
        }
        _ => Ok(bytes),
    }
}

/// Finite floats of every kind: computed values in full precision, tiny and negative ones, and random bit patterns
/// that the number rule lets through.
fn floats(count: usize, mut seed: u64) -> Vec<f64> {
    let mut out = Vec::new();
    while out.len() < count {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let x = match out.len() % 4 {
            0 => (seed >> 11) as f64 / (1u64 << 53) as f64 * 1000.0,
            1 => -((seed >> 11) as f64) / 3.0e30,
            2 => (seed >> 40) as f64 / 1000.0,
            _ => f64::from_bits(seed),
        };
        if x.is_finite() && (x.fract() != 0.0 || x.abs() <= 9007199254740991.0) {
            out.push(x);
        }
    }
    out
}
fn nested(levels: usize) -> Value {
    (0..levels).fold(json!(1.5), |inner, _| json!([inner]))
}

fn envelopes() -> Vec<Envelope> {
    let request = |id: Id, method: &str, params: Value| Envelope::Request {
        id,
        method: method.into(),
        params,
    };
    let notification = |method: &str, params: Value| Envelope::Notification {
        method: method.into(),
        params,
    };
    let response = |id: Id, result: Value| Envelope::Response { id, result };
    let error = |id: Option<Id>, code: i32, message: &str, params: Value| Envelope::Error {
        id,
        error: RpcError {
            code,
            message: message.into(),
            data: ErrorObject {
                code: "IPC_PEER_GONE".into(),
                params: serde_json::from_value(params).unwrap(),
                english_detail: "gone".into(),
            },
        },
    };
    let many = json!(floats(4000, 7));
    let mut out = vec![
        envelope::request::<TaskCancelMethod>(
            Id::Number(1),
            &TaskCancel {
                task_id: "a\u{3042}\n\"".into(),
            },
            "test",
        )
        .unwrap(),
        envelope::notification::<SessionHeartbeatMethod>(
            &Heartbeat {
                seq: 1,
                sent_qpc: -2,
                busy: None,
            },
            "test",
        )
        .unwrap(),
        request(Id::Number(2), SETTINGS_SET, json!({"key":"k","value":many})),
        request(
            Id::Number(3),
            SETTINGS_GET,
            json!({"key":null,"extra":[1,2]}),
        ),
        request(Id::Number(4), SETTINGS_GET, Value::Null),
        request(
            Id::Number(5),
            TASK_CANCEL,
            json!({"taskId":"a","x":9007199254740992u64}),
        ),
        request(
            Id::Number(6),
            TASK_CANCEL,
            json!({"taskId":"a","x":-1.5e-300}),
        ),
        request(Id::Number(7), "future.method", json!({})),
        request(Id::Number(8), "future.method", json!("x")),
        request(
            Id::Number(9),
            SESSION_HEARTBEAT,
            json!({"seq":1,"sentQpc":1}),
        ),
        notification(TASK_CANCEL, json!({"taskId":"a"})),
        notification("future.note", json!([])),
        notification(
            ENGINE_GLITCHES,
            json!({"underruns":1,"starvation":0,"clockDiscontinuities":0,"rebuildsByReason":{"x":2},
                "poolBytes":3,"readAheadFillFrames":4,"callbackUs":{"p50":floats(1, 3)[0],"p99":0.1,"max":1e-7},"more":true}),
        ),
        notification(
            SESSION_PROTOCOL_ERROR,
            json!({"error":{"code":"X","params":{"floats":floats(200, 11),"deep":nested(20)},"englishDetail":"d"}}),
        ),
        response(Id::Number(10), json!({"items": many, "x": null})),
        response(Id::String("r".into()), Value::Null),
        response(Id::Number(11), json!({"n": 9007199254740992u64})),
        response(Id::Number(12), json!({"n": -9007199254740991i64})),
        error(Some(Id::Number(13)), 1, "gone", json!({"component":"core"})),
        error(None, -32601, "gone", json!({"floats": floats(50, 5)})),
        error(Some(Id::Number(14)), 7, "gone", json!({})),
        error(Some(Id::Number(15)), -32600, "other", json!({})),
        error(Some(Id::Number(16)), -32600, "gone", json!({"n": 1e300})),
        error(
            Some(Id::Number(17)),
            -32603,
            "gone",
            json!({"deep": nested(130)}),
        ),
    ];
    for id in [
        Id::Number(9007199254740991),
        Id::Number(9007199254740992),
        Id::Number(-9007199254740991),
        Id::Number(i64::MIN),
        Id::String(String::new()),
        Id::String("i".repeat(256)),
        Id::String("i".repeat(257)),
        Id::String("\u{3042}".repeat(90)),
    ] {
        out.push(request(id.clone(), TASK_CANCEL, json!({"taskId":"a"})));
        out.push(response(id.clone(), json!({"accepted":true})));
        out.push(error(Some(id), 1, "gone", json!({})));
    }
    // The decoder refuses more than 127 nested containers; the envelope and the params are two of them.
    for levels in 120..=128 {
        out.push(request(
            Id::Number(18),
            SETTINGS_SET,
            json!({"key":"k","value":nested(levels)}),
        ));
        out.push(response(Id::Number(19), nested(levels)));
        out.push(notification("future.deep", nested(levels)));
    }
    for (index, x) in floats(400, 13).into_iter().enumerate() {
        out.push(request(
            Id::Number(20),
            SETTINGS_SET,
            json!({"key":"k","value":{"x":x,"i":index}}),
        ));
    }
    out
}

#[test]
fn encode_writes_the_bytes_of_the_round_trip_and_refuses_what_it_refused() {
    let (mut written, mut refused) = (0, 0);
    for envelope in envelopes() {
        let expected = encode_by_round_trip(&envelope, "test");
        let actual = envelope::encode(&envelope, "test");
        let case = format!("{envelope:?}");
        let case = &case[..case.len().min(300)];
        assert_eq!(actual, expected, "{case}");
        if expected.is_ok() {
            written += 1;
        } else {
            refused += 1;
        }
    }
    println!("envelopes written alike: {written}, refused alike: {refused}");
    assert!(written > 400 && refused > 15, "{written} {refused}");
}

/// The first number is one that serde_json reads as its neighbour when its feature float_roundtrip is off.
#[test]
fn a_double_arrives_as_the_one_that_was_sent() {
    let numbers = [3.2798866426639313e-9].into_iter().chain(floats(1000, 17));
    for x in numbers {
        for sent in [
            Envelope::Request {
                id: Id::Number(1),
                method: SETTINGS_SET.into(),
                params: json!({"key":"k","value":x}),
            },
            Envelope::Response {
                id: Id::Number(1),
                result: json!({"values":{"k":x}}),
            },
        ] {
            let body = envelope::encode(&sent, "test").unwrap();
            let arrived = envelope::decode(&body, Some(SETTINGS_GET), "test").unwrap();
            assert_eq!(arrived.envelope, sent);
        }
    }
}

fn heartbeat_params() -> Value {
    json!({"seq":1,"sentQpc":2,"busy":{"reason":"x".repeat(1_000_000),"untilQpc":3}})
}

#[test]
fn feed_parses_a_body_once() {
    let notification = Envelope::Notification {
        method: SESSION_HEARTBEAT.into(),
        params: heartbeat_params(),
    };
    let body = envelope::encode(&notification, "test").unwrap();
    let wire = frame(&body);
    let (parse, value) = allocated(|| serde_json::from_slice::<Value>(&body).unwrap());
    let params = value["params"].clone();
    let (projection, _) = allocated(|| runtime::project("Heartbeat", params).unwrap());
    let mut receiver = Endpoint::new(1 << 21, 0, "core", Some("test"));
    let (feed, events) = allocated(|| receiver.feed(&wire));
    assert!(
        matches!(&events[..], [Event::Message(_)]),
        "{:?}",
        events.len()
    );
    let needed = body.len() + parse + projection;
    println!(
        "feed allocated {feed} bytes; a copy of the body, one parse and the projection are {needed}"
    );
    assert!(feed <= needed + parse / 2, "{feed} > {needed}");
}

#[test]
fn encode_writes_a_response_without_copying_it() {
    let items: Vec<Value> = (0..20000)
        .map(|i| json!({"id": format!("note-{i:08}"), "tick": i * 480, "value": 60.5}))
        .collect();
    let response = Envelope::Response {
        id: Id::Number(1),
        result: json!({ "items": items }),
    };
    let (encode, bytes) = allocated(|| envelope::encode(&response, "test").unwrap());
    println!("encode of {} bytes allocated {encode} bytes", bytes.len());
    assert!(encode <= 2 * bytes.len() + 4096, "{encode}");
}

#[test]
fn encode_copies_the_params_of_a_notification_once() {
    let params = heartbeat_params();
    let notification = Envelope::Notification {
        method: SESSION_HEARTBEAT.into(),
        params: params.clone(),
    };
    let (copy, owned) = allocated(|| params.clone());
    let (projection, _) = allocated(|| runtime::project("Heartbeat", owned).unwrap());
    let (encode, bytes) = allocated(|| envelope::encode(&notification, "test").unwrap());
    let needed = copy + projection + 2 * bytes.len();
    println!(
        "encode allocated {encode} bytes; one copy, the projection and the output are {needed}"
    );
    assert!(encode <= needed + 4096, "{encode} > {needed}");
}

fn hello_frame(id: i64, role: &str, major: u16) -> Vec<u8> {
    let mut hello = hello(role);
    hello.protocol.major = major;
    let request = envelope::request::<SessionHelloMethod>(Id::Number(id), &hello, role).unwrap();
    frame(&envelope::encode(&request, role).unwrap())
}
fn errors(events: &[Event]) -> Vec<&ErrorObject> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::ProtocolError(error) => Some(error),
            _ => None,
        })
        .collect()
}
/// The error response that refuses a later hello, checked, with the role it names.
fn refused_hello(events: &[Event], id: i64) -> (Envelope, String) {
    let reply = events
        .iter()
        .find_map(|event| match event {
            Event::Reply(
                reply @ Envelope::Error {
                    id: Some(Id::Number(n)),
                    ..
                },
            ) if *n == id => Some(reply.clone()),
            _ => None,
        })
        .expect("error response to the later hello");
    let Envelope::Error { error, .. } = &reply else {
        unreachable!()
    };
    assert_eq!(error.code, utai_protocol::constants::INVALID_REQUEST);
    assert_eq!(
        error.data.code,
        utai_protocol::constants::IPC_FRAME_MALFORMED
    );
    let role = error.data.params["component"].as_str().unwrap().to_owned();
    (reply, role)
}

#[test]
fn only_the_first_hello_gives_the_peer_its_role() {
    let mut bytes = hello_frame(0, "shell", 0);
    bytes.extend_from_slice(&hello_frame(1, "core", 0));
    bytes.extend_from_slice(&frame(b"{"));
    bytes.extend_from_slice(b"Content-Length: invalid\r\n\r\n");
    for split in 0..=bytes.len() {
        let mut endpoint = Endpoint::new(10000, 0, "guardian", Some("test"));
        let mut events = endpoint.feed(&bytes[..split]);
        events.extend(endpoint.feed(&bytes[split..]));
        let messages: Vec<_> = events
            .iter()
            .filter(|event| matches!(event, Event::Message(_)))
            .collect();
        assert!(
            matches!(
                &messages[..],
                [Event::Message(Envelope::Request {
                    id: Id::Number(0),
                    ..
                })]
            ),
            "{split}: {messages:?}"
        );
        let (reply, role) = refused_hello(&events, 1);
        assert_eq!(role, "shell");
        let errors = errors(&events);
        assert_eq!(errors.len(), 3, "{split}");
        assert!(
            errors.iter().all(|e| e.params["component"] == "shell"),
            "{split}"
        );
        assert_eq!(endpoint.peer_role(), "shell");
        endpoint.send_reply(&reply).unwrap();
        let stats = endpoint.stats.result();
        assert_eq!(
            (
                stats.by_method[SESSION_HELLO].msgs_in,
                stats.by_method[SESSION_HELLO].msgs_out
            ),
            (2, 1)
        );
        assert_eq!(endpoint.incoming_method(&Id::Number(1)), None);
    }
    println!("split points checked: {}", bytes.len() + 1);
}

#[test]
fn only_the_first_frame_can_give_the_peer_its_role() {
    let heartbeat = Heartbeat {
        seq: 1,
        sent_qpc: 2,
        busy: None,
    };
    let notification =
        envelope::notification::<SessionHeartbeatMethod>(&heartbeat, "test").unwrap();
    let request =
        envelope::request::<SessionStatsMethod>(Id::Number(5), &Empty {}, "test").unwrap();
    let firsts = [
        (
            "notification",
            frame(&envelope::encode(&notification, "test").unwrap()),
        ),
        (
            "request",
            frame(&envelope::encode(&request, "test").unwrap()),
        ),
        (
            "invalid hello",
            frame(br#"{"jsonrpc":"2.0","id":6,"method":"session.hello","params":{}}"#),
        ),
    ];
    // A server: a valid hello behind any other first frame gives no role, however the bytes are split.
    for (name, first) in &firsts {
        let mut bytes = first.clone();
        bytes.extend_from_slice(&hello_frame(1, "core", 0));
        for split in 0..=bytes.len() {
            let mut endpoint = Endpoint::new(10000, 0, "guardian", Some("test"));
            let mut events = endpoint.feed(&bytes[..split]);
            events.extend(endpoint.feed(&bytes[split..]));
            assert_eq!(endpoint.peer_role(), "test", "{name} {split}");
            let (_, role) = refused_hello(&events, 1);
            assert_eq!(role, "test", "{name} {split}");
            assert!(
                !events.iter().any(|event| matches!(
                    event,
                    Event::Message(Envelope::Request { method, .. }) if method == SESSION_HELLO
                )),
                "{name} {split}: {events:?}"
            );
            assert!(
                errors(&events)
                    .iter()
                    .all(|e| e.params["component"] == "test"),
                "{name} {split}: {events:?}"
            );
        }
    }
    // A client: the result of its own hello as the first frame gives the stated role.
    let mut result = serde_json::to_value(hello("audio")).unwrap();
    result["runId"] = "0123456789abcdef0123456789abcdef".into();
    let result: HelloResult = serde_json::from_value(result).unwrap();
    let answer = envelope::response::<SessionHelloMethod>(Id::Number(0), &result, "audio").unwrap();
    let answer = frame(&envelope::encode(&answer, "audio").unwrap());
    let client = || {
        let mut endpoint = Endpoint::new(10000, 0, "test", Some("guardian"));
        endpoint
            .send_request::<SessionHelloMethod>(Id::Number(0), &hello("test"))
            .unwrap();
        endpoint
    };
    let mut endpoint = client();
    endpoint.feed(&answer);
    assert_eq!(endpoint.peer_role(), "audio");
    // A hello request sent to a client gives no role and is refused, and the result behind it is no first frame.
    let mut bytes = hello_frame(7, "core", 0);
    bytes.extend_from_slice(&answer);
    for split in 0..=bytes.len() {
        let mut endpoint = client();
        let mut events = endpoint.feed(&bytes[..split]);
        events.extend(endpoint.feed(&bytes[split..]));
        assert_eq!(endpoint.peer_role(), "guardian", "{split}");
        let (_, role) = refused_hello(&events, 7);
        assert_eq!(role, "guardian", "{split}");
    }
}

#[test]
fn a_hello_refused_for_its_major_version_still_fixes_the_role() {
    let mut endpoint = Endpoint::new(10000, 0, "guardian", None);
    let mut bytes = hello_frame(0, "futureRole", 1);
    bytes.extend_from_slice(&hello_frame(1, "core", 0));
    let events = endpoint.feed(&bytes);
    assert!(matches!(&events[0], Event::Message(_)));
    assert_eq!(refused_hello(&events, 1).1, "futureRole");
    assert_eq!(endpoint.peer_role(), "futureRole");
    // On the client the hello result is the one; a hello request of the server after it is refused.
    let mut client = Endpoint::new(10000, 0, "shell", Some("guardian"));
    client
        .send_request::<SessionHelloMethod>(Id::Number(0), &hello("shell"))
        .unwrap();
    let mut result = serde_json::to_value(hello("server")).unwrap();
    result["runId"] = json!("0123456789abcdef0123456789abcdef");
    let mut bytes =
        frame(&serde_json::to_vec(&json!({"jsonrpc":"2.0","id":0,"result":result})).unwrap());
    bytes.extend_from_slice(&hello_frame(5, "core", 0));
    let events = client.feed(&bytes);
    assert!(matches!(
        &events[0],
        Event::Message(Envelope::Response { .. })
    ));
    assert_eq!(refused_hello(&events, 5).1, "server");
    assert_eq!(client.peer_role(), "server");
}

#[test]
fn a_connection_refuses_a_second_hello_and_keeps_the_checked_role() {
    use std::time::{Duration, Instant};
    let (a, b) = MemoryTransport::pair();
    let (server, mut raw) =
        suite::raw_server((a.into_parts(), b.into_parts()), 10000, Default::default());
    let bytes = raw
        .endpoint
        .send_request::<SessionHelloMethod>(Id::Number(77), &suite::hello("core", 10000))
        .unwrap();
    raw.write(&bytes);
    match server.next_event(Some(Instant::now() + Duration::from_secs(10))) {
        Some(ConnectionEvent::Event(Event::ProtocolError(error))) => {
            assert_eq!(error.params["component"], "test", "{error:?}")
        }
        other => panic!("the host must not get the second hello: {other:?}"),
    }
    match raw.next() {
        Event::Message(Envelope::Error {
            id: Some(Id::Number(77)),
            error,
        }) => {
            assert_eq!(error.code, utai_protocol::constants::INVALID_REQUEST);
            assert_eq!(error.data.params["component"], "test");
        }
        other => panic!("{other:?}"),
    }
    drop(raw);
    match suite::ended(&server) {
        EndReason::PeerClosed(error) => assert_eq!(error.params["component"], "test"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn unknown_method_names_are_kept_up_to_a_bound() {
    use utai_ipc::session::{MAX_METHOD_NAME_BYTES, MAX_UNKNOWN_METHODS, UNKNOWN_ROW};
    let mut endpoint = Endpoint::new(1 << 21, 0, "core", Some("audio"));
    let notify = |endpoint: &mut Endpoint, name: &str| {
        let body = json!({"jsonrpc":"2.0","method":name,"params":{}});
        match &endpoint.feed(&frame(&serde_json::to_vec(&body).unwrap()))[..] {
            [Event::UnknownNotification { method, first }] if method == name => *first,
            other => panic!("{other:?}"),
        }
    };
    let names: Vec<String> = (0..MAX_UNKNOWN_METHODS + 8)
        .map(|i| format!("future.n{i:03}"))
        .collect();
    let firsts: Vec<bool> = names
        .iter()
        .map(|name| notify(&mut endpoint, name))
        .collect();
    // Every kept name once, then once the first name that is not kept, and never again.
    let mut expected = vec![true; MAX_UNKNOWN_METHODS + 1];
    expected.resize(names.len(), false);
    assert_eq!(firsts, expected);
    assert!(!notify(&mut endpoint, &names[0]));
    assert!(!notify(&mut endpoint, &"x".repeat(1_000_000)));
    assert!(!notify(&mut endpoint, "<x>"));
    let mut fresh = Endpoint::new(1 << 21, 0, "core", Some("audio"));
    assert!(notify(&mut fresh, &"x".repeat(MAX_METHOD_NAME_BYTES)));
    assert!(notify(&mut fresh, &"y".repeat(MAX_METHOD_NAME_BYTES + 1)));
    assert!(!notify(&mut fresh, &"z".repeat(MAX_METHOD_NAME_BYTES + 1)));
    // Names in angle brackets are never rows of their own, so they cannot pass for the collective rows.
    assert!(notify(&mut fresh, "<x>"));
    let rows = fresh.stats.result().by_method;
    assert_eq!(
        rows.keys().map(String::as_str).collect::<Vec<_>>(),
        [UNKNOWN_ROW, "x".repeat(MAX_METHOD_NAME_BYTES).as_str()]
    );
    assert_eq!(rows[UNKNOWN_ROW].msgs_in, 3);
    // Unknown requests: no new rows, every message and its answer counted in the collective row.
    for i in 0..10 {
        let body = json!({"jsonrpc":"2.0","id":i,"method":format!("future.r{i}"),"params":{}});
        let events = endpoint.feed(&frame(&serde_json::to_vec(&body).unwrap()));
        let [Event::Reply(reply)] = &events[..] else {
            panic!("{events:?}")
        };
        endpoint.send_reply(reply).unwrap();
    }
    let rows = endpoint.stats.result().by_method;
    let kept: Vec<_> = rows
        .keys()
        .filter(|name| name.starts_with("future."))
        .collect();
    assert_eq!(kept.len(), MAX_UNKNOWN_METHODS, "{kept:?}");
    let collective = &rows[UNKNOWN_ROW];
    // Eight new names after the bound, the long name, the bracketed name and ten requests.
    assert_eq!(
        (collective.msgs_in, collective.msgs_out),
        (8 + 1 + 1 + 10, 10)
    );
    assert!(rows.keys().all(|name| name.len() <= MAX_METHOD_NAME_BYTES));
    let size = serde_json::to_vec(&endpoint.stats.result()).unwrap().len();
    println!("rows {}, stats result {size} bytes", rows.len());
    assert!(size < 16384);
}

#[test]
fn long_request_ids_are_refused_and_not_kept() {
    use utai_ipc::envelope::MAX_REQUEST_ID_BYTES;
    let request = |id: &str, params: Value| {
        frame(
            &serde_json::to_vec(
                &json!({"jsonrpc":"2.0","id":id,"method":TASK_CANCEL,"params":params}),
            )
            .unwrap(),
        )
    };
    let longest = "i".repeat(MAX_REQUEST_ID_BYTES);
    let long = "i".repeat(MAX_REQUEST_ID_BYTES + 1);
    let mut endpoint = Endpoint::new(1 << 21, 0, "core", Some("audio"));
    let events = endpoint.feed(&request(&longest, json!({"taskId":"a"})));
    assert!(matches!(&events[..], [Event::Message(_)]), "{events:?}");
    assert_eq!(
        endpoint.incoming_method(&Id::String(longest.clone())),
        Some(TASK_CANCEL)
    );
    for params in [json!({"taskId":"a"}), json!({"taskId":null})] {
        let events = endpoint.feed(&request(&long, params));
        let [
            Event::Reply(Envelope::Error { id: None, error }),
            Event::ProtocolError(diagnostic),
        ] = &events[..]
        else {
            panic!("{events:?}")
        };
        assert_eq!(error.code, utai_protocol::constants::INVALID_REQUEST);
        assert_eq!(&error.data, diagnostic);
        assert_eq!(
            diagnostic.code,
            utai_protocol::constants::IPC_FRAME_MALFORMED
        );
        assert_eq!(diagnostic.params["component"], "audio");
        assert_eq!(endpoint.incoming_method(&Id::String(long.clone())), None);
    }
    let huge = "i".repeat(1_000_000);
    let events = endpoint.feed(&request(&huge, json!({"taskId":"a"})));
    assert!(matches!(
        &events[0],
        Event::Reply(Envelope::Error { id: None, .. })
    ));
    // An id that the peer would refuse is not sent either.
    let error = endpoint
        .send_request::<TaskCancelMethod>(
            Id::String(long),
            &TaskCancel {
                task_id: "a".into(),
            },
        )
        .unwrap_err();
    assert_eq!(error.code, utai_protocol::constants::IPC_FRAME_MALFORMED);
    assert_eq!(error.params["component"], "core");
    endpoint
        .send_request::<TaskCancelMethod>(
            Id::String(longest),
            &TaskCancel {
                task_id: "a".into(),
            },
        )
        .unwrap();
}

#[test]
fn a_reply_that_is_given_up_releases_its_request() {
    use std::time::{Duration, Instant};
    let mut endpoint = Endpoint::new(10000, 0, "core", Some("audio"));
    endpoint.feed(&frame(
        br#"{"jsonrpc":"2.0","id":3,"method":"task.cancel","params":{"taskId":"a"}}"#,
    ));
    assert!(endpoint.forget_request(&Id::Number(3)));
    assert!(!endpoint.forget_request(&Id::Number(3)));
    assert_eq!(endpoint.incoming_method(&Id::Number(3)), None);
    // A client whose maximum holds the hello result, and a request id so long that the server can send neither the
    // stats result nor its replacement, which both repeat the id.
    let (a, b) = MemoryTransport::pair();
    let (mut peer, server) = (a.into_parts(), b.into_parts());
    #[cfg(windows)]
    let run = RunId::generate().unwrap();
    #[cfg(not(windows))]
    let run = RunId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let mut server_hello = hello("guardian");
    server_hello.max_message_bytes = 10000;
    let server = Connection::server(
        server,
        server_hello,
        [],
        Some("test"),
        run,
        |_, _| Ok(()),
        Default::default(),
    )
    .unwrap();
    let mut raw = Endpoint::new(10000, 0, "test", Some("guardian"));
    let mut client_hello = hello("test");
    client_hello.max_message_bytes = 300;
    let id = Id::String("x".repeat(200));
    let deadline = || Some(Instant::now() + Duration::from_secs(10));
    let mut write = |bytes: &[u8]| peer.writer.write_all(bytes, deadline()).unwrap();
    write(
        &raw.send_request::<SessionHelloMethod>(Id::Number(0), &client_hello)
            .unwrap(),
    );
    server.wait_ready(deadline()).unwrap();
    write(
        &raw.send_request::<SessionStatsMethod>(id.clone(), &Empty {})
            .unwrap(),
    );
    loop {
        match server.next_event(deadline()) {
            Some(ConnectionEvent::Ready(_)) => {}
            Some(ConnectionEvent::Event(Event::ProtocolError(error))) => {
                assert_eq!(error.code, utai_protocol::constants::IPC_MESSAGE_TOO_LARGE);
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    // The host cannot answer a request that the connection gave up.
    let answer = server.sender().send_error(
        id,
        RpcError::application(peer_gone("test", "x")),
        SendWait::NoWait,
    );
    match answer {
        Err(SendError::Error(error)) => assert_eq!(error.english_detail, "unknown response id"),
        other => panic!("{other:?}"),
    }
    server.close(Duration::ZERO);
}

#[test]
fn a_standalone_reply_too_large_is_replaced_or_released() {
    let first_reply = |events: Vec<Event>| {
        events
            .into_iter()
            .find_map(|event| match event {
                Event::Reply(reply) => Some(reply),
                _ => None,
            })
            .expect("an automatic reply")
    };
    let too_large = utai_protocol::constants::IPC_MESSAGE_TOO_LARGE;
    // Replaced: the answer to an unknown method repeats its long name; the replacement does not.
    let mut endpoint = Endpoint::new(10000, 0, "shell", Some("ui"));
    let name = "x".repeat(2000);
    let body = format!(r#"{{"jsonrpc":"2.0","id":4,"method":"{name}","params":{{}}}}"#);
    let reply = first_reply(endpoint.feed(&frame(body.as_bytes())));
    endpoint.set_send_limit(1000);
    let (framed, error) = endpoint.send_reply_or_replace(&reply);
    assert_eq!(error.unwrap().code, too_large);
    let framed = framed.expect("a replacement");
    let start = framed.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let sent: Value = serde_json::from_slice(&framed[start..]).unwrap();
    assert_eq!(sent["id"], 4);
    assert_eq!(sent["error"]["code"], -32603);
    assert_eq!(sent["error"]["data"]["code"], too_large);
    assert_eq!(endpoint.incoming_method(&Id::Number(4)), None);
    // Released: with a long id the replacement does not fit either.
    let mut endpoint = Endpoint::new(10000, 0, "shell", Some("ui"));
    let id = Id::String("y".repeat(200));
    let request = envelope::request::<SessionStatsMethod>(id.clone(), &Empty {}, "ui").unwrap();
    let reply = first_reply(endpoint.feed(&frame(&envelope::encode(&request, "ui").unwrap())));
    endpoint.set_send_limit(200);
    let (framed, error) = endpoint.send_reply_or_replace(&reply);
    assert!(framed.is_none());
    assert_eq!(error.unwrap().code, too_large);
    assert_eq!(endpoint.incoming_method(&id), None);
}
