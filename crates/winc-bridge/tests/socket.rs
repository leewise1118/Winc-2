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
use winc_protocol::{Credentials, Frame, Request, State, Status};

struct Preview {
    reading: tokio::sync::Notify,
    cancelled: tokio::sync::Notify,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}
impl Repository for Preview {
    fn read(&self, request: Request) -> Frame {
        assert!(matches!(request, Request::GitStatus));
        self.reading.notify_one();
        self.release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(8))
            .unwrap();
        Frame::Error {
            code: "cancelled".into(),
        }
    }
    fn image(&self, id: &str, edge: u32) -> Option<Vec<u8>> {
        (id == "test" && edge == 480).then(|| vec![42; 12 * 1024 * 1024])
    }
    fn cancel(&self) {
        self.cancelled.notify_one();
    }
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
    let (release, blocked) = std::sync::mpsc::channel();
    let preview = std::sync::Arc::new(Preview {
        reading: Default::default(),
        cancelled: Default::default(),
        release: std::sync::Mutex::new(blocked),
    });
    let repo = preview.clone();
    bridge.repository(move |_| repo.clone());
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
    // Hold a repository read and a preview download open on the same device.
    // An ACP stop must still reach the main thread and receive a queued ack.
    socket
        .send(Message::text(r#"{"type":"git.status"}"#))
        .await
        .unwrap();
    preview.reading.notified().await;
    let stop = serde_json::json!({"type":"turn.cancel","epoch":bridge.epoch(),"session":"s","turn":"t1","id":"stop"});
    socket.send(Message::text(stop.to_string())).await.unwrap();
    let cmd = queue.recv().await.unwrap();
    bridge.process(cmd, &mut session, |action| {
        matches!(action, winc_bridge::session::Action::Cancel)
    });
    let mut ack = false;
    let mut stopping = false;
    for _ in 0..2 {
        let text = socket.next().await.unwrap().unwrap().into_text().unwrap();
        match serde_json::from_str::<Frame>(&text).unwrap() {
            Frame::Ack {
                id,
                status: Status::Queued,
                ..
            } if id == "stop" => ack = true,
            Frame::Turn {
                state: State::Stopping,
                ..
            } => stopping = true,
            _ => panic!("unexpected frame while stopping"),
        }
    }
    assert!(ack && stopping);
    session.transition("t1", State::Idle);
    session.start("next", winc_protocol::Source::Desktop);
    for _ in 0..3 {
        assert!(matches!(socket.next().await, Some(Ok(Message::Text(_)))));
    }
    let body = serde_json::json!({"type":"turn.cancel","epoch":bridge.epoch(),"session":"s","turn":"t2","id":"q"});
    socket.send(Message::text(body.to_string())).await.unwrap();
    let cmd = queue.recv().await.unwrap();
    bridge.revoke(&device);
    preview.cancelled.notified().await;
    release.send(()).unwrap();
    resume.send(()).unwrap();
    download.await.unwrap();
    bridge.process(cmd, &mut session, |_| panic!("revoked command executed"));
    assert_eq!(session.current(), (Some("t2"), &State::Running));
    assert!(!matches!(socket.next().await, Some(Ok(Message::Text(_)))));
    assert!(connect_async(request()).await.is_err());
    server.abort();
}
