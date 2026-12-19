use futures_util::{SinkExt, StreamExt};
use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use winc_bridge::{
    session::Session,
    transport::{Bridge, Repository},
};
use winc_protocol::{Credentials, Frame, Request};

struct Preview;
impl Repository for Preview {
    fn read(&self, _: Request) -> Frame {
        unreachable!()
    }
    fn image(&self, id: &str, edge: u32) -> Option<Vec<u8>> {
        (id == "test" && edge == 480).then(|| vec![42; 12 * 1024 * 1024])
    }
    fn cancel(&self) {}
}

#[tokio::test]
async fn authorized_stream_and_revoke() {
    tokio::time::timeout(Duration::from_secs(10), scenario())
        .await
        .unwrap()
}
async fn scenario() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (bridge, key, mut queue) = Bridge::open(|| {}).unwrap();
    bridge.repository(|_| std::sync::Arc::new(Preview));
    let mut session = Session::new(bridge.epoch(), "s".into(), "repo".into());
    session.allow_control(true);
    let server = tokio::spawn(bridge.clone().serve(listener));
    let url = format!("ws://{addr}/v1/session");
    assert!(connect_async(&url).await.is_err());
    let pair = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let body = serde_json::json!({"device":"phone","key":key}).to_string();
        write!(stream,"POST /v1/pair HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",body.len(),body).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        serde_json::from_str::<Credentials>(response.split_once("\r\n\r\n").unwrap().1)
            .unwrap()
            .token
    });
    let device = loop {
        if let Some((id, _)) = bridge.pending() {
            break id;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert!(!pair.is_finished());
    bridge.decide(&device, true);
    let token = pair.await.unwrap();
    let request = || {
        let mut req = url.as_str().into_client_request().unwrap();
        req.headers_mut()
            .insert("Authorization", format!("Bearer {token}").parse().unwrap());
        req
    };
    let mut web = request();
    web.headers_mut()
        .insert("Origin", "https://example.org".parse().unwrap());
    assert!(connect_async(web).await.is_err());
    let (mut socket, _) = connect_async(request()).await.unwrap();
    socket
        .send(Message::text(r#"{"type":"hello","v":1}"#))
        .await
        .unwrap();
    bridge.process(queue.recv().await.unwrap(), &mut session, |_| panic!());
    let ready = socket.next().await.unwrap().unwrap().into_text().unwrap();
    assert!(matches!(
        serde_json::from_str::<Frame>(&ready).unwrap(),
        Frame::Ready {
            snapshot: Some(_),
            ..
        }
    ));
    session.start("中文", winc_protocol::Source::Desktop);
    let frame = socket.next().await.unwrap().unwrap().into_text().unwrap();
    assert!(matches!(
        serde_json::from_str::<Frame>(&frame).unwrap(),
        Frame::Upsert { seq: 1, .. }
    ));
    let _ = socket.next().await;
    let (start, started) = tokio::sync::oneshot::channel();
    let (resume, wait) = std::sync::mpsc::channel();
    let auth = token.clone();
    let download = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream,"GET /v1/images/test?size=480 HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {auth}\r\nConnection: close\r\n\r\n").unwrap();
        let mut first = [0; 1024];
        stream.read_exact(&mut first).unwrap();
        assert!(first.starts_with(b"HTTP/1.1 200"));
        start.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut tail = Vec::new();
        stream.read_to_end(&mut tail).unwrap();
        assert!(first.len() + tail.len() < 12 * 1024 * 1024);
    });
    started.await.unwrap();
    let body = serde_json::json!({"type":"turn.cancel","epoch":bridge.epoch(),"session":"s","turn":"t1","id":"q"});
    socket.send(Message::text(body.to_string())).await.unwrap();
    let cmd = queue.recv().await.unwrap();
    bridge.revoke(&device);
    resume.send(()).unwrap();
    download.await.unwrap();
    bridge.process(cmd, &mut session, |_| panic!("revoked command executed"));
    assert!(!matches!(socket.next().await, Some(Ok(Message::Text(_)))));
    assert!(connect_async(request()).await.is_err());
    server.abort();
}
