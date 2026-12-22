//! 异步 DAP 客户端。应用层只在收到唤醒后取走消息，所有管道操作都在后台完成。
//!
//! `initialize` 成功后发送 `launch` 或 `attach`。收到 `initialized` 事件就应发送
//! 断点和 `configurationDone`，不能等待启动响应，部分适配器会在配置结束后才回复。

mod protocol;
mod worker;

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

pub use protocol::Message;
pub use winc_config::Json;
pub use winc_lsp::{Control, Exit, Launch, Spawned};
use worker::Signal;

/// 一个适配器进程及其会话。释放时异步断开，默认保留附加的进程。
pub struct Client {
    seq: AtomicU32,
    input: mpsc::Sender<Signal>,
    output: mpsc::Receiver<Message>,
    awake: Arc<AtomicBool>,
    closing: AtomicBool,
    launched: AtomicBool,
}

impl Client {
    /// 异步启动本地适配器或接管远端进程。启动失败通过 [`Message::Closed`] 返回。
    ///
    /// # Errors
    ///
    /// 无法创建监控线程时返回系统错误。
    pub fn start(launch: Launch, wake: impl Fn() + Send + Sync + 'static) -> io::Result<Self> {
        let (input, commands) = mpsc::channel();
        let (messages, output) = mpsc::channel();
        let awake = Arc::new(AtomicBool::new(false));
        let notify = awake.clone();
        let sender = input.clone();
        thread::Builder::new()
            .name("dap-watch".into())
            .spawn(move || {
                let emit = |message| {
                    if messages.send(message).is_ok() && !notify.swap(true, Ordering::AcqRel) {
                        wake();
                    }
                };
                let end = worker::run(launch, sender, commands, &emit);
                emit(Message::Closed(
                    end.unwrap_or_else(|error| error.to_string()),
                ));
            })?;
        Ok(Self {
            seq: AtomicU32::new(1),
            input,
            output,
            awake,
            closing: AtomicBool::new(false),
            launched: AtomicBool::new(false),
        })
    }

    /// 发送初始化请求。源码行列号以 1 开始，路径为适配器所在系统的本地路径。
    pub fn initialize(&self, run_in_terminal: bool) -> u32 {
        self.initialize_for("lldb-dap", run_in_terminal)
    }

    /// 按指定的 `adapter_id` 发送初始化请求（例如 `lldb-dap` 或 CodeLLDB 的 `lldb`）。
    pub fn initialize_for(&self, adapter_id: &str, run_in_terminal: bool) -> u32 {
        self.request(
            "initialize",
            Json::object([
                ("clientID", Json::String("winc".into())),
                ("clientName", Json::String("Winc".into())),
                ("adapterID", Json::String(adapter_id.into())),
                ("pathFormat", Json::String("path".into())),
                ("linesStartAt1", Json::Bool(true)),
                ("columnsStartAt1", Json::Bool(true)),
                ("supportsVariableType", Json::Bool(true)),
                ("supportsVariablePaging", Json::Bool(false)),
                ("supportsMemoryReferences", Json::Bool(true)),
                ("supportsMemoryEvent", Json::Bool(true)),
                ("supportsRunInTerminalRequest", Json::Bool(run_in_terminal)),
            ]),
        )
    }

    /// 发送请求，返回供响应关联的序号。超时同样返回失败响应。关闭后返回 0。
    pub fn request(&self, command: &str, arguments: Json) -> u32 {
        if self.closing.load(Ordering::Acquire) {
            return 0;
        }
        if command == "launch" {
            self.launched.store(true, Ordering::Release);
        }
        self.send(command, arguments)
    }

    fn send(&self, command: &str, arguments: Json) -> u32 {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        if self
            .input
            .send(Signal::Request(seq, command.into(), arguments))
            .is_ok()
        {
            seq
        } else {
            0
        }
    }

    /// 回复适配器的反向请求，例如 `runInTerminal`。
    pub fn respond(&self, seq: u32, command: &str, result: Result<Json, String>) {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let _ = self
            .input
            .send(Signal::Reply(id, seq, command.into(), result));
    }

    /// 断开会话。附加模式通常传入 false，以保留原进程。
    pub fn disconnect(&self, terminate: bool) {
        if !self.closing.swap(true, Ordering::AcqRel) {
            self.send(
                "disconnect",
                Json::object([("terminateDebuggee", Json::Bool(terminate))]),
            );
        }
    }

    /// 取走所有已到达的消息并重新允许唤醒。先复位，避免与后台发送竞争时丢失唤醒。
    pub fn drain(&self) -> Vec<Message> {
        self.awake.store(false, Ordering::Release);
        self.output.try_iter().collect()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.disconnect(self.launched.load(Ordering::Acquire));
    }
}
