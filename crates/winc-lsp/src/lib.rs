//! 按需启动的语言服务器客户端和调试器客户端（[`dap`]）。进程、消息编码与解码均在后台线程运行。

mod client;
pub mod dap;
mod json;
mod position;
mod protocol;
mod server;
mod transport;

pub use client::{
    Client, DocumentChanges, Event, Failure, Request, RequestError, RequestId, Response,
};
pub use position::{Change, Position, PositionEncoding, Range};
pub use protocol::*;
pub use server::{
    RootFs, SERVERS, Server, TYPESCRIPT_NATIVE, TYPESCRIPT_SERVER, auto_servers, file_path,
    file_uri, language_id, path_uri, root_for, root_markers, server_with_command, servers_for,
    settings_section, uri_path,
};
pub use transport::{Control, Exit, Launch, Setup, Spawned};

/// DAP 与 LSP 共用的消息帧、借用 JSON 值和进程控制。
#[doc(hidden)]
pub mod wire {
    pub use crate::json::Value;
    pub use crate::transport::{Frame, read, write};
    use crate::transport::{Process, Spawned};

    /// 启动独立进程组或作业对象，交出管道并保留进程生命周期控制。
    ///
    /// # Errors
    ///
    /// 无法启动子进程或取得管道。
    pub fn spawn(command: &mut std::process::Command) -> std::io::Result<Spawned> {
        let mut process = Process::spawn(command)?;
        let missing = || std::io::Error::other("Missing adapter pipe");
        Ok(Spawned {
            stdin: Box::new(process.0.stdin.take().ok_or_else(missing)?),
            stdout: Box::new(process.0.stdout.take().ok_or_else(missing)?),
            stderr: Box::new(process.0.stderr.take().ok_or_else(missing)?),
            control: Box::new(process),
        })
    }
}
