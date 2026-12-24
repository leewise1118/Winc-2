//! Local-only synthetic agent. No files, credentials or real ACP session are read.
use std::{
    io::{self, IsTerminal},
    time::Duration,
};
use winc_bridge::{session::Session, transport::Bridge};
use winc_protocol::State;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !io::stderr().is_terminal() || !io::stdin().is_terminal() {
        return Err("interactive terminal required".into());
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:47881").await?;
    let (bridge, key, mut queue) = Bridge::open(|| {})?;
    let mut session = Session::new(bridge.epoch(), "mock".into(), "Mock workspace".into());
    session.allow_control(std::env::args().any(|arg| arg == "--control"));
    eprintln!(
        "Mock 127.0.0.1:47881 · one-time key {key}\nCommands: approve, deny, revoke, key, quit"
    );
    let (tx, mut commands) = tokio::sync::mpsc::channel(8);
    std::thread::spawn(move || {
        for line in io::stdin().lines().map_while(Result::ok) {
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let mut server = tokio::spawn(bridge.clone().serve(listener));
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut last: Option<(String, String)> = None;
    let mut devices = vec![];
    let mut output = String::new();
    let mut current = String::new();
    loop {
        tokio::select! {
            result=&mut server=>{result??;break}
            Some(cmd)=queue.recv()=>bridge.process(cmd,&mut session,|_|true),
            line=commands.recv()=>match line.as_deref(){
                Some("approve"|"deny")=>if let Some((id,_))=last.take(){
                    let approve=line.as_deref()==Some("approve");
                    bridge.decide(&id,approve);
                    if approve{devices.push(id)}
                },
                Some("revoke")=>for id in devices.drain(..){bridge.revoke(&id)},
                Some("key")=>eprintln!("One-time key {}",bridge.issue()?),
                Some("quit")|None=>break,
                _=>{}
            },
            _=tick.tick()=>{
                let pending=bridge.pending();
                if pending!=last{
                    if let Some((_,name))=&pending{eprintln!("Pair {name:?}? approve / deny")}
                    last=pending;
                }
                if let (Some(turn),state)=session.current(){
                    let turn=turn.to_owned();
                    if current!=turn{
                        current=turn.clone();
                        output="这是模拟会话。正在检查失败用例。\n\n```rust\nassert_eq!(2 + 2, 4);\n```\n\n**检查完成**".into();
                    }
                    if *state==State::Stopping || output.is_empty(){session.transition(&turn,State::Idle)}
                    else{
                        let ch=output.remove(0);
                        session.append(&turn,&format!("{turn}-assistant"),&ch.to_string());
                    }
                }
            }
        }
    }
    bridge.close();
    server.abort();
    Ok(())
}
