//! Window-owned ACP stdio connection. Run the blocking handshake on a worker.
use std::{
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

// Share the borrowed JSON codec without linking the LSP stack.
mod async_client;
#[path = "../../winc-lsp/src/json.rs"]
#[allow(dead_code)]
mod json;
mod tree;

pub use async_client::{AsyncClient, Event};

/// Select an absolute directory from the window context.
pub fn working_directory<'a>(
    root: Option<&'a Path>,
    active: Option<&'a Path>,
    home: &'a Path,
) -> &'a Path {
    root.or_else(|| active.and_then(Path::parent).filter(|p| p.is_absolute()))
        .unwrap_or(home)
}

/// One lazy Session per window. Dropping the client releases its agent.
#[derive(Default)]
pub struct Client {
    session: Option<Session>,
    stderr: Arc<Mutex<String>>,
}

struct Session {
    tree: tree::Tree,
    child: Child,
    lines: mpsc::Receiver<io::Result<String>>,
    id: String,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.tree.stop(&self.child);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Client {
    /// Start an approved command once and return the negotiated Session identifier.
    ///
    /// # Errors
    /// Returns launch, I/O, timeout and protocol errors during the handshake.
    ///
    /// # Panics
    /// Panics if the OS process wrapper fails to supply a requested pipe
    /// after reporting a successful spawn.
    pub fn open(&mut self, command: &mut Command, cwd: &Path) -> io::Result<&str> {
        if self.session.is_none() {
            let path = cwd.to_str().filter(|_| cwd.is_absolute()).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "expected absolute UTF-8 cwd")
            })?;
            command
                .current_dir(cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let (mut child, tree) = tree::spawn(command)?;
            let (tx, lines) = mpsc::sync_channel(128);
            let stdout = child.stdout.take().unwrap();
            let stderr = child.stderr.take().unwrap();
            let mut session = Session {
                tree,
                child,
                lines,
                id: String::new(),
            };
            self.stderr = Arc::default();
            let log = self.stderr.clone();
            std::thread::Builder::new().spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let mut text = log.lock().unwrap();
                    if text.len() + line.len() > 65536 {
                        text.clear();
                    }
                    text.push_str(&line);
                    text.push('\n');
                }
            })?;
            std::thread::Builder::new().spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            })?;
            let stdin = session.child.stdin.as_mut().unwrap();
            writeln!(
                stdin,
                r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":1,"clientCapabilities":{{}}}}}}"#
            )?;
            session.response(1, |result| {
                result
                    .field("protocolVersion")?
                    .number::<u32>()
                    .filter(|v| *v == 1)
            })?;
            let mut quoted = String::new();
            json::string(&mut quoted, path);
            writeln!(
                session.child.stdin.as_mut().unwrap(),
                r#"{{"jsonrpc":"2.0","id":2,"method":"session/new","params":{{"cwd":{quoted},"mcpServers":[]}}}}"#
            )?;
            session.id = session.response(2, |result| {
                result.field("sessionId")?.text().filter(|s| !s.is_empty())
            })?;
            self.session = Some(session);
        }
        Ok(&self.session.as_ref().unwrap().id)
    }

    /// Diagnostics from the latest attempt, separate from protocol output.
    pub fn stderr(&self) -> String {
        self.stderr
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Session {
    fn response<T>(&self, id: u32, decode: impl Fn(json::Value<'_>) -> Option<T>) -> io::Result<T> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let timeout = deadline
                .checked_duration_since(Instant::now())
                .ok_or(io::ErrorKind::TimedOut)?;
            let line = self.lines.recv_timeout(timeout).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => io::ErrorKind::TimedOut,
                mpsc::RecvTimeoutError::Disconnected => io::ErrorKind::UnexpectedEof,
            })??;
            let invalid =
                || io::Error::new(io::ErrorKind::InvalidData, "invalid ACP handshake response");
            let msg = json::Value::parse_fields(&line, |_, _| {}).ok_or_else(invalid)?;
            if msg.field("jsonrpc").and_then(|v| v.string()).as_deref() != Some("2.0") {
                return Err(invalid());
            }
            if msg.field("method").is_some() || msg.field("id").and_then(|v| v.number()) != Some(id)
            {
                continue;
            }
            if let Some(error) = msg.field("error") {
                return Err(io::Error::other(error.0.to_owned()));
            }
            return msg.field("result").and_then(decode).ok_or_else(invalid);
        }
    }
}
