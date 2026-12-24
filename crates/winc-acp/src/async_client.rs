//! Background-thread ACP client with coalesced UI wakeups.

use std::{
    io::{self, BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use crate::{json, tree};

/// Events emitted by an [`AsyncClient`] for the UI thread to drain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Validated JSON-RPC request or non-text notification for this session.
    Incoming(String),
    /// Session metadata returned by new/load.
    Metadata(String),
    /// The provider accepts image blocks in prompts.
    ImageSupport,
    /// The adapter accepts the session steering extension.
    SteeringSupport,
    /// Response to a session setting change or steering request, keyed by request ID.
    Setting(u64, Result<String, String>),
    /// Handshake and `session/new` succeeded.
    Connected {
        /// Negotiated ACP session identifier.
        session_id: String,
    },
    /// Incremental assistant text chunk from `session/update`.
    TextDelta {
        /// Session identifier that produced this chunk.
        session_id: String,
        /// Text chunk to append.
        text: String,
    },
    /// Active `session/prompt` request completed.
    TurnFinished {
        /// Session identifier for the completed turn.
        session_id: String,
        /// Stop reason returned by the agent (e.g. `end_turn`, `cancelled`).
        stop_reason: String,
    },
    /// Launch, handshake, protocol, or prompt error.
    Error {
        /// Human-readable error summary.
        message: String,
        /// Captured agent stderr diagnostics.
        stderr: String,
    },
    /// Agent stdout closed unexpectedly.
    Disconnected {
        /// Captured agent stderr diagnostics.
        stderr: String,
    },
}

enum Outbound {
    Prompt {
        steer: bool,
        id: u64,
        blocks: Vec<String>,
        images: Vec<(String, Vec<u8>)>,
    },
    Cancel,
    Frame(String),
    Shutdown(mpsc::Sender<()>),
}

struct Inbox {
    events: Mutex<Vec<Event>>,
    waking: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Inbox {
    fn push(&self, event: Event) {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
        if !self.waking.swap(true, Ordering::Relaxed) {
            (self.wake)();
        }
    }

    fn drain(&self) -> Vec<Event> {
        self.waking.store(false, Ordering::Relaxed);
        let mut guard = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *guard)
    }
}

struct RunningProcess {
    tree: tree::Tree,
    child: Child,
}

impl RunningProcess {
    fn stop_and_wait(&mut self) {
        self.tree.stop(&self.child);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Asynchronous ACP client owning a background worker and agent process tree.
pub struct AsyncClient {
    inbox: Arc<Inbox>,
    stderr: Arc<Mutex<String>>,
    tx: mpsc::Sender<Outbound>,
    next_id: AtomicU64,
    shutdown: Arc<AtomicBool>,
    process: Arc<Mutex<Option<RunningProcess>>>,
}

impl AsyncClient {
    /// Start an ACP agent process on a background thread and run the handshake.
    ///
    /// `wake` is called at most once per unread batch of [`Event`]s.
    pub fn start(command: Command, cwd: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::connect(command, cwd, None, wake)
    }

    /// Attempt to load a previous session when the agent advertises support.
    pub fn connect(
        command: Command,
        cwd: PathBuf,
        resume: Option<String>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let inbox = Arc::new(Inbox {
            events: Mutex::new(Vec::new()),
            waking: AtomicBool::new(false),
            wake: Box::new(wake),
        });
        let stderr = Arc::new(Mutex::new(String::new()));
        let (tx, rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let process: Arc<Mutex<Option<RunningProcess>>> = Arc::new(Mutex::new(None));

        let inbox_w = inbox.clone();
        let stderr_w = stderr.clone();
        let shutdown_w = shutdown.clone();
        let process_w = process.clone();

        if let Err(err) = std::thread::Builder::new()
            .name("winc-acp-worker".into())
            .spawn(move || {
                run_worker(
                    command,
                    (cwd, resume),
                    rx,
                    inbox_w,
                    stderr_w,
                    shutdown_w,
                    process_w,
                );
            })
        {
            inbox.push(Event::Error {
                message: err.to_string(),
                stderr: String::new(),
            });
        }

        Self {
            inbox,
            stderr,
            tx,
            next_id: AtomicU64::new(3),
            shutdown,
            process,
        }
    }

    /// Send a `session/prompt` turn with plain text content.
    ///
    /// # Errors
    /// Returns an error if the worker thread has already exited.
    pub fn prompt(&self, text: &str) -> io::Result<u64> {
        self.prompt_blocks(vec![text.to_owned()])
    }
    /// Submit the user prompt and its explicit text context blocks together.
    /// # Errors
    /// Returns an error when the worker is closed.
    pub fn prompt_blocks(&self, blocks: Vec<String>) -> io::Result<u64> {
        self.prompt_with_images(blocks, Vec::new())
    }
    /// Submit text and (MIME type, image bytes) after capability negotiation.
    /// # Errors
    /// Returns an error if the worker has stopped.
    pub fn prompt_with_images(
        &self,
        blocks: Vec<String>,
        images: Vec<(String, Vec<u8>)>,
    ) -> io::Result<u64> {
        self.send_input(blocks, images, false)
    }

    /// Inject input without replacing the active prompt or starting an idle turn.
    /// # Errors
    /// Returns an error if the worker has stopped.
    pub fn steer(&self, blocks: Vec<String>, images: Vec<(String, Vec<u8>)>) -> io::Result<u64> {
        self.send_input(blocks, images, true)
    }
    fn send_input(
        &self,
        blocks: Vec<String>,
        images: Vec<(String, Vec<u8>)>,
        steer: bool,
    ) -> io::Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.tx
            .send(Outbound::Prompt {
                id,
                blocks,
                images,
                steer,
            })
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "ACP worker closed"))?;
        Ok(id)
    }

    /// Set an advertised ACP select option, retaining provider-defined ids.
    /// # Errors
    /// Returns an error when the connection has closed.
    pub fn set_config_option(&self, session: &str, config: &str, value: &str) -> io::Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let [sid, key, value] = [session, config, value].map(|s| {
            let mut out = String::new();
            json::string(&mut out, s);
            out
        });
        let frame = format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"session/set_config_option","params":{{"sessionId":{sid},"configId":{key},"value":{value}}}}}"#
        );
        self.tx
            .send(Outbound::Frame(frame))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(id)
    }

    /// Set a model or mode on an existing Session.
    /// # Errors
    /// Returns an error when the connection has closed.
    pub fn set_option(&self, session: &str, model: bool, value: &str) -> io::Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut sid = String::new();
        let mut option = String::new();
        json::string(&mut sid, session);
        json::string(&mut option, value);
        let key = if model { "model" } else { "mode" };
        let frame = format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"session/set_{key}","params":{{"sessionId":{sid},"{key}Id":{option}}}}}"#
        );
        self.tx
            .send(Outbound::Frame(frame))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(id)
    }

    /// Send a `session/cancel` notification for the active turn.
    ///
    /// # Errors
    /// Returns an error if the worker thread has already exited.
    pub fn cancel(&self) -> io::Result<()> {
        self.tx
            .send(Outbound::Cancel)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "ACP worker closed"))
    }

    /// Drain all queued events and re-arm the wake callback.
    pub fn drain(&self) -> Vec<Event> {
        self.inbox.drain()
    }

    /// Captured stderr output from the agent process.
    pub fn stderr(&self) -> String {
        read_stderr(&self.stderr)
    }
}

impl AsyncClient {
    /// Reply to an incoming request. ID and success result are JSON values.
    /// # Errors
    /// Returns an error for malformed values or a closed writer.
    pub fn reply(&self, id: &str, result: Result<&str, &str>) -> io::Result<()> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid ACP reply");
        let key = json::Value::parse_fields(id, |_, _| {}).ok_or_else(invalid)?;
        if key.string().is_none() && key.number::<i64>().is_none() {
            return Err(invalid());
        }
        let body = match result {
            Ok(value) => {
                json::Value::parse_fields(value, |_, _| {}).ok_or_else(invalid)?;
                format!(r#""result":{value}"#)
            }
            Err(message) => {
                let mut quoted = String::new();
                json::string(&mut quoted, message);
                format!(r#""error":{{"code":-32603,"message":{quoted}}}"#)
            }
        };
        let frame = format!(r#"{{"jsonrpc":"2.0","id":{id},{body}}}"#);
        if frame.contains(['\n', '\r']) {
            return Err(invalid());
        }
        self.tx
            .send(Outbound::Frame(frame))
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

impl Drop for AsyncClient {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let (ack, done) = mpsc::channel();
        if self.tx.send(Outbound::Shutdown(ack)).is_ok() {
            let _ = done.recv_timeout(Duration::from_millis(100));
        }
        if let Some(mut proc) = self
            .process
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            proc.stop_and_wait();
        }
    }
}

fn read_stderr(stderr: &Arc<Mutex<String>>) -> String {
    stderr
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn run_worker(
    mut command: Command,
    (cwd, resume): (PathBuf, Option<String>),
    rx: mpsc::Receiver<Outbound>,
    inbox: Arc<Inbox>,
    stderr: Arc<Mutex<String>>,
    shutdown: Arc<AtomicBool>,
    process: Arc<Mutex<Option<RunningProcess>>>,
) {
    let Some(cwd_str) = cwd.to_str().filter(|_| cwd.is_absolute()) else {
        inbox.push(Event::Error {
            message: "expected absolute UTF-8 cwd".into(),
            stderr: String::new(),
        });
        return;
    };

    command
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let (mut child, tree) = match tree::spawn(&mut command) {
        Ok(pair) => pair,
        Err(err) => {
            inbox.push(Event::Error {
                message: format!("failed to start ACP agent: {err}"),
                stderr: String::new(),
            });
            return;
        }
    };

    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let child_stderr = child.stderr.take().expect("piped stderr");

    {
        let mut slot = process
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut running = RunningProcess { tree, child };
        if shutdown.load(Ordering::Relaxed) {
            running.stop_and_wait();
            return;
        }
        *slot = Some(running);
    }

    let stderr_log = stderr.clone();
    let _ = std::thread::Builder::new()
        .name("winc-acp-stderr".into())
        .spawn(move || {
            use std::io::Read;
            let mut stream = child_stderr;
            let mut buffer = [0; 4096];
            while let Ok(n) = stream.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                let mut text = stderr_log
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                if text.len() > 65536 {
                    let mut start = text.len() - 65536;
                    while !text.is_char_boundary(start) {
                        start += 1;
                    }
                    text.drain(..start);
                }
            }
        });

    let (line_tx, line_rx) = mpsc::sync_channel::<io::Result<String>>(128);
    let _ = std::thread::Builder::new()
        .name("winc-acp-stdout".into())
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if line_tx.send(line).is_err() {
                    break;
                }
            }
        });

    let mut early_commands = None;
    let (session_id, metadata) = match perform_handshake(
        &mut stdin,
        &line_rx,
        cwd_str,
        &shutdown,
        resume.as_deref(),
        &inbox,
        &mut early_commands,
    ) {
        Ok(id) => id,
        Err(err) => {
            if !shutdown.load(Ordering::Relaxed) {
                inbox.push(Event::Error {
                    message: err.to_string(),
                    stderr: read_stderr(&stderr),
                });
            }
            return;
        }
    };

    inbox.push(Event::Metadata(metadata));
    inbox.push(Event::Connected {
        session_id: session_id.clone(),
    });
    if let Some((sid, line)) = early_commands && sid == session_id {
        inbox.push(Event::Incoming(line));
    }

    let active_prompt = Arc::new(AtomicU64::new(0));
    let active_prompt_w = active_prompt.clone();
    let session_for_writer = session_id.clone();
    let inbox_w = inbox.clone();
    let stderr_w = stderr.clone();
    let shutdown_w = shutdown.clone();

    let _ = std::thread::Builder::new()
        .name("winc-acp-writer".into())
        .spawn(move || {
            let mut quoted_session = String::new();
            json::string(&mut quoted_session, &session_for_writer);
            for msg in rx {
                match msg {
                    Outbound::Prompt { id, blocks,images,steer } => {
                        let (method,meta)=if steer {
                            ("_session/steering",r#","_meta":{"steering":{"idleBehavior":"promptRequired"}}"#)
                        }else{
                            active_prompt_w.store(id, Ordering::Relaxed);
                            ("session/prompt","")
                        };
                        let mut quoted_text = String::new();
                        for (i,text) in blocks.iter().enumerate(){
                            if i>0{quoted_text.push(',')}
                            quoted_text.push_str(r#"{"type":"text","text":"#);
                            json::string(&mut quoted_text,text);
                            quoted_text.push('}');
                        }
                        for (mime,bytes) in images{
                            if !quoted_text.is_empty(){quoted_text.push(',')}
                            quoted_text.push_str(r#"{"type":"image","mimeType":"#);
                            json::string(&mut quoted_text,&mime);
                            quoted_text.push_str(r#","data":"#);
                            json::string(&mut quoted_text,&base64(&bytes));
                            quoted_text.push('}');
                        }
                        let payload = format!(
                            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{{"sessionId":{quoted_session},"prompt":[{quoted_text}]{meta}}}}}"#
                        );
                        if let Err(err) = writeln!(stdin, "{payload}").and_then(|()| stdin.flush()) {
                            if !shutdown_w.load(Ordering::Relaxed) {
                                inbox_w.push(Event::Error {
                                    message: format!("failed to send prompt: {err}"),
                                    stderr: read_stderr(&stderr_w),
                                });
                            }
                            break;
                        }
                    }
                    Outbound::Cancel => {
                        let payload = format!(
                            r#"{{"jsonrpc":"2.0","method":"session/cancel","params":{{"sessionId":{quoted_session}}}}}"#
                        );
                        let _ = writeln!(stdin, "{payload}").and_then(|()| stdin.flush());
                    }
                    Outbound::Frame(frame)=>{
                        if writeln!(stdin,"{frame}").and_then(|()|stdin.flush()).is_err(){break}
                    }
                    Outbound::Shutdown(ack) => {let _=ack.send(());break},
                }
            }
        });

    for item in line_rx {
        if shutdown.load(Ordering::Relaxed) {
            break;
        }
        let line = match item {
            Ok(l) => l,
            Err(err) => {
                inbox.push(Event::Error {
                    message: format!("ACP stdout read error: {err}"),
                    stderr: read_stderr(&stderr),
                });
                return;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        handle_incoming_line(&line, &session_id, &active_prompt, &inbox, &stderr);
    }

    if !shutdown.load(Ordering::Relaxed) {
        inbox.push(Event::Disconnected {
            stderr: read_stderr(&stderr),
        });
    }
}

fn perform_handshake(
    stdin: &mut impl Write,
    lines: &mpsc::Receiver<io::Result<String>>,
    cwd: &str,
    shutdown: &AtomicBool,
    resume: Option<&str>,
    inbox: &Inbox,
    early_commands: &mut Option<(String, String)>,
) -> io::Result<(String, String)> {
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":1,"clientCapabilities":{{"_meta":{{"terminal_output":true}},"session":{{"compaction":{{}}}},"fs":{{"readTextFile":true,"writeTextFile":true}}}}}}}}"#
    )?;
    stdin.flush()?;
    let can_load = wait_response(lines, 1, shutdown, early_commands, |result| {
        result
            .field("protocolVersion")?
            .number::<u32>()
            .filter(|v| *v == 1)?;
        if result
            .field("_meta")
            .and_then(|v| v.field("steering"))
            .and_then(|v| v.field("supported"))
            .is_some_and(|v| v.is_true())
        {
            inbox.push(Event::SteeringSupport);
        }
        if result
            .field("agentCapabilities")
            .and_then(|v| v.field("promptCapabilities"))
            .and_then(|v| v.field("image"))
            .is_some_and(|v| v.is_true())
        {
            inbox.push(Event::ImageSupport)
        }
        Some(
            result
                .field("agentCapabilities")
                .and_then(|v| v.field("loadSession"))
                .is_some_and(|v| v.is_true()),
        )
    })?;

    let mut quoted = String::new();
    json::string(&mut quoted, cwd);
    if can_load && let Some(session) = resume {
        let mut sid = String::new();
        json::string(&mut sid, session);
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"session/load","params":{{"cwd":{quoted},"sessionId":{sid},"mcpServers":[]}}}}"#
        )?;
        stdin.flush()?;
        return wait_response(lines, 2, shutdown, early_commands, |r| {
            Some((session.to_owned(), r.0.to_owned()))
        });
    }
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":2,"method":"session/new","params":{{"cwd":{quoted},"mcpServers":[]}}}}"#
    )?;
    stdin.flush()?;
    wait_response(lines, 2, shutdown, early_commands, |result| {
        Some((
            result
                .field("sessionId")?
                .text()
                .filter(|s| !s.is_empty())?,
            result.0.to_owned(),
        ))
    })
}

#[test]
fn commands_can_arrive_before_session_ready() {
    let (tx, rx) = mpsc::channel();
    let line = r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"one","update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"$test"}]}}}"#;
    tx.send(Ok(line.to_owned())).unwrap();
    tx.send(Ok(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#.to_owned())).unwrap();
    let mut early = None;
    wait_response(&rx, 2, &AtomicBool::new(false), &mut early, |_| Some(())).unwrap();
    assert_eq!(early, Some(("one".to_owned(), line.to_owned())));
}

fn wait_response<T>(
    lines: &mpsc::Receiver<io::Result<String>>,
    id: u32,
    shutdown: &AtomicBool,
    early_commands: &mut Option<(String, String)>,
    decode: impl Fn(json::Value<'_>) -> Option<T>,
) -> io::Result<T> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if shutdown.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "shutting down"));
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)?;
        let step = remaining.min(Duration::from_millis(100));
        let line = match lines.recv_timeout(step) {
            Ok(res) => res?,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        };
        let invalid =
            || io::Error::new(io::ErrorKind::InvalidData, "invalid ACP handshake response");
        let msg = json::Value::parse_fields(&line, |_, _| {}).ok_or_else(invalid)?;
        if msg.field("jsonrpc").and_then(|v| v.string()).as_deref() != Some("2.0") {
            return Err(invalid());
        }
        // Some adapters announce commands before session/new or session/load returns.
        // Keep only the latest snapshot and defer delivery until the session is known.
        if id == 2 && msg.field("method").and_then(|v| v.string()).as_deref() == Some("session/update")
            && let Some(params) = msg.field("params")
            && let Some(sid) = params.field("sessionId").and_then(|v| v.text())
            && params.field("update").and_then(|u| u.field("sessionUpdate"))
                .and_then(|v| v.string()).as_deref() == Some("available_commands_update")
        {
            *early_commands = Some((sid, line));
            continue;
        }
        if msg.field("method").is_some() || msg.field("id").and_then(|v| v.number()) != Some(id) {
            continue;
        }
        if let Some(error) = msg.field("error") {
            return Err(io::Error::other(error.0.to_owned()));
        }
        return msg.field("result").and_then(decode).ok_or_else(invalid);
    }
}

fn handle_incoming_line(
    line: &str,
    default_session: &str,
    active_prompt: &AtomicU64,
    inbox: &Inbox,
    stderr: &Arc<Mutex<String>>,
) {
    let Some(msg) = json::Value::parse_fields(line, |_, _| {}) else {
        return;
    };
    if let Some(method) = msg.field("method").and_then(|v| v.string()) {
        if msg
            .field("params")
            .and_then(|p| p.field("sessionId"))
            .and_then(|s| s.text())
            .is_some_and(|id| id != default_session)
        {
            return;
        }
        if method == "session/update"
            && let Some(params) = msg.field("params")
        {
            let sid = params
                .field("sessionId")
                .and_then(|v| v.text())
                .unwrap_or_else(|| default_session.to_owned());
            if let Some(update) = params.field("update") {
                let kind = update.field("sessionUpdate").and_then(|v| v.string());
                if kind.as_deref() == Some("agent_message_chunk")
                    && let Some(text) = update
                        .field("content")
                        .and_then(|c| c.field("text"))
                        .and_then(|t| t.text())
                {
                    inbox.push(Event::TextDelta {
                        session_id: sid,
                        text,
                    });
                    return;
                }
            }
        }
        inbox.push(Event::Incoming(line.to_owned()));
        return;
    }

    if let Some(id) = msg.field("id").and_then(|v| v.number::<u64>()) {
        let active = active_prompt.load(Ordering::Relaxed);
        if id != active {
            inbox.push(Event::Setting(
                id,
                if let Some(error) = msg.field("error") {
                    Err(error
                        .field("message")
                        .and_then(|m| m.text())
                        .unwrap_or_else(|| error.0.to_owned()))
                } else {
                    msg.field("result")
                        .map(|r| r.0.to_owned())
                        .ok_or_else(|| "Missing ACP result".to_owned())
                },
            ));
            return;
        }
        if active != 0 && id == active {
            active_prompt.store(0, Ordering::Relaxed);
            if let Some(error) = msg.field("error") {
                inbox.push(Event::Error {
                    message: error.0.to_owned(),
                    stderr: read_stderr(stderr),
                });
            } else {
                let stop_reason = msg
                    .field("result")
                    .and_then(|r| r.field("stopReason"))
                    .and_then(|s| s.text())
                    .unwrap_or_else(|| "end_turn".into());
                inbox.push(Event::TurnFinished {
                    session_id: default_session.to_owned(),
                    stop_reason,
                });
            }
        }
    }
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(ALPHABET[(group >> (18 - 6 * i) & 0x3f) as usize])
            } else {
                '='
            });
        }
    }
    out
}
