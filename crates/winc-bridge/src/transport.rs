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
pub trait Repository: Send + Sync {
    fn read(&self, request: Request) -> Frame;
    fn image(&self, id: &str, edge: u32) -> Option<Vec<u8>>;
    fn cancel(&self);
}
type OpenRepo = Arc<dyn Fn(&str) -> Arc<dyn Repository> + Send + Sync>;
struct Lease(Arc<dyn Repository>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.cancel()
    }
}
struct Access {
    readers: std::collections::HashMap<String, std::sync::Weak<dyn Repository>>,
    repo: Option<OpenRepo>,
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
                    readers: Default::default(),
                    repo: None,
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
    pub fn repository(&self, f: impl Fn(&str) -> Arc<dyn Repository> + Send + Sync + 'static) {
        self.access.lock().unwrap().repo = Some(Arc::new(f));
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
    /// Grant only the local process started by the desktop. Never accept a
    /// device name from the network as evidence of this identity.
    pub fn local_panel(&self) -> Option<(String, String)> {
        let mut a = self.access.lock().ok()?;
        if a.waiting.is_some() {
            return None;
        }
        let key = a.share.issue().ok()?;
        let id = a.share.request(
            Pair {
                key,
                device: "Winc DSH".into(),
            },
            Instant::now(),
        )?;
        let credentials = a.share.decide(&id, true)?;
        a.devices.insert(id.clone(), watch::channel(()).0);
        Some((id, credentials.token))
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
        a.readers.remove(id);
    }
    pub fn close(&self) {
        let mut a = self.access.lock().unwrap();
        a.share.pairing = None;
        a.share.pending = None;
        a.waiting = None;
        a.share.devices.clear();
        a.devices.clear();
        a.readers.clear();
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
            .route("/v1/images/{id}", get(image))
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
async fn image(
    State(b): State<Bridge>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Result<Response, StatusCode> {
    use axum::response::IntoResponse;
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    if headers.contains_key(header::ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let (reader, mut revoked) = {
        let a = b.access.lock().unwrap();
        let device = a
            .share
            .authenticate(token)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let reader = a
            .readers
            .get(device)
            .and_then(std::sync::Weak::upgrade)
            .ok_or(StatusCode::NOT_FOUND)?;
        (
            reader,
            a.devices
                .get(device)
                .ok_or(StatusCode::UNAUTHORIZED)?
                .subscribe(),
        )
    };
    let edge = match query.as_deref() {
        None | Some("size=480") => 480,
        Some("size=1600") => 1600,
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let permit = LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let work = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        reader.image(&id, edge)
    });
    let bytes = tokio::select! {biased;
        _=revoked.changed()=>return Err(StatusCode::UNAUTHORIZED),
        result=work=>result.ok().flatten().ok_or(StatusCode::NOT_FOUND)?,
    };
    let mut chunks = bytes.into_iter();
    let stream = futures_util::stream::poll_fn(move |_| {
        if revoked.has_changed().is_err() {
            return std::task::Poll::Ready(None);
        }
        let chunk = chunks.by_ref().take(16384).collect::<Vec<_>>();
        std::task::Poll::Ready((!chunk.is_empty()).then_some(Ok::<_, std::io::Error>(chunk)))
    });
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        axum::body::Body::from_stream(stream),
    )
        .into_response())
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
    let repo = b
        .access
        .lock()
        .unwrap()
        .repo
        .clone()
        .map(|open| Lease(open(&id)));
    if let Some(repo) = &repo {
        let mut a = b.access.lock().unwrap();
        if !a.share.active(&id) {
            return None;
        }
        a.readers.insert(id.clone(), Arc::downgrade(&repo.0));
    }
    let (results, mut replies) = mpsc::channel(2);
    let mut reading = false;
    loop {
        let frame = tokio::select! {
            result=replies.recv()=>{reading=false;result?},
            event=live.recv()=>event.ok()?,
            request=read(&mut ws)=>{
                let request=request?;
                if matches!(request,Request::GitStatus|Request::GitLog{..}|Request::Diff{..}) &&
                    let Some(repo)=&repo {
                    if reading{
                        send(&mut ws,Frame::Error{code:"git_busy".into()}).await?;
                        continue
                    }
                    reading=true;
                    let reader=repo.0.clone();
                    let results=results.clone();
                    tokio::task::spawn_blocking(move||{
                        let _=results.blocking_send(reader.read(request));
                    });
                    continue
                }
                let (tx,rx)=oneshot::channel();
                b.enqueue(&id,request,Answer::Request(tx))?;
                rx.await.ok()?
            }
        };
        send(&mut ws, frame).await?;
    }
}
