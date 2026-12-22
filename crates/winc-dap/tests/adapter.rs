//! 通过双向内存管道测试反向请求、远端启动及等待配置的适配器。
use std::io::{self, BufReader, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use winc_dap::{Client, Control, Exit, Json, Launch, Message, Spawned};
use winc_lsp::wire::{self, Frame};

struct Output(Sender<Vec<u8>>);
impl Write for Output {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .send(buf.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Input(Receiver<Vec<u8>>, io::Cursor<Vec<u8>>);
impl Read for Input {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.1.read(buf)?;
            if n != 0 || buf.is_empty() {
                return Ok(n);
            }
            match self.0.recv_timeout(Duration::from_secs(5)) {
                Ok(chunk) => self.1 = io::Cursor::new(chunk),
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(io::ErrorKind::TimedOut.into()),
                Err(_) => return Ok(0),
            }
        }
    }
}
fn pipe() -> (Output, Input) {
    let (tx, rx) = mpsc::channel();
    (Output(tx), Input(rx, io::Cursor::new(Vec::new())))
}

struct Remote;
impl Control for Remote {
    fn id(&self) -> Option<u32> {
        None
    }
    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        Ok(None)
    }
    fn wait(&mut self) -> io::Result<Exit> {
        Ok(Exit {
            success: true,
            code: Some(0),
            text: "ok".into(),
        })
    }
    fn kill(&mut self) {}
}

#[test]
fn launch_pending_until_after_configuration_done() {
    let (stdin, read) = pipe();
    let (mut write, stdout) = pipe();
    let (tx, rx) = mpsc::channel();
    let client = Client::start(
        Launch::Spawned(Spawned {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(io::empty()),
            control: Box::new(Remote),
        }),
        move || {
            let _ = tx.send(());
        },
    )
    .unwrap();
    let mut reader = BufReader::new(read);
    let mut receive = |name: &str| {
        let mut frame = Vec::new();
        assert!(matches!(
            wire::read(&mut reader, &mut frame).unwrap(),
            Frame::Message
        ));
        let value = Json::parse(std::str::from_utf8(&frame).unwrap()).unwrap();
        assert_eq!(value.get("command").and_then(Json::as_str), Some(name));
        value
    };
    let next = || loop {
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut batch = client.drain();
        if !batch.is_empty() {
            assert_eq!(batch.len(), 1);
            return batch.remove(0);
        }
    };
    assert_eq!(client.initialize(true), 1);
    assert_eq!(
        receive("initialize")
            .get("arguments")
            .unwrap()
            .get("supportsRunInTerminalRequest"),
        Some(&Json::Bool(true))
    );
    wire::write(&mut write,r#"{"type":"response","command":"initialize","request_seq":1,"success":true,"body":{"supportsConfigurationDoneRequest":true}}"#).unwrap();
    assert!(matches!(
        next(),
        Message::Response {
            request_seq: 1,
            result: Ok(_),
            ..
        }
    ));
    client.request("launch", Json::Null);
    receive("launch");
    wire::write(
        &mut write,
        r#"{"type":"request","command":"runInTerminal","seq":9,"arguments":{"args":["demo.exe"]}}"#,
    )
    .unwrap();
    let Message::Request { seq, command, .. } = next() else {
        panic!()
    };
    client.respond(
        seq,
        &command,
        Ok(Json::object([("processId", Json::Number(77.0))])),
    );
    assert_eq!(
        receive("runInTerminal").get("request_seq"),
        Some(&Json::Number(9.0))
    );
    wire::write(&mut write, r#"{"type":"event","event":"initialized"}"#).unwrap();
    assert!(matches!(next(), Message::Event{event,..} if event=="initialized"));
    client.request("setBreakpoints", Json::Null);
    client.request("configurationDone", Json::Null);
    receive("setBreakpoints");
    receive("configurationDone");
    wire::write(
        &mut write,
        r#"{"type":"response","request_seq":2,"command":"launch","success":true}"#,
    )
    .unwrap();
    assert!(matches!(
        next(),
        Message::Response {
            request_seq: 2,
            result: Ok(_),
            ..
        }
    ));
    client.disconnect(false);
    assert_eq!(
        receive("disconnect")
            .get("arguments")
            .unwrap()
            .get("terminateDebuggee"),
        Some(&Json::Bool(false))
    );
    drop(write);
    assert!(matches!(next(), Message::Closed(_)));
}
