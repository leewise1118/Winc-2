//! Integration test for async streaming `session/prompt`, `session/update`, and `session/cancel`.
use std::{
    env,
    io::{self, Write},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use winc_config::Json;

fn run_mock_agent() {
    let mut lines = io::stdin().lines();
    let mut out = io::stdout().lock();
    let mut read = || {
        lines
            .next()
            .and_then(Result::ok)
            .and_then(|l| Json::parse(&l))
    };

    let init = read().expect("initialize");
    assert_eq!(
        init.get("method").and_then(Json::as_str),
        Some("initialize")
    );
    assert!(
        init.get("params")
            .unwrap()
            .get("clientCapabilities")
            .unwrap()
            .get("_meta")
            .unwrap()
            .get("terminal_output")
            .unwrap()
            .as_bool()
            .unwrap()
    );
    let load = env::args().nth(2).is_some();
    writeln!(
        out,
        r#"{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1,"_meta":{{"steering":{{"supported":true}}}},"agentCapabilities":{{"promptCapabilities":{{"image":true}},"loadSession":{load}}}}}}}"#
    )
    .unwrap();
    out.flush().unwrap();

    let new = read().expect("session/new");
    if load {
        assert_eq!(
            new.get("method").and_then(Json::as_str),
            Some("session/load")
        );
        assert_eq!(
            new.get("params")
                .unwrap()
                .get("sessionId")
                .and_then(Json::as_str),
            Some("previous")
        );
        if env::args().nth(2).as_deref() == Some("fail") {
            writeln!(
                out,
                r#"{{"jsonrpc":"2.0","id":2,"error":{{"code":-32602,"message":"expired"}}}}"#
            )
            .unwrap();
        } else {
            writeln!(out, r#"{{"jsonrpc":"2.0","id":2,"result":{{}}}}"#).unwrap();
        }
        out.flush().unwrap();
        let _ = read();
        return;
    }
    assert_eq!(
        new.get("method").and_then(Json::as_str),
        Some("session/new")
    );
    writeln!(
        out,
        r#"{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"sess-1"}}}}"#
    )
    .unwrap();
    out.flush().unwrap();

    while let Some(msg) = read() {
        let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
        if method == "session/set_config_option" {
            let params = msg.get("params").unwrap();
            assert_eq!(
                params.get("sessionId").and_then(Json::as_str),
                Some("sess-1")
            );
            assert_eq!(
                params.get("configId").and_then(Json::as_str),
                Some("reasoning_effort")
            );
            let id = msg.get("id").unwrap().compact();
            let result = match params.get("value").and_then(Json::as_str) {
                Some("high") => {
                    r#""result":{"configOptions":[{"id":"reasoning_effort","currentValue":"high"}]}"#
                }
                Some("unsupported") => r#""error":{"code":-32602,"message":"unsupported effort"}"#,
                _ => panic!("unexpected value"),
            };
            writeln!(out, r#"{{"jsonrpc":"2.0","id":{id},{result}}}"#).unwrap();
            out.flush().unwrap();
        } else if method == "session/prompt" {
            let id = msg.get("id").and_then(Json::as_number).unwrap() as u64;
            let text = msg
                .get("params")
                .and_then(|p| p.get("prompt"))
                .and_then(Json::as_array)
                .and_then(|a| a.first())
                .and_then(|b| b.get("text"))
                .and_then(Json::as_str)
                .unwrap_or("");
            if text == "world" {
                let image = &msg
                    .get("params")
                    .unwrap()
                    .get("prompt")
                    .unwrap()
                    .as_array()
                    .unwrap()[1];
                assert_eq!(image.get("data").unwrap().as_str(), Some("AAECAw=="));
                assert_eq!(image.get("mimeType").unwrap().as_str(), Some("image/png"));
                assert_eq!(image.get("type").unwrap().as_str(), Some("image"));
            }
            if text == "approve" {
                let request = r#"{"jsonrpc":"2.0","id":"req","method":"session/request_permission","params":{"sessionId":"sess-1","options":[{"optionId":"yes","name":"Allow once"}]}}"#;
                writeln!(out, "{request}").unwrap();
                out.flush().unwrap();
                let response = read().unwrap();
                assert_eq!(response.get("id").unwrap().as_str(), Some("req"));
                assert_eq!(
                    response
                        .get("result")
                        .unwrap()
                        .get("outcome")
                        .unwrap()
                        .get("optionId")
                        .unwrap()
                        .as_str(),
                    Some("yes")
                );
                writeln!(
                    out,
                    r#"{{"jsonrpc":"2.0","id":{id},"result":{{"stopReason":"end_turn"}}}}"#
                )
                .unwrap();
                out.flush().unwrap();
            } else if text == "slow" {
                writeln!(
                    out,
                    r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"sess-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"working..."}}}}}}}}"#
                )
                .unwrap();
                out.flush().unwrap();
                let steer = read().expect("steer");
                assert_eq!(
                    steer.get("method").and_then(Json::as_str),
                    Some("_session/steering")
                );
                let params = steer.get("params").unwrap();
                assert_eq!(
                    params
                        .get("_meta")
                        .unwrap()
                        .get("steering")
                        .unwrap()
                        .get("idleBehavior")
                        .unwrap()
                        .as_str(),
                    Some("promptRequired")
                );
                assert_eq!(
                    params.get("prompt").unwrap().as_array().unwrap()[0]
                        .get("text")
                        .unwrap()
                        .as_str(),
                    Some("adjust")
                );
                let sid = steer.get("id").unwrap().compact();
                writeln!(
                    out,
                    r#"{{"jsonrpc":"2.0","id":{sid},"result":{{"outcome":"injected"}}}}"#
                )
                .unwrap();
                out.flush().unwrap();
                // Wait for session/cancel notification.
                let cancel = read().expect("session/cancel");
                assert_eq!(
                    cancel.get("method").and_then(Json::as_str),
                    Some("session/cancel")
                );
                writeln!(
                    out,
                    r#"{{"jsonrpc":"2.0","id":{id},"result":{{"stopReason":"cancelled"}}}}"#
                )
                .unwrap();
                out.flush().unwrap();
            } else {
                for chunk in ["Hello, ", text, "!"] {
                    let encoded = Json::String(chunk.into()).compact();
                    writeln!(
                        out,
                        r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"sess-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":{encoded}}}}}}}}}"#
                    )
                    .unwrap();
                    out.flush().unwrap();
                }
                writeln!(
                    out,
                    r#"{{"jsonrpc":"2.0","id":{id},"result":{{"stopReason":"end_turn"}}}}"#
                )
                .unwrap();
                out.flush().unwrap();
            }
        }
    }
}

fn wait_events(
    client: &winc_acp::AsyncClient,
    mut pred: impl FnMut(&[winc_acp::Event]) -> bool,
) -> Vec<winc_acp::Event> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut all = Vec::new();
    while Instant::now() < deadline {
        all.extend(client.drain());
        if pred(&all) {
            return all;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "timed out waiting for ACP events; got: {all:?}; stderr: {}",
        client.stderr()
    );
}

fn main() {
    if env::args().nth(1).as_deref() == Some("mock-chat") {
        run_mock_agent();
        return;
    }

    let exe = env::current_exe().unwrap();
    let cwd = env::current_dir().unwrap();
    for mode in ["load", "fail"] {
        let mut cmd = Command::new(&exe);
        cmd.args(["mock-chat", mode]);
        let client =
            winc_acp::AsyncClient::connect(cmd, cwd.clone(), Some("previous".into()), || {});
        wait_events(&client, |events| {
            events.iter().any(|e| match e {
                winc_acp::Event::Connected { session_id } => {
                    mode == "load" && session_id == "previous"
                }
                winc_acp::Event::Error { message, .. } => {
                    mode == "fail" && message.contains("expired")
                }
                _ => false,
            })
        });
    }
    let mut cmd = Command::new(exe);
    cmd.arg("mock-chat");

    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_clone = wakes.clone();
    let client = winc_acp::AsyncClient::start(cmd, cwd, move || {
        wakes_clone.fetch_add(1, Ordering::Relaxed);
    });

    let connected = wait_events(&client, |ev| {
        ev.iter()
            .any(|e| matches!(e, winc_acp::Event::Connected { .. }))
    });
    assert!(wakes.load(Ordering::Relaxed) >= 1);
    assert!(connected.iter().any(|e| matches!(
        e,
        winc_acp::Event::Connected { session_id } if session_id == "sess-1"
    )));

    for value in ["high", "unsupported"] {
        let id = client
            .set_config_option("sess-1", "reasoning_effort", value)
            .unwrap();
        wait_events(&client, |events| {
            events.iter().any(|event| match event {
                winc_acp::Event::Setting(n, Ok(data)) => {
                    *n == id && value == "high" && data.contains("configOptions")
                }
                winc_acp::Event::Setting(n, Err(error)) => {
                    *n == id && value == "unsupported" && error == "unsupported effort"
                }
                _ => false,
            })
        });
    }
    assert!(
        connected
            .iter()
            .any(|e| matches!(e, winc_acp::Event::SteeringSupport))
    );
    // First turn: chunked streaming response.
    assert!(
        connected
            .iter()
            .any(|e| matches!(e, winc_acp::Event::ImageSupport))
    );
    client
        .prompt_with_images(
            vec!["world".into()],
            vec![("image/png".into(), vec![0, 1, 2, 3])],
        )
        .unwrap();
    let turn1 = wait_events(&client, |ev| {
        ev.iter()
            .any(|e| matches!(e, winc_acp::Event::TurnFinished { .. }))
    });
    let text: String = turn1
        .iter()
        .filter_map(|e| match e {
            winc_acp::Event::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello, world!");
    assert!(turn1.iter().any(|e| matches!(
        e,
        winc_acp::Event::TurnFinished { stop_reason, .. } if stop_reason == "end_turn"
    )));

    client.prompt("approve").unwrap();
    wait_events(&client, |ev| {
        ev.iter().any(|e| matches!(e, winc_acp::Event::Incoming(_)))
    });
    client
        .reply(
            r#""req""#,
            Ok(r#"{"outcome":{"outcome":"selected","optionId":"yes"}}"#),
        )
        .unwrap();
    wait_events(&client, |ev| {
        ev.iter()
            .any(|e| matches!(e, winc_acp::Event::TurnFinished { .. }))
    });
    // Cancel mid-stream.
    client.prompt("slow").unwrap();
    let _partial = wait_events(&client, |ev| {
        ev.iter().any(
            |e| matches!(e, winc_acp::Event::TextDelta { text, .. } if text.contains("working...")),
        )
    });
    let sid = client.steer(vec!["adjust".into()], vec![]).unwrap();
    let ack = wait_events(&client, |ev| {
        ev.iter().any(|e|matches!(e,winc_acp::Event::Setting(n,Ok(data)) if *n==sid && data.contains("injected")))
    });
    assert!(
        !ack.iter()
            .any(|e| matches!(e, winc_acp::Event::TurnFinished { .. }))
    );
    client.cancel().unwrap();
    let cancelled = wait_events(&client, |ev| {
        ev.iter()
            .any(|e| matches!(e, winc_acp::Event::TurnFinished { .. }))
    });
    assert!(cancelled.iter().any(|e| matches!(
        e,
        winc_acp::Event::TurnFinished { stop_reason, .. } if stop_reason == "cancelled"
    )));

    // Third turn after cancel still succeeds.
    client.prompt("again").unwrap();
    let turn3 = wait_events(&client, |ev| {
        ev.iter()
            .any(|e| matches!(e, winc_acp::Event::TurnFinished { .. }))
    });
    let text3: String = turn3
        .iter()
        .filter_map(|e| match e {
            winc_acp::Event::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text3, "Hello, again!");
}
