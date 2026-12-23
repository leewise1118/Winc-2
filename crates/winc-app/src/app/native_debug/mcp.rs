//! Embedded loopback DebugMCP Streamable HTTP server (`http://127.0.0.1:<port>/mcp`).
//!
//! Exposes the active window's `winc-dap` debugging session to MCP clients
//! (Codex, Claude, Agy, VS Code DebugMCP-compatible tools) without blocking the UI thread.

use super::*;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread;
use std::time::{Duration, Instant};
use winc_config::Json;
use winc_editor::Breakpoint;

pub(crate) const DEFAULT_MCP_PORT: u16 = 3001;
const PROTOCOL_VERSION: &str = "2025-03-26";
const SESSION_ID: &str = "winc-debug-mcp";
const MAX_HTTP_BODY: usize = 2 * 1024 * 1024;

pub(super) struct McpRequest {
    name: String,
    args: Json,
    reply: Sender<Result<String, String>>,
}

#[derive(Clone, Copy)]
enum WaitKind {
    Start,
    Step(u64),
    Status,
}

pub(super) struct McpWaiter {
    kind: WaitKind,
    deadline: Instant,
    reply: Sender<Result<String, String>>,
}

pub(super) struct McpServer {
    port: u16,
    stop: Arc<AtomicBool>,
    rx: Receiver<McpRequest>,
    pub(super) waiters: Vec<McpWaiter>,
    pub(super) evals: HashMap<u64, Sender<Result<String, String>>>,
    next_eval: u64,
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

impl McpServer {
    pub(super) fn start(
        port: u16,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let actual_port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("winc-debug-mcp".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop_flag.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = incoming else { continue };
                    let tx = tx.clone();
                    let wake = Arc::clone(&wake);
                    let _ = thread::Builder::new()
                        .name("winc-debug-mcp-conn".into())
                        .spawn(move || handle_connection(stream, tx, wake));
                }
            })?;
        Ok(Self {
            port: actual_port,
            stop,
            rx,
            waiters: Vec::new(),
            evals: HashMap::new(),
            next_eval: 1,
        })
    }

    pub(super) fn port(&self) -> u16 {
        self.port
    }
}

fn read_http_request(stream: &TcpStream) -> io::Result<Option<(String, String, Vec<u8>)>> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(None);
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let mut content_length: usize = 0;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }
    let mut body = Vec::new();
    if chunked {
        loop {
            let mut size_line = String::new();
            if reader.read_line(&mut size_line)? == 0 {
                break;
            }
            let hex = size_line.split(';').next().unwrap_or_default().trim();
            let size = usize::from_str_radix(hex, 16).unwrap_or(0);
            if size == 0 {
                let mut trailer = String::new();
                let _ = reader.read_line(&mut trailer);
                break;
            }
            if body.len().saturating_add(size) > MAX_HTTP_BODY {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large"));
            }
            let start = body.len();
            body.resize(start + size, 0);
            reader.read_exact(&mut body[start..])?;
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
        }
    } else if content_length > 0 {
        if content_length > MAX_HTTP_BODY {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large"));
        }
        body.resize(content_length, 0);
        reader.read_exact(&mut body)?;
    }
    Ok(Some((method, path, body)))
}

fn write_http(mut stream: &TcpStream, status: &str, extra_headers: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nMcp-Session-Id: {SESSION_ID}\r\n{extra_headers}Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    if !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn jsonrpc_ok(id: Json, result: Json) -> Vec<u8> {
    Json::object([
        ("jsonrpc", text("2.0")),
        ("id", id),
        ("result", result),
    ])
    .compact()
    .into_bytes()
}

fn jsonrpc_err(id: Json, code: i64, message: &str) -> Vec<u8> {
    Json::object([
        ("jsonrpc", text("2.0")),
        ("id", id),
        (
            "error",
            Json::object([("code", number(code)), ("message", text(message))]),
        ),
    ])
    .compact()
    .into_bytes()
}

fn tool_result(text_body: String, is_error: bool) -> Json {
    Json::object([
        (
            "content",
            Json::Array(vec![Json::object([
                ("type", text("text")),
                ("text", text(&text_body)),
            ])]),
        ),
        ("isError", Json::Bool(is_error)),
    ])
}

fn handle_connection(
    stream: TcpStream,
    tx: Sender<McpRequest>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(Some((method, path, body))) = read_http_request(&stream) else {
        return;
    };
    let route = path.split('?').next().unwrap_or_default();
    if route != "/mcp" && route != "/" {
        write_http(&stream, "404 Not Found", "", b"{\"error\":\"not found\"}");
        return;
    }
    match method.as_str() {
        "OPTIONS" => {
            write_http(
                &stream,
                "204 No Content",
                "Allow: POST, DELETE, OPTIONS\r\n",
                b"",
            );
            return;
        }
        "DELETE" => {
            write_http(&stream, "200 OK", "", b"{}");
            return;
        }
        "GET" => {
            write_http(
                &stream,
                "405 Method Not Allowed",
                "Allow: POST, DELETE, OPTIONS\r\n",
                b"{\"error\":\"SSE stream not offered; use POST\"}",
            );
            return;
        }
        "POST" => {}
        _ => {
            write_http(&stream, "405 Method Not Allowed", "", b"{}");
            return;
        }
    }
    let Ok(text_body) = std::str::from_utf8(&body) else {
        write_http(
            &stream,
            "400 Bad Request",
            "",
            &jsonrpc_err(Json::Null, -32700, "Invalid UTF-8"),
        );
        return;
    };
    let Some(req) = Json::parse(text_body) else {
        write_http(
            &stream,
            "400 Bad Request",
            "",
            &jsonrpc_err(Json::Null, -32700, "Parse error"),
        );
        return;
    };
    let id = req.get("id").cloned();
    let rpc_method = string(&req, "method");
    let Some(id) = id else {
        write_http(&stream, "202 Accepted", "", b"");
        return;
    };
    let response = match rpc_method {
        "initialize" => jsonrpc_ok(
            id,
            Json::object([
                ("protocolVersion", text(PROTOCOL_VERSION)),
                (
                    "capabilities",
                    Json::object([("tools", Json::object([] as [(&str, Json); 0]))]),
                ),
                (
                    "serverInfo",
                    Json::object([("name", text("winc-debug-mcp")), ("version", text("0.1.0"))]),
                ),
            ]),
        ),
        "ping" => jsonrpc_ok(id, Json::object([] as [(&str, Json); 0])),
        "tools/list" => jsonrpc_ok(id, Json::object([("tools", tool_catalog())])),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(Json::Null);
            let name = string(&params, "name").to_owned();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| Json::object([] as [(&str, Json); 0]));
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx
                .send(McpRequest {
                    name,
                    args,
                    reply: reply_tx,
                })
                .is_err()
            {
                jsonrpc_ok(id, tool_result("Winc window closed".into(), true))
            } else {
                wake();
                let deadline = Instant::now() + Duration::from_secs(60);
                let res = loop {
                    match reply_rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(r) => break r,
                        Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {
                            wake();
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            break Err("Timed out waiting for Winc debugger".into());
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            break Err("Winc debugger disconnected".into());
                        }
                    }
                };
                match res {
                    Ok(out) => jsonrpc_ok(id, tool_result(out, false)),
                    Err(err) => jsonrpc_ok(id, tool_result(err, true)),
                }
            }
        }
        _ => jsonrpc_err(id, -32601, &format!("Method not found: {rpc_method}")),
    };
    write_http(&stream, "200 OK", "", &response);
}

fn schema_prop(kind: &str, desc: &str) -> Json {
    Json::object([("type", text(kind)), ("description", text(desc))])
}

fn tool_def(name: &str, desc: &str, props: Vec<(&str, Json)>, required: &[&str]) -> Json {
    let mut schema = vec![
        ("type", text("object")),
        ("properties", Json::object(props)),
    ];
    if !required.is_empty() {
        schema.push((
            "required",
            Json::Array(required.iter().map(|s| text(s)).collect()),
        ));
    }
    Json::object([
        ("name", text(name)),
        ("description", text(desc)),
        ("inputSchema", Json::object(schema)),
    ])
}

fn tool_catalog() -> Json {
    Json::Array(vec![
        tool_def(
            "add_breakpoint",
            "Add a breakpoint at a file and 1-based line number in Winc.",
            vec![
                ("fileFullPath", schema_prop("string", "Absolute path to the source file.")),
                ("line", schema_prop("integer", "1-based line number.")),
                ("condition", schema_prop("string", "Optional conditional expression.")),
                ("hitCondition", schema_prop("string", "Optional hit count condition.")),
                ("logMessage", schema_prop("string", "Optional logpoint message.")),
            ],
            &["fileFullPath", "line"],
        ),
        tool_def(
            "remove_breakpoint",
            "Remove a breakpoint at a file and 1-based line number.",
            vec![
                ("fileFullPath", schema_prop("string", "Absolute path to the source file.")),
                ("line", schema_prop("integer", "1-based line number.")),
            ],
            &["fileFullPath", "line"],
        ),
        tool_def(
            "list_breakpoints",
            "List all source breakpoints currently set in Winc.",
            vec![],
            &[],
        ),
        tool_def(
            "clear_all_breakpoints",
            "Remove all source breakpoints in the workspace.",
            vec![],
            &[],
        ),
        tool_def(
            "start_debugging",
            "Start a debugging session in Winc using .winc/debug.json.",
            vec![
                ("configurationName", schema_prop("string", "Optional debug configuration name.")),
                ("fileFullPath", schema_prop("string", "Optional file context for ${file}.")),
                ("workingDirectory", schema_prop("string", "Optional workspace directory hint.")),
                ("waitForPauseSeconds", schema_prop("number", "Seconds to wait for initial pause (default 15).")),
            ],
            &[],
        ),
        tool_def(
            "stop_debugging",
            "Stop the active debugging session.",
            vec![],
            &[],
        ),
        tool_def(
            "restart_debugging",
            "Restart the active debugging session.",
            vec![],
            &[],
        ),
        tool_def(
            "get_debug_status",
            "Get current debug session phase, active file, line, thread, and call stack.",
            vec![(
                "waitForPauseSeconds",
                schema_prop("number", "Optional seconds to wait until paused."),
            )],
            &[],
        ),
        tool_def(
            "continue_execution",
            "Continue execution until the next breakpoint or exit.",
            vec![(
                "waitForPauseSeconds",
                schema_prop("number", "Seconds to wait for next pause (default 10)."),
            )],
            &[],
        ),
        tool_def(
            "pause_execution",
            "Pause the running debuggee.",
            vec![],
            &[],
        ),
        tool_def(
            "step_over",
            "Step over the current line and return the updated execution location.",
            vec![(
                "waitForPauseSeconds",
                schema_prop("number", "Seconds to wait for step completion (default 10)."),
            )],
            &[],
        ),
        tool_def(
            "step_into",
            "Step into the function call on the current line.",
            vec![(
                "waitForPauseSeconds",
                schema_prop("number", "Seconds to wait for step completion (default 10)."),
            )],
            &[],
        ),
        tool_def(
            "step_out",
            "Step out of the current function.",
            vec![(
                "waitForPauseSeconds",
                schema_prop("number", "Seconds to wait for step completion (default 10)."),
            )],
            &[],
        ),
        tool_def(
            "get_call_stack",
            "Get the call stack frames for the paused thread.",
            vec![("threadId", schema_prop("integer", "Optional thread ID."))],
            &[],
        ),
        tool_def(
            "get_variables_values",
            "Inspect variables in the current paused stack frame.",
            vec![
                (
                    "variableNames",
                    Json::object([
                        ("type", text("array")),
                        ("items", Json::object([("type", text("string"))])),
                        ("description", text("Optional list of variable names to filter.")),
                    ]),
                ),
                ("scope", schema_prop("string", "Optional scope filter such as local.")),
            ],
            &[],
        ),
        tool_def(
            "evaluate_expression",
            "Evaluate an expression or debugger command in the current frame.",
            vec![
                ("expression", schema_prop("string", "Expression to evaluate.")),
                ("frameId", schema_prop("integer", "Optional stack frame ID.")),
            ],
            &["expression"],
        ),
    ])
}

fn phase_str(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle => "idle",
        Phase::Launching => "launching",
        Phase::Running => "running",
        Phase::Paused => "paused",
        Phase::Stopping => "stopping",
    }
}

fn normalize_path(raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    winc_config::files::canonicalize(&p).unwrap_or(p)
}

fn wait_secs(args: &Json, default_secs: f64) -> Duration {
    let secs = args
        .get("waitForPauseSeconds")
        .and_then(Json::as_number)
        .unwrap_or(default_secs)
        .clamp(0.0, 55.0);
    Duration::from_secs_f64(secs)
}

impl App {
    /// Start or restart the embedded DebugMCP server based on user configuration.
    pub(crate) fn sync_debug_mcp(&mut self) {
        let want = self.config.debug_mcp_enabled == Some(true)
            || (self.config.debug_mcp_enabled != Some(false)
                && self.config.debug_mcp_port.is_some());
        if !want {
            self.native_debug.mcp = None;
            return;
        }
        let port = self.config.debug_mcp_port.unwrap_or(DEFAULT_MCP_PORT);
        if self.native_debug.mcp.as_ref().is_some_and(|m| m.port() == port) {
            return;
        }
        if let Err(err) = self.start_debug_mcp_on(port) {
            self.native_debug
                .log(format!("DebugMCP (127.0.0.1:{port}): {err}"));
        }
    }

    /// Bind the embedded DebugMCP HTTP server on `127.0.0.1:<port>` (0 = ephemeral).
    pub(crate) fn start_debug_mcp_on(&mut self, port: u16) -> io::Result<u16> {
        let proxy = self.link.proxy.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if let Some(p) = &proxy {
                let _ = p.send_event(UserEvent::Dap);
            }
        });
        let server = McpServer::start(port, wake)?;
        let bound = server.port();
        self.native_debug.mcp = Some(server);
        Ok(bound)
    }

    pub(super) fn poll_debug_mcp(&mut self) {
        let pending: Vec<McpRequest> = match &self.native_debug.mcp {
            Some(mcp) => mcp.rx.try_iter().collect(),
            None => return,
        };
        for req in pending {
            self.handle_mcp_tool(req);
        }
        self.check_mcp_waiters();
    }

    pub(super) fn finish_mcp_eval(&mut self, eval_id: u64, result: Result<String, String>) {
        if let Some(mcp) = &mut self.native_debug.mcp
            && let Some(reply) = mcp.evals.remove(&eval_id)
        {
            let _ = reply.send(result);
        }
    }

    fn debug_state_json(&self) -> Json {
        let mut fields = Vec::new();
        if let Some((path, line, _)) = &self.native_debug.execution {
            fields.push(("fileFullPath", text(&path.to_string_lossy())));
            fields.push(("currentLine", number(*line as i64 + 1)));
        }
        if let Some(tid) = self.native_debug.thread {
            fields.push(("threadId", number(tid)));
        }
        if let Some(fid) = self.native_debug.frame {
            fields.push(("frameId", number(fid)));
        }
        let frames: Vec<Json> = self
            .native_debug
            .frames
            .iter()
            .take(32)
            .map(|f| {
                let mut obj = vec![("name", text(string(f, "name")))];
                if let Some(fid) = id(f, "id") {
                    obj.push(("id", number(fid)));
                }
                if let Some(line) = id(f, "line") {
                    obj.push(("line", number(line)));
                }
                if let Some(src) = f.get("source") {
                    let p = string(src, "path");
                    if !p.is_empty() {
                        obj.push(("fileFullPath", text(p)));
                    }
                }
                Json::object(obj)
            })
            .collect();
        fields.push(("frames", Json::Array(frames)));
        Json::object(fields)
    }

    fn debug_status_string(&self) -> String {
        Json::object([
            ("status", text(phase_str(self.native_debug.phase))),
            ("state", self.debug_state_json()),
        ])
        .compact()
    }

    pub(super) fn check_mcp_waiters(&mut self) {
        let Some(mcp) = &mut self.native_debug.mcp else {
            return;
        };
        if mcp.waiters.is_empty() {
            return;
        }
        let waiters = std::mem::take(&mut mcp.waiters);
        let now = Instant::now();
        let mut keep = Vec::new();
        for w in waiters {
            let ready = match w.kind {
                WaitKind::Start => {
                    (self.native_debug.phase == Phase::Paused && !self.native_debug.frames.is_empty())
                        || (self.native_debug.phase == Phase::Idle && self.native_debug.worker.is_none())
                }
                WaitKind::Step(prev_gen) => {
                    (self.native_debug.phase == Phase::Paused
                        && self.native_debug.generation > prev_gen
                        && !self.native_debug.frames.is_empty())
                        || self.native_debug.phase == Phase::Idle
                }
                WaitKind::Status => self.native_debug.phase == Phase::Paused,
            };
            if ready || now >= w.deadline {
                let payload = match w.kind {
                    WaitKind::Start => {
                        if self.native_debug.phase == Phase::Paused {
                            format!("stopped at breakpoint\n{}", self.debug_status_string())
                        } else {
                            self.debug_status_string()
                        }
                    }
                    WaitKind::Step(_) => self.debug_state_json().compact(),
                    WaitKind::Status => self.debug_status_string(),
                };
                let _ = w.reply.send(Ok(payload));
            } else {
                keep.push(w);
            }
        }
        if let Some(mcp) = &mut self.native_debug.mcp {
            mcp.waiters = keep;
        }
    }

    fn push_mcp_waiter(&mut self, kind: WaitKind, wait: Duration, reply: Sender<Result<String, String>>) {
        if let Some(mcp) = &mut self.native_debug.mcp {
            mcp.waiters.push(McpWaiter {
                kind,
                deadline: Instant::now() + wait,
                reply,
            });
        }
    }

    fn handle_mcp_tool(&mut self, req: McpRequest) {
        let McpRequest { name, args, reply } = req;
        match name.as_str() {
            "add_breakpoint" => {
                let raw_path = string(&args, "fileFullPath");
                let Some(line_1) = id(&args, "line").filter(|l| *l > 0) else {
                    let _ = reply.send(Err("Expected positive integer 'line'".into()));
                    return;
                };
                if raw_path.is_empty() {
                    let _ = reply.send(Err("Expected non-empty 'fileFullPath'".into()));
                    return;
                }
                let path = normalize_path(raw_path);
                let line = (line_1 - 1) as usize;
                let mut bp = Breakpoint::new(line);
                if let Some(c) = args.get("condition").and_then(Json::as_str).filter(|s| !s.is_empty()) {
                    bp.condition = Some(c.to_owned());
                }
                if let Some(h) = args.get("hitCondition").and_then(Json::as_str).filter(|s| !s.is_empty()) {
                    bp.hit_condition = Some(h.to_owned());
                }
                if let Some(l) = args.get("logMessage").and_then(Json::as_str).filter(|s| !s.is_empty()) {
                    bp.log_message = Some(l.to_owned());
                }
                let mut set = self
                    .editor
                    .breakpoints_for(&path)
                    .cloned()
                    .unwrap_or_default();
                set.insert(bp);
                self.editor.set_breakpoints(path.clone(), set);
                self.native_sync_debug_breakpoints(&path);
                self.request_redraw();
                let _ = reply.send(Ok(format!(
                    "Breakpoint added at {}:{}",
                    path.display(),
                    line_1
                )));
            }
            "remove_breakpoint" => {
                let raw_path = string(&args, "fileFullPath");
                let Some(line_1) = id(&args, "line").filter(|l| *l > 0) else {
                    let _ = reply.send(Err("Expected positive integer 'line'".into()));
                    return;
                };
                let path = normalize_path(raw_path);
                let line = (line_1 - 1) as usize;
                if let Some(mut set) = self.editor.breakpoints_for(&path).cloned() {
                    set.remove(line);
                    self.editor.set_breakpoints(path.clone(), set);
                    self.native_sync_debug_breakpoints(&path);
                    self.request_redraw();
                }
                let _ = reply.send(Ok(format!(
                    "Breakpoint removed at {}:{}",
                    path.display(),
                    line_1
                )));
            }
            "list_breakpoints" => {
                let mut items = Vec::new();
                for (path, set) in self.editor.all_breakpoints() {
                    for bp in set.iter() {
                        items.push(Json::object([
                            ("fileFullPath", text(&path.to_string_lossy())),
                            ("line", number(bp.line as i64 + 1)),
                            ("enabled", Json::Bool(bp.enabled)),
                            ("verified", Json::Bool(bp.verified)),
                        ]));
                    }
                }
                let _ = reply.send(Ok(Json::Array(items).compact()));
            }
            "clear_all_breakpoints" => {
                let paths: Vec<PathBuf> = self.editor.all_breakpoints().into_keys().collect();
                for path in paths {
                    self.editor.set_breakpoints(path.clone(), Default::default());
                    self.native_sync_debug_breakpoints(&path);
                }
                self.request_redraw();
                let _ = reply.send(Ok("All breakpoints cleared".into()));
            }
            "start_debugging" => {
                let wanted = string(&args, "configurationName");
                if !wanted.is_empty()
                    && let Some(idx) = self.native_debug.configs.iter().position(|c| c.name == wanted)
                {
                    self.native_debug.selected = idx;
                }
                if self.native_debug.phase == Phase::Idle {
                    self.start_debug();
                }
                let wait = wait_secs(&args, 15.0);
                if wait.is_zero() {
                    let _ = reply.send(Ok(self.debug_status_string()));
                } else {
                    self.push_mcp_waiter(WaitKind::Start, wait, reply);
                }
            }
            "stop_debugging" => {
                self.debug_command("stop");
                let _ = reply.send(Ok("Debugging stopped".into()));
            }
            "restart_debugging" => {
                self.debug_command("restart");
                let _ = reply.send(Ok("Debugging restarted".into()));
            }
            "get_debug_status" => {
                let wait = wait_secs(&args, 0.0);
                if !wait.is_zero() && self.native_debug.phase != Phase::Paused {
                    self.push_mcp_waiter(WaitKind::Status, wait, reply);
                } else {
                    let _ = reply.send(Ok(self.debug_status_string()));
                }
            }
            "continue_execution" => {
                if self.native_debug.phase != Phase::Paused {
                    let _ = reply.send(Err("Debugger is not paused".into()));
                    return;
                }
                let prev = self.native_debug.generation;
                self.native_debug.control("continue");
                let wait = wait_secs(&args, 10.0);
                if wait.is_zero() {
                    let _ = reply.send(Ok(self.debug_status_string()));
                } else {
                    self.push_mcp_waiter(WaitKind::Step(prev), wait, reply);
                }
            }
            "pause_execution" => {
                self.native_debug.control("pause");
                let _ = reply.send(Ok(self.debug_status_string()));
            }
            "step_over" | "step_into" | "step_out" => {
                if self.native_debug.phase != Phase::Paused {
                    let _ = reply.send(Err("Debugger is not paused".into()));
                    return;
                }
                let cmd = match name.as_str() {
                    "step_over" => "next",
                    "step_into" => "stepIn",
                    _ => "stepOut",
                };
                let prev = self.native_debug.generation;
                self.native_debug.control(cmd);
                let wait = wait_secs(&args, 10.0);
                if wait.is_zero() {
                    let _ = reply.send(Ok(self.debug_state_json().compact()));
                } else {
                    self.push_mcp_waiter(WaitKind::Step(prev), wait, reply);
                }
            }
            "get_call_stack" => {
                let _ = reply.send(Ok(self.debug_state_json().compact()));
            }
            "get_variables_values" => {
                if self.native_debug.phase != Phase::Paused {
                    let _ = reply.send(Err("Debugger is not paused".into()));
                    return;
                }
                let wanted: Vec<String> = array(&args, "variableNames")
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                let scope_filter = string(&args, "scope").to_ascii_lowercase();
                let mut lines = Vec::new();
                for scope in &self.native_debug.scopes {
                    let sname = string(scope, "name");
                    if !scope_filter.is_empty()
                        && !sname.to_ascii_lowercase().contains(&scope_filter)
                    {
                        continue;
                    }
                    let Some(vref) = id(scope, "variablesReference") else {
                        continue;
                    };
                    if let Some(vars) = self.native_debug.variables.get(&vref) {
                        for var in vars {
                            let vname = string(var, "name");
                            if !wanted.is_empty() && !wanted.iter().any(|w| w == vname) {
                                continue;
                            }
                            let val = string(var, "value");
                            let ty = string(var, "type");
                            if ty.is_empty() {
                                lines.push(format!("{vname} = {val}"));
                            } else {
                                lines.push(format!("{vname} ({ty}) = {val}"));
                            }
                        }
                    }
                }
                let _ = reply.send(Ok(if lines.is_empty() {
                    "(no variables available)".into()
                } else {
                    lines.join("\n")
                }));
            }
            "evaluate_expression" => {
                let expr = string(&args, "expression").trim();
                if expr.is_empty() {
                    let _ = reply.send(Err("Expected non-empty 'expression'".into()));
                    return;
                }
                if self.native_debug.client.is_none() {
                    let _ = reply.send(Err("No active debug session".into()));
                    return;
                }
                let frame = id(&args, "frameId").or(self.native_debug.frame);
                let Some(mcp) = &mut self.native_debug.mcp else {
                    return;
                };
                let eval_id = mcp.next_eval;
                mcp.next_eval += 1;
                mcp.evals.insert(eval_id, reply);
                let mut dap_args = vec![("expression", text(expr)), ("context", text("watch"))];
                if let Some(fid) = frame {
                    dap_args.push(("frameId", number(fid)));
                }
                self.native_debug
                    .request("evaluate", Json::object(dap_args), Query::McpEval(eval_id));
            }
            _ => {
                let _ = reply.send(Err(format!("Unknown tool: {name}")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use winc_config::Config;
    use winc_editor::Editor;

    fn post_mcp(port: u16, body: &str) -> (String, Json) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let (head, payload) = raw.split_once("\r\n\r\n").unwrap();
        let status = head.lines().next().unwrap().to_owned();
        let json = if payload.trim().is_empty() {
            Json::Null
        } else {
            Json::parse(payload).expect("valid JSON-RPC response")
        };
        (status, json)
    }

    #[test]
    fn debug_mcp_protocol_and_breakpoint_roundtrip() {
        let mut app = App::for_test(Editor::default(), Config::default());
        let port = app.start_debug_mcp_on(0).unwrap();

        let (status, init) = post_mcp(
            port,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        );
        assert!(status.contains("200"), "{status}");
        assert_eq!(
            init.get("result")
                .and_then(|r| r.get("serverInfo"))
                .and_then(|s| s.get("name"))
                .and_then(Json::as_str),
            Some("winc-debug-mcp")
        );

        let (status, tools) = post_mcp(
            port,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
        );
        assert!(status.contains("200"), "{status}");
        let names: Vec<&str> = tools
            .get("result")
            .and_then(|r| r.get("tools"))
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .filter_map(|t| t.get("name").and_then(Json::as_str))
            .collect();
        for required in [
            "add_breakpoint",
            "start_debugging",
            "get_debug_status",
            "get_variables_values",
            "step_over",
            "evaluate_expression",
            "stop_debugging",
            "clear_all_breakpoints",
        ] {
            assert!(names.contains(&required), "missing tool {required}");
        }

        // Dispatch add_breakpoint through real HTTP + UI poll_dap loop.
        let handle = thread::spawn(move || {
            post_mcp(
                port,
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"add_breakpoint","arguments":{"fileFullPath":"C:/tmp/demo.rs","line":12}}}"#,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !handle.is_finished() && Instant::now() < deadline {
            app.poll_dap();
            thread::sleep(Duration::from_millis(10));
        }
        let (status, added) = handle.join().unwrap();
        assert!(status.contains("200"), "{status}");
        assert_eq!(
            added
                .get("result")
                .and_then(|r| r.get("isError"))
                .and_then(Json::as_bool),
            Some(false)
        );
        assert_eq!(app.editor.all_breakpoints().len(), 1);

        let handle = thread::spawn(move || {
            post_mcp(
                port,
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"clear_all_breakpoints","arguments":{}}}"#,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !handle.is_finished() && Instant::now() < deadline {
            app.poll_dap();
            thread::sleep(Duration::from_millis(10));
        }
        let _ = handle.join().unwrap();
        assert!(app.editor.all_breakpoints().is_empty());
    }
}
