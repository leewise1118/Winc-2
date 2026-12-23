//! 真实调试适配器测试。设置 `LLDB_DAP` 为可执行文件，或把 lldb-dap 加到 PATH。
//! cargo test -p winc-dap --test lldb -- --ignored --nocapture

use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use winc_dap::{Client, Json, Launch, Message};

#[test]
#[ignore = "requires lldb-dap and permission to debug a child process"]
fn breakpoint_frames_locals_and_exit() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo.rs");
    let dir = std::env::temp_dir().join(format!("winc-dap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join(format!("demo{}", std::env::consts::EXE_SUFFIX));
    assert!(
        Command::new("rustc")
            .arg(&source)
            .args(["-g", "--cfg", "verify_dap_env", "-o"])
            .arg(&program)
            .status()
            .unwrap()
            .success()
    );
    let adapter = std::env::var_os("LLDB_DAP").unwrap_or_else(|| "lldb-dap".into());
    let (tx, rx) = mpsc::channel();
    let client = Client::start(Launch::Command(Command::new(adapter)), move || {
        let _ = tx.send(());
    })
    .unwrap();
    let mut verified = false;
    let mut local = false;
    let mut exited = false;
    let mut stopped_thread = Json::Null;
    let deadline = Instant::now() + Duration::from_secs(75);
    client.initialize(false);
    'session: loop {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("DAP timeout");
        for message in client.drain() {
            match message {
                Message::Response {
                    command, result, ..
                } => {
                    let body = result.unwrap_or_else(|e| panic!("{command}: {e}"));
                    eprintln!("{command} succeeded");
                    match command.as_str() {
                        "initialize" => {
                            let (mut configs, errors) = winc_config::parse_debug_configs(
                                &dir.join("debug.json"),
                                r#"{"configurations":[{"type":"lldb-dap","request":"launch","name":"test","program":"demo","env":{"WINC_DEBUG_TEST":"a=b c"}}]}"#,
                            );
                            assert!(errors.is_empty(), "{errors:?}");
                            let args = configs.remove(0).arguments();
                            client.request(
                                "launch",
                                Json::object([
                                    ("program", Json::String(program.to_str().unwrap().into())),
                                    ("cwd", Json::String(dir.to_str().unwrap().into())),
                                    ("env", args.get("env").unwrap().clone()),
                                    ("disableASLR", Json::Bool(false)),
                                    ("stopOnEntry", Json::Bool(false)),
                                ]),
                            );
                        }
                        "setBreakpoints" => {
                            let bp = &body.get("breakpoints").unwrap().as_array().unwrap()[0];
                            assert_eq!(bp.get("verified"), Some(&Json::Bool(true)), "{bp:?}");
                            verified = true;
                            client.request(
                                "configurationDone",
                                Json::object([] as [(&str, Json); 0]),
                            );
                        }
                        "stackTrace" => {
                            let frame = &body.get("stackFrames").unwrap().as_array().unwrap()[0];
                            assert_eq!(frame.get("line"), Some(&Json::Number(3.0)), "{frame:?}");
                            client.request(
                                "scopes",
                                Json::object([("frameId", frame.get("id").unwrap().clone())]),
                            );
                        }
                        "scopes" => {
                            let scope = &body.get("scopes").unwrap().as_array().unwrap()[0];
                            client.request(
                                "variables",
                                Json::object([(
                                    "variablesReference",
                                    scope.get("variablesReference").unwrap().clone(),
                                )]),
                            );
                        }
                        "variables" => {
                            let vars = body.get("variables").unwrap().as_array().unwrap();
                            assert!(
                                vars.iter().any(|v| v.get("name").and_then(Json::as_str)
                                    == Some("counter")
                                    && v.get("value").and_then(Json::as_str) == Some("42")),
                                "{vars:?}"
                            );
                            local = true;
                            client.request(
                                "continue",
                                Json::object([("threadId", stopped_thread.clone())]),
                            );
                        }
                        _ => (),
                    }
                }
                Message::Event { event, body } => match event.as_str() {
                    "initialized" => {
                        client.request(
                            "setBreakpoints",
                            Json::object([
                                (
                                    "source",
                                    Json::object([(
                                        "path",
                                        Json::String(source.to_str().unwrap().into()),
                                    )]),
                                ),
                                (
                                    "breakpoints",
                                    Json::Array(vec![Json::object([("line", Json::Number(3.0))])]),
                                ),
                            ]),
                        );
                    }
                    "stopped" => {
                        assert_eq!(
                            body.get("reason").and_then(Json::as_str),
                            Some("breakpoint"),
                            "{body:?}"
                        );
                        stopped_thread = body.get("threadId").unwrap().clone();
                        client.request(
                            "stackTrace",
                            Json::object([("threadId", stopped_thread.clone())]),
                        );
                    }
                    "exited" => {
                        assert_eq!(body.get("exitCode"), Some(&Json::Number(0.0)));
                        exited = true;
                    }
                    "terminated" => client.disconnect(false),
                    "output" => eprintln!("{body:?}"),
                    _ => (),
                },
                Message::Request { command, .. } => panic!("unexpected reverse request: {command}"),
                Message::Stderr(error) => eprintln!("{error}"),
                Message::Closed(reason) => {
                    assert!(verified && local && exited, "unexpected close: {reason}");
                    break 'session;
                }
            }
        }
    }
    let _ = std::fs::remove_file(program);
    let _ = std::fs::remove_file(dir.join("demo.pdb"));
    let _ = std::fs::remove_dir(dir);
}
