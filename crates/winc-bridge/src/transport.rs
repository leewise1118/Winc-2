//! HTTP/WS transport for a loopback-only Tailscale Serve backend.
use super::{Share, session::Session};
use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::{get, post},
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use winc_protocol::{Credentials, Frame, Pair, Request};

type Subscription = (Vec<Frame>, broadcast::Receiver<Frame>);
type Reply = oneshot::Sender<Option<Credentials>>;
struct Access {
    share: Share,
    waiting: Option<Reply>,
    devices: std::collections::HashMap<String, watch::Sender<()>>,
}
#[derive(Clone)]
pub struct Bridge {
    access: Arc<Mutex<Access>>,
    tx: mpsc::Sender<Command>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
pub struct Command {
    device: String,
    request: Request,
    reply: Answer,
}
enum Answer {
    Subscribe(oneshot::Sender<Subscription>),
    Request(oneshot::Sender<Frame>),
}
impl Bridge {
    pub fn open(
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<(Self, String, mpsc::Receiver<Command>), getrandom::Error> {
        let (share, key) = Share::open()?;
        let (tx, rx) = mpsc::channel(64);
        Ok((
            Self {
                access: Arc::new(Mutex::new(Access {
                    share,
                    waiting: None,
                    devices: Default::default(),
                })),
                tx,
                wake: Arc::new(wake),
            },
            key,
            rx,
        ))
    }
    pub fn epoch(&self) -> String {
        self.access.lock().unwrap().share.epoch.clone()
    }
    pub fn pending(&self) -> Option<(String, String)> {
        self.access
            .lock()
            .unwrap()
            .share
            .pending()
            .map(|(id, label)| (id.into(), label.into()))
    }
    pub fn decide(&self, id: &str, approve: bool) {
        let mut a = self.access.lock().unwrap();
        if a.share.pending().is_none_or(|p| p.0 != id) {
            return;
        }
        let Some(reply) = a.waiting.take() else {
            return;
        };
        let credentials = a.share.decide(id, approve && !reply.is_closed());
        let accepted = credentials.is_some();
        if reply.send(credentials).is_ok() && accepted {
            a.devices.insert(id.into(), watch::channel(()).0);
        } else {
            a.share.revoke(id)
        }
    }
    pub fn issue(&self) -> Result<String, getrandom::Error> {
        let mut a = self.access.lock().unwrap();
        a.waiting = None;
        a.share.issue()
    }
    pub fn revoke(&self, id: &str) {
        let mut a = self.access.lock().unwrap();
        a.share.revoke(id);
        a.devices.remove(id);
    }
    pub fn close(&self) {
        let mut a = self.access.lock().unwrap();
        a.share.pairing = None;
        a.share.pending = None;
        a.waiting = None;
        a.share.devices.clear();
        a.devices.clear();
    }
    pub fn process(
        &self,
        cmd: Command,
        session: &mut Session,
        dispatch: impl FnOnce(super::session::Action<'_>) -> bool,
    ) {
        let a = self.access.lock().unwrap();
        if !a.share.active(&cmd.device) {
            return;
        }
        match cmd.reply {
            Answer::Subscribe(tx) => {
                if let Some(sub) = session.subscribe(cmd.request) {
                    let _ = tx.send(sub);
                }
            }
            Answer::Request(tx) => {
                if !tx.is_closed() {
                    let _ = tx.send(session.handle(&cmd.device, cmd.request, dispatch));
                }
            }
        }
    }
    pub async fn serve(self, listener: tokio::net::TcpListener) -> std::io::Result<()> {
        if listener.local_addr()?.ip() != std::net::Ipv4Addr::LOCALHOST {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let router = Router::new()
            .route("/v1/probe", get(probe))
            .route("/v1/pair", post(pair))
            .route("/v1/session", get(socket))
            .layer(DefaultBodyLimit::max(1024))
            .with_state(self);
        axum::serve(listener, router).await
    }
    fn enqueue(&self, device: &str, request: Request, reply: Answer) -> Option<()> {
        self.tx
            .try_send(Command {
                device: device.into(),
                request,
                reply,
            })
            .ok()?;
        (self.wake)();
        Some(())
    }
}
async fn probe(
    State(b): State<Bridge>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    if headers.contains_key(header::ORIGIN)
        || headers.get("x-winc-probe").and_then(|v| v.to_str().ok()) != Some(b.epoch().as_str())
    {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(ws.on_upgrade(|_| async {}))
}
async fn pair(
    State(b): State<Bridge>,
    headers: HeaderMap,
    Json(pair): Json<Pair>,
) -> Result<Json<Credentials>, StatusCode> {
    if headers.contains_key(header::ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    let (tx, rx) = oneshot::channel();
    {
        let mut a = b.access.lock().unwrap();
        a.share
            .request(pair, Instant::now())
            .ok_or(StatusCode::FORBIDDEN)?;
        a.waiting = Some(tx);
    }
    (b.wake)();
    tokio::time::timeout(Duration::from_secs(120), rx)
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
        .map(Json)
        .ok_or(StatusCode::FORBIDDEN)
}
async fn socket(
    State(b): State<Bridge>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    if headers.contains_key(header::ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let (id, mut revoked) = {
        let a = b.access.lock().unwrap();
        let id = a
            .share
            .authenticate(token)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        (
            id.to_owned(),
            a.devices
                .get(id)
                .ok_or(StatusCode::UNAUTHORIZED)?
                .subscribe(),
        )
    };
    Ok(ws
        .max_message_size(65536)
        .max_frame_size(65536)
        .on_upgrade(move |socket| async move {
            tokio::select! {biased;
                _=revoked.changed()=>{},
                _=run(socket,b,id)=>{},
            }
        }))
}
async fn read(ws: &mut WebSocket) -> Option<Request> {
    loop {
        match ws.recv().await?.ok()? {
            Message::Text(s) => return serde_json::from_str(&s).ok(),
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => return None,
        }
    }
}
async fn send(ws: &mut WebSocket, frame: Frame) -> Option<()> {
    let message = Message::Text(serde_json::to_string(&frame).ok()?.into());
    tokio::time::timeout(Duration::from_secs(5), ws.send(message))
        .await
        .ok()?
        .ok()
}
async fn run(mut ws: WebSocket, b: Bridge, id: String) -> Option<()> {
    let hello = tokio::time::timeout(Duration::from_secs(10), read(&mut ws))
        .await
        .ok()??;
    let (tx, rx) = oneshot::channel();
    b.enqueue(&id, hello, Answer::Subscribe(tx))?;
    let (frames, mut live) = rx.await.ok()?;
    for frame in frames {
        send(&mut ws, frame).await?
    }
    loop {
        let frame = tokio::select! {
            event=live.recv()=>event.ok()?,
            request=read(&mut ws)=>{
                let (tx,rx)=oneshot::channel();
                b.enqueue(&id,request?,Answer::Request(tx))?;
                rx.await.ok()?
            }
        };
        send(&mut ws, frame).await?;
    }
}
