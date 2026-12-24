//! Run with test-mobile.ps1. Only the synthetic session can be accessed.
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};
use winc_acp::{AsyncClient, Event};
use winc_bridge::{
    session::{Action, Session},
    transport::Bridge,
};
use winc_protocol::State;
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--fixture") {
        fixture();
    } else if std::env::args().any(|a| a == "--interop") {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(mobile_interop());
    } else {
        println!("Skipped cross-repository test. Run test-mobile.ps1 on Windows.");
    }
}

fn fixture() {
    use serde_json::{Value, json};
    let mut lines = std::io::stdin().lines();
    let mut read = |method: &str| {
        let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        if !method.is_empty() {
            assert_eq!(v["method"], method);
        }
        v
    };
    let respond = |id: &Value, result: Value| {
        println!("{}", json!({"jsonrpc":"2.0","id":id,"result":result}))
    };
    respond(
        &read("initialize")["id"],
        json!({"protocolVersion":1,"agentCapabilities":{}}),
    );
    respond(&read("session/new")["id"], json!({"sessionId":"fixture"}));
    let prompt = read("session/prompt");
    assert_eq!(
        prompt["params"],
        json!({"sessionId":"fixture","prompt":[{"type":"text","text":"检查失败用例"}]})
    );
    for text in ["正在", "检查"] {
        println!(
            "{}",
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"fixture","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}}})
        );
    }
    if std::env::args().nth(2).as_deref() == Some("--permissions") {
        for id in [70, 71] {
            println!(
                "{}",
                json!({"jsonrpc":"2.0","id":id,"method":"session/request_permission",
                "params":{"sessionId":"fixture","toolCall":{"title":"fixture only"},
                "options":[{"name":"Allow once","optionId":"once"}]}})
            );
            let response = read("");
            assert_eq!(response["id"], id);
            let expected = if id == 70 {
                json!({"outcome":"selected","optionId":"once"})
            } else {
                json!({"outcome":"cancelled"})
            };
            assert_eq!(response["result"]["outcome"], expected);
        }
    }
    assert_eq!(read("session/cancel")["params"]["sessionId"], "fixture");
    respond(&prompt["id"], json!({"stopReason":"cancelled"}));
    let _ = lines.next();
}

async fn mobile_interop() {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.arg("--fixture");
    let agent = AsyncClient::start(cmd, std::env::current_dir().unwrap(), || {});
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            for event in agent.drain() {
                match event {
                    Event::Connected { session_id } => {
                        assert_eq!(session_id, "fixture");
                        return;
                    }
                    Event::Metadata(_) => {}
                    _ => panic!("ACP handshake failed"),
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap();
    let (bridge, key, mut queue) = Bridge::open(|| {}).unwrap();
    let mut s = Session::new(bridge.epoch(), "fixture".into(), "test".into());
    s.allow_control(true);
    let port=listener.local_addr().unwrap().port();
    let server = tokio::spawn(bridge.clone().serve(listener));
    let mut child =
        Command::new(std::env::var_os("WINC_MOBILE_TEST").expect("run test-mobile.ps1"))
            .env("WINC_TEST_PORT", port.to_string())
            .args(["--ignored", "--exact", "net::interoperability::loopback"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
    writeln!(child.stdin.take().unwrap(), "{key}").unwrap();
    let mut sends = 0;
    let mut stops = 0;
    let mut streamed = String::new();
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let result=tokio::time::timeout(Duration::from_secs(25),async{
        loop{
            tokio::select!{
                Some(cmd)=queue.recv()=>{
                    bridge.process(cmd,&mut s,|action|{
                        match action{
                            Action::Send(text)=>{agent.prompt_blocks(vec![text.into()]).unwrap();sends+=1}
                            Action::Create|Action::Open(..)|Action::Decide(..)=>panic!("unexpected create"),
                            Action::Cancel=>{agent.cancel().unwrap();stops+=1},
                        }
                        true
                    });
                }
                _=tick.tick()=>{
                    for event in agent.drain() {
                        match event {
                            Event::TextDelta{session_id,text}=>{
                                assert_eq!(session_id,"fixture");
                                streamed.push_str(&text);
                                s.append("t1","answer",&text);
                            }
                            Event::TurnFinished{session_id,stop_reason}=>{
                                assert_eq!(session_id,"fixture");
                                assert_eq!(stop_reason,"cancelled");
                                assert_eq!(s.current().1,&State::Stopping);
                                s.transition("t1",State::Idle)
                            }
                            _=>panic!("unexpected ACP event"),
                        }
                    }
                    if let Some((id,_))=bridge.pending(){bridge.decide(&id,true)}
                    if let Some(exit)=child.try_wait().unwrap(){break exit}
                }
            }
        }
    }).await;
    bridge.close();
    server.abort();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert!(result.expect("fixture deadline").success());
    assert_eq!((sends, stops), (1, 1));
    assert_eq!(streamed, "正在检查");
    assert_eq!(s.current().1, &State::Idle);
}
