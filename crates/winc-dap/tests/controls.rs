//! Real LLDB controls tests. Set `LLDB_DAP` and use a developer shell with
//! cl.exe (Windows), or CXX/c++ elsewhere. Run with --ignored --test-threads=1.
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use winc_dap::{Client, Json, Launch, Message};

struct Fixture {
    dir: PathBuf,
    source: PathBuf,
    program: PathBuf,
    child: Option<Child>,
}

impl Fixture {
    fn compile(name: &str) -> Self {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/controls.cpp");
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("controls-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let program = dir.join(format!("controls{}", std::env::consts::EXE_SUFFIX));
        let fixture = Self {
            dir,
            source,
            program,
            child: None,
        };
        let compiler = std::env::var_os("CXX").unwrap_or_else(|| {
            if cfg!(target_env = "msvc") {
                "cl".into()
            } else {
                "c++".into()
            }
        });
        let mut command = Command::new(compiler);
        command.current_dir(&fixture.dir);
        if cfg!(target_env = "msvc") {
            command
                .args(["/nologo", "/EHsc", "/Z7", "/Od", "/Fecontrols.exe"])
                .arg(&fixture.source)
                .args(["/link", "/debug", "/incremental:no"]);
        } else {
            command
                .args(["-g", "-O0", "-std=c++17", "-pthread", "-o"])
                .arg(&fixture.program)
                .arg(&fixture.source);
        }
        assert!(
            command
                .status()
                .expect("C++ compiler (use the VS Developer shell on Windows)")
                .success()
        );
        fixture
    }
    fn line(&self, marker: &str) -> Json {
        let source = include_str!("fixtures/controls.cpp");
        Json::Number((source.lines().position(|s| s.contains(marker)).unwrap() + 1) as f64)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
        for name in ["controls.obj", "controls.pdb", "controls.exe", "controls"] {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
        let _ = std::fs::remove_dir(&self.dir);
    }
}

struct Session {
    client: Client,
    wake: mpsc::Receiver<()>,
    queue: VecDeque<Message>,
    deadline: Instant,
    output: String,
}

fn empty() -> Json {
    Json::object([] as [(&str, Json); 0])
}
fn string(s: &str) -> Json {
    Json::String(s.into())
}
fn first<'a>(body: &'a Json, k: &str) -> &'a Json {
    body.get(k)
        .and_then(Json::as_array)
        .and_then(|v| v.first())
        .unwrap_or_else(|| panic!("Missing {k}: {body:?}"))
}
impl Session {
    fn start() -> Self {
        let adapter = std::env::var_os("LLDB_DAP").unwrap_or_else(|| "lldb-dap".into());
        let (tx, wake) = mpsc::channel();
        let client = Client::start(Launch::Command(Command::new(adapter)), move || {
            let _ = tx.send(());
        })
        .unwrap();
        let mut s = Self {
            client,
            wake,
            queue: VecDeque::new(),
            deadline: Instant::now() + Duration::from_secs(75),
            output: String::new(),
        };
        let seq = s.client.initialize(false);
        s.response(seq);
        s
    }
    // Preserve out-of-order stops (notably initialized before launch response).
    fn wait(&mut self, label: &str, predicate: impl Fn(&Message) -> bool) -> Message {
        loop {
            if let Some(i) = self.queue.iter().position(&predicate) {
                return self.queue.remove(i).unwrap();
            }
            let timeout = self.deadline.saturating_duration_since(Instant::now());
            assert!(
                !timeout.is_zero() && self.wake.recv_timeout(timeout).is_ok(),
                "timeout waiting for {label}: {:?} {}",
                self.queue,
                self.output
            );
            for msg in self.client.drain() {
                match &msg {
                    Message::Response {
                        command,
                        result: Err(e),
                        ..
                    } => panic!("{command}: {e} {}", self.output),
                    Message::Event { event, body } if event == "output" => self.output.push_str(
                        body.get("output")
                            .and_then(Json::as_str)
                            .unwrap_or_default(),
                    ),
                    Message::Stderr(s) => eprintln!("{s}"),
                    Message::Closed(s)
                        if !self.queue.iter().any(&predicate) && !predicate(&msg) =>
                    {
                        panic!("closed waiting for {label}: {s} {}", self.output)
                    }
                    _ => self.queue.push_back(msg),
                }
            }
        }
    }
    fn response(&mut self, seq: u32) -> Json {
        let msg = self.wait(
            &format!("response {seq}"),
            |m| matches!(m,Message::Response{request_seq,..} if *request_seq==seq),
        );
        let Message::Response { result, .. } = msg else {
            unreachable!()
        };
        result.unwrap()
    }
    fn request(&mut self, cmd: &str, args: Json) -> Json {
        let seq = self.client.request(cmd, args);
        self.response(seq)
    }
    fn event(&mut self, k: &str) -> Json {
        let msg = self.wait(k, |m| matches!(m,Message::Event{event,..} if event==k));
        let Message::Event { body, .. } = msg else {
            unreachable!()
        };
        body
    }
    fn disconnect(&mut self) {
        self.client.disconnect(false);
        self.wait(
            "disconnect",
            |m| matches!(m,Message::Response{command,..} if command=="disconnect"),
        );
        self.wait("adapter close", |m| matches!(m, Message::Closed(_)));
    }
    fn stack(&mut self, thread: &Json) -> Json {
        let body = self.request("stackTrace", Json::object([("threadId", thread.clone())]));
        first(&body, "stackFrames").clone()
    }
    fn step(&mut self, cmd: &str, thread: &Json) -> Json {
        self.request(cmd, Json::object([("threadId", thread.clone())]));
        let stopped = self.event("stopped");
        assert_eq!(stopped.get("reason"), Some(&string("step")), "{stopped:?}");
        self.stack(thread)
    }
}
#[test]
#[ignore = "requires a native C++ compiler, LLDB_DAP and local attach permission"]
fn attach_pause_stack_then_detach_keeps_child_running() {
    let mut f = Fixture::compile("attach");
    let child = f.child.insert(
        Command::new(&f.program)
            .arg("attach")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line == "alive" && tx.send(()).is_err() {
                break;
            }
        }
    });
    rx.recv_timeout(Duration::from_secs(5))
        .expect("fixture did not start");
    let mut s = Session::start();
    let seq = s.client.request(
        "attach",
        Json::object([
            ("pid", Json::Number(f64::from(child.id()))),
            ("stopOnEntry", Json::Bool(true)),
        ]),
    );
    s.event("initialized");
    s.request("configurationDone", empty());
    s.response(seq);
    s.event("stopped");
    let threads = s.request("threads", empty());
    let thread = first(&threads, "threads").get("id").unwrap().clone();
    while rx.try_recv().is_ok() {}
    s.request("continue", Json::object([("threadId", thread.clone())]));
    rx.recv_timeout(Duration::from_secs(5))
        .expect("attached child failed to resume");
    rx.recv_timeout(Duration::from_secs(3))
        .expect("missing second heartbeat");
    s.request("pause", Json::object([("threadId", thread)]));
    let stopped = s.event("stopped");
    let frame = s.stack(stopped.get("threadId").expect("paused thread"));
    assert!(frame.get("id").is_some(), "{frame:?}");
    s.disconnect();
    assert!(
        child.try_wait().unwrap().is_none(),
        "detach terminated child"
    );
    while rx.try_recv().is_ok() {}
    rx.recv_timeout(Duration::from_secs(4))
        .expect("detached child is still paused");
}
#[test]
#[ignore = "requires a native C++ compiler and LLDB_DAP"]
fn conditional_logpoint_and_source_steps() {
    let f = Fixture::compile("step");
    let mut s = Session::start();
    let seq = s.client.request(
        "launch",
        Json::object([
            ("program", string(f.program.to_str().unwrap())),
            ("cwd", string(f.dir.to_str().unwrap())),
            ("disableASLR", Json::Bool(false)),
            ("stopOnEntry", Json::Bool(false)),
        ]),
    );
    s.event("initialized");
    let source = Json::object([("path", string(f.source.to_str().unwrap()))]);
    let bp = s.request(
        "setBreakpoints",
        Json::object([
            ("source", source),
            (
                "breakpoints",
                Json::Array(vec![
                    Json::object([
                        ("line", f.line("log-here")),
                        ("logMessage", string("iteration={counter}")),
                    ]),
                    Json::object([
                        ("line", f.line("break-here")),
                        ("condition", string("counter == 2")),
                    ]),
                    Json::object([("line", f.line("next-here")), ("hitCondition", string("4"))]),
                ]),
            ),
        ]),
    );
    let bp = bp.get("breakpoints").unwrap().as_array().unwrap();
    assert_eq!(bp.len(), 3);
    assert!(
        bp.iter()
            .all(|p| p.get("verified") == Some(&Json::Bool(true))),
        "{bp:?}"
    );
    s.request("configurationDone", empty());
    s.response(seq);
    let stopped = s.event("stopped");
    assert_eq!(
        stopped.get("reason"),
        Some(&string("breakpoint")),
        "{stopped:?}"
    );
    let thread = stopped.get("threadId").unwrap();
    let frame = s.stack(thread);
    assert_eq!(frame.get("line"), Some(&f.line("break-here")));
    let value = s.request(
        "evaluate",
        Json::object([
            ("frameId", frame.get("id").unwrap().clone()),
            ("expression", string("counter")),
            ("context", string("watch")),
        ]),
    );
    assert_eq!(value.get("result"), Some(&string("2")), "{value:?}");
    for n in 0..=2 {
        assert!(s.output.contains(&format!("iteration={n}")), "{}", s.output);
    }
    let inner = s.step("stepIn", thread);
    assert!(
        inner
            .get("name")
            .and_then(Json::as_str)
            .unwrap()
            .contains("increment"),
        "{inner:?}"
    );
    let caller = s.step("stepOut", thread);
    assert!(
        caller
            .get("name")
            .and_then(Json::as_str)
            .unwrap()
            .contains("main"),
        "{caller:?}"
    );
    let next = s.step("next", thread);
    assert_ne!(next.get("line"), caller.get("line"), "{next:?}");
    s.request("continue", Json::object([("threadId", thread.clone())]));
    let hit = s.event("stopped");
    assert_eq!(hit.get("reason"), Some(&string("breakpoint")), "{hit:?}");
    assert_eq!(s.stack(thread).get("line"), Some(&f.line("next-here")));
    assert!(s.output.contains("iteration=3"), "{}", s.output);
    s.request("continue", Json::object([("threadId", thread.clone())]));
    assert_eq!(s.event("exited").get("exitCode"), Some(&Json::Number(0.0)));
    s.disconnect();
}
