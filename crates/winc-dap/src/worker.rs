//! 三个管道各自独立阻塞。监控线程串行处理消息、超时与退出，管道阻塞不会妨碍终止。
use super::{Json, Launch, Message, Spawned, protocol};
use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use winc_lsp::wire::{self, Frame};

const POLL: Duration = Duration::from_millis(50);
const GRACE: Duration = Duration::from_secs(2);

pub(super) enum Signal {
    Request(u32, String, Json),
    Reply(u32, u32, String, Result<Json, String>),
    Incoming(Message),
    End(io::Result<()>),
}

fn read(stdout: impl Read, tx: &Sender<Signal>) -> io::Result<()> {
    let mut input = BufReader::new(stdout);
    let mut bytes = Vec::new();
    loop {
        let message = match wire::read(&mut input, &mut bytes)? {
            Frame::Message => protocol::decode(&bytes)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid DAP message"))?,
            Frame::Skipped(n) => {
                Message::Stderr(format!("Skipped oversized DAP message ({n} bytes)"))
            }
            Frame::End => break,
        };
        if tx.send(Signal::Incoming(message)).is_err() {
            break;
        }
    }
    Ok(())
}

fn pipes(
    stdin: Box<dyn Write + Send>,
    stdout: Box<dyn Read + Send>,
    mut stderr: Box<dyn Read + Send>,
    sender: Sender<Signal>,
) -> io::Result<Sender<Json>> {
    let (out, pending) = mpsc::channel::<Json>();
    let writer = sender.clone();
    thread::Builder::new()
        .name("dap-writer".into())
        .spawn(move || {
            let mut stdin = stdin;
            for message in pending {
                if let Err(error) = wire::write(&mut stdin, &message.compact()) {
                    let _ = writer.send(Signal::End(Err(error)));
                    break;
                }
            }
        })?;
    let reader = sender.clone();
    thread::Builder::new()
        .name("dap-reader".into())
        .spawn(move || {
            let result = read(stdout, &reader);
            let _ = reader.send(Signal::End(result));
        })?;
    thread::Builder::new()
        .name("dap-stderr".into())
        .spawn(move || {
            let mut buf = [0; 8192];
            loop {
                match stderr.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                        if sender
                            .send(Signal::Incoming(Message::Stderr(text)))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })?;
    Ok(out)
}

#[derive(Default)]
struct Pending(HashMap<u32, (String, Instant)>);

impl Pending {
    fn receive(&mut self, mut message: Message) -> Option<Message> {
        if let Message::Response {
            request_seq,
            command,
            ..
        } = &mut message
        {
            // A timed out response must not update a newer stop's state.
            let (expected, _) = self.0.get(request_seq)?;
            if command.is_empty() {
                // CodeLLDB leaves `command` empty on some error responses.
                *command = expected.clone();
            } else if expected != command {
                return Some(Message::Stderr(format!(
                    "Unexpected DAP response: {command}, expected {expected}"
                )));
            }
            self.0.remove(request_seq);
        }
        Some(message)
    }

    fn expire(&mut self, now: Instant, emit: &impl Fn(Message)) {
        self.0.retain(|&request_seq, (command, deadline)| {
            if *deadline > now {
                return true;
            }
            emit(Message::Response {
                request_seq,
                command: command.clone(),
                result: Err(format!("DAP {command} timed out")),
            });
            false
        });
    }
}

pub(super) fn run(
    launch: Launch,
    sender: Sender<Signal>,
    commands: Receiver<Signal>,
    emit: &impl Fn(Message),
) -> io::Result<String> {
    let Spawned {
        stdin,
        stdout,
        stderr,
        mut control,
    } = match launch {
        Launch::Command(mut command) => wire::spawn(&mut command)?,
        Launch::Spawned(process) => process,
    };
    let mut pending = Pending::default();
    let mut disconnect = None;
    let mut exit: Option<(Instant, String)> = None;
    let mut poll = Instant::now();
    let result = (|| {
        let out = pipes(stdin, stdout, stderr, sender)?;
        loop {
            let now = Instant::now();
            if now >= poll {
                poll = now + POLL;
                pending.expire(now, emit);
                if disconnect.is_some_and(|deadline| now >= deadline) {
                    return Ok("DAP disconnected".into());
                }
                // 先让输出管道读完退出事件，子进程继承了管道时也必须有界退出。
                if let Some((deadline, text)) = &exit {
                    if now >= *deadline {
                        return Ok(text.clone());
                    }
                } else if let Some(status) = control.try_wait()? {
                    exit = Some((now + GRACE, status.text));
                }
            }
            let frame = match commands.recv_timeout(POLL) {
                Ok(Signal::Request(seq, command, arguments)) => {
                    let timeout = match command.as_str() {
                        "launch"
                        | "attach"
                        | "setBreakpoints"
                        | "setExceptionBreakpoints"
                        | "configurationDone" => Duration::from_secs(120),
                        "disconnect" => {
                            disconnect = Some(now + GRACE);
                            GRACE
                        }
                        _ => Duration::from_secs(30),
                    };
                    pending
                        .0
                        .insert(seq, (command.clone(), Instant::now() + timeout));
                    protocol::request(seq, command, arguments)
                }
                Ok(Signal::Reply(id, seq, command, result)) => {
                    protocol::reply(id, seq, command, result)
                }
                Ok(Signal::Incoming(message)) => {
                    if let Some(message) = pending.receive(message) {
                        emit(message);
                    }
                    continue;
                }
                Ok(Signal::End(result)) => {
                    result?;
                    return Ok(exit.take().map(|(_, text)| text).unwrap_or_default());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(String::new()),
            };
            out.send(frame)
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "DAP writer stopped"))?;
        }
    })();
    control.kill();
    let _ = control.wait();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn timeout_is_reported_once_and_late_responses_are_discarded() {
        let now = Instant::now();
        let mut pending = Pending::default();
        pending.0.insert(2, ("next".into(), now));
        pending.0.insert(1, ("threads".into(), now + GRACE));
        let output = RefCell::new(Vec::new());
        for _ in 0..2 {
            pending.expire(now, &|message| output.borrow_mut().push(message));
        }
        assert!(matches!(
            output.borrow().as_slice(),
            [Message::Response {
                request_seq: 2,
                result: Err(_),
                ..
            }]
        ));
        assert!(
            pending
                .receive(Message::Response {
                    request_seq: 2,
                    command: "next".into(),
                    result: Ok(Json::Null)
                })
                .is_none()
        );
        assert!(
            pending
                .receive(Message::Response {
                    request_seq: 1,
                    command: "threads".into(),
                    result: Ok(Json::Null)
                })
                .is_some()
        );
        // CodeLLDB omits `command` on some error responses; match by request_seq.
        pending.0.insert(3, ("evaluate".into(), now + GRACE));
        assert!(matches!(
            pending.receive(Message::Response {
                request_seq: 3,
                command: String::new(),
                result: Err("eval failed".into()),
            }),
            Some(Message::Response {
                request_seq: 3,
                command,
                result: Err(_),
            }) if command == "evaluate"
        ));
    }

    #[test]
    fn utf8_framing_and_errors() {
        let (tx, rx) = mpsc::channel();
        let mut bytes = b"LLDB starting\n".to_vec();
        let args = Json::object([("expression", Json::String("测试\n\"a\"".into()))]);
        wire::write(
            &mut bytes,
            &protocol::request(1, "evaluate".into(), args.clone()).compact(),
        )
        .unwrap();
        wire::write(
            &mut bytes,
            &protocol::reply(2, 1, "evaluate".into(), Err("failed".into())).compact(),
        )
        .unwrap();
        read(&bytes[..], &tx).unwrap();
        assert!(
            matches!(rx.recv().unwrap(), Signal::Incoming(Message::Request{seq:1, arguments,..}) if arguments==args)
        );
        assert!(
            matches!(rx.recv().unwrap(),Signal::Incoming(Message::Response { request_seq:1,result:Err(reason),.. }) if reason=="failed")
        );
        assert!(read(&b"Content-Length: -1\r\n\r\n"[..], &tx).is_err());
        assert!(read(&b"Content-Length: 4\r\n\r\n{}"[..], &tx).is_err());
        assert!(read(&b"Content-Length: 2\r\n\r\n{}"[..], &tx).is_err());
        assert!(
            protocol::decode(
                br#"{"type":"response","request_seq":1,"command":"next","success":null}"#
            )
            .is_none()
        );
    }
}
