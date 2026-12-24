//! Desktop lifecycle. Never change the user's Serve, Funnel or ACL configuration.
use super::{
    session::{Action, Session},
    transport::{Bridge, Command},
};
use serde_json::Value;
use std::{
    process::Command as Process,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

const PANEL_ADDR: &str = "127.0.0.1:47881";

/// The PDE launcher opts into its local DSH Go adapter. Sharing still
/// requires opening the phone panel or restoring an approved workspace.
pub fn local_panel_enabled() -> bool {
    cfg!(windows) && std::env::var("WINC_MOBILE_LOCAL").as_deref() == Ok("1")
}

const BACKEND: &str = "http://127.0.0.1:47882";

fn host(config: &Value) -> Option<String> {
    if config.get("AllowFunnel").is_some_and(|f| {
        !f.as_object()
            .is_some_and(|o| o.values().all(|x| x == false))
    }) {
        return None;
    }
    if config.get("TCP")?.get("443")?.get("HTTPS")? != true {
        return None;
    }
    for (name, web) in config.get("Web")?.as_object()? {
        let Some(dns) = name.strip_suffix(":443") else {
            continue;
        };
        if dns.ends_with(".ts.net")
            && dns
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
            && web
                .pointer("/Handlers/~1/Proxy")
                .and_then(Value::as_str)
                .is_some_and(|v| v.trim_end_matches('/') == BACKEND)
        {
            return Some(dns.into());
        }
    }
    None
}
fn command(program: &str) -> Option<Process> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let path = match program {
            "tailscale" => std::path::PathBuf::from(std::env::var_os("ProgramFiles")?)
                .join("Tailscale/tailscale.exe"),
            _ => {
                std::path::PathBuf::from(std::env::var_os("SystemRoot")?).join("System32/curl.exe")
            }
        };
        let mut cmd = Process::new(path);
        cmd.creation_flags(0x08000000);
        Some(cmd)
    }
    #[cfg(not(windows))]
    {
        Some(Process::new(program))
    }
}
fn configured() -> Option<String> {
    let output = command("tailscale")?
        .args(["serve", "status", "--json"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    host(&serde_json::from_slice(&output.stdout).ok()?)
}
fn probe(host: &str, epoch: &str) -> bool {
    let Some(mut curl) = command("curl") else {
        return false;
    };
    curl.args([
        "-q",
        "--noproxy",
        "*",
        "--max-time",
        "8",
        "--http1.1",
        "--silent",
        "--output",
        if cfg!(windows) { "NUL" } else { "/dev/null" },
        "--write-out",
        "%{http_code}",
        "-H",
        "Connection: Upgrade",
        "-H",
        "Upgrade: websocket",
        "-H",
        "Sec-WebSocket-Version: 13",
        "-H",
        "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==",
        "-H",
        &format!("X-Winc-Probe: {epoch}"),
        &format!("https://{host}/v1/probe"),
    ])
    .output()
    .is_ok_and(|o| o.stdout == b"101")
}

#[derive(Clone, PartialEq)]
pub enum Service {
    Checking,
    Ready(String),
    Unavailable,
}
pub struct Desktop {
    pub bridge: Bridge,
    pub session: Session,
    rx: mpsc::Receiver<Command>,
    timer: mpsc::Sender<()>,
    state: Arc<Mutex<Service>>,
    shutdown: Option<oneshot::Sender<()>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
impl Desktop {
    pub fn start(
        id: String,
        workspace: String,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Option<Self> {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let notify = wake.clone();
        let (bridge, _, rx) = Bridge::open(move || notify()).ok()?;
        let session = Session::new(bridge.epoch(), id, workspace);
        let state = Arc::new(Mutex::new(Service::Checking));
        let (tx, stop) = oneshot::channel();
        let (timer, mut ticks) = mpsc::channel(1);
        let status = state.clone();
        let server = bridge.clone();
        let notify = wake.clone();
        std::thread::Builder::new()
            .name("mobile-bridge".into())
            .spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    rt.block_on(async {
                        let local = local_panel_enabled();
                        let addr = if local { PANEL_ADDR } else { "127.0.0.1:47882" };
                        let Ok(listener) = tokio::net::TcpListener::bind(addr).await
                        else {
                            return;
                        };
                        let epoch = server.epoch();
                        let check = async {
                            if local {
                                *status.lock().unwrap() = Service::Ready(format!("http://{addr}"));
                                notify();
                                return std::future::pending::<()>().await;
                            }
                            let Ok(Some(dns)) = tokio::task::spawn_blocking(move || {
                                let dns = configured()?;
                                probe(&dns, &epoch).then_some(dns)
                            })
                            .await
                            else {
                                return;
                            };
                            *status.lock().unwrap() = Service::Ready(format!("https://{dns}"));
                            notify();
                            loop {
                                tokio::time::sleep(Duration::from_secs(10)).await;
                                if tokio::task::spawn_blocking(configured)
                                    .await
                                    .ok()
                                    .flatten()
                                    .as_ref()
                                    != Some(&dns)
                                {
                                    break;
                                }
                            }
                        };
                        let flush = async {
                            while ticks.recv().await.is_some() {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                notify();
                            }
                        };
                        tokio::select! {_=stop=>{},_=server.clone().serve(listener)=>{},_=check=>{},_=flush=>{}}
                    });
                }
                server.close();
                *status.lock().unwrap() = Service::Unavailable;
                notify();
            })
            .ok()?;
        Some(Self {
            bridge,
            session,
            rx,
            timer,
            state,
            shutdown: Some(tx),
            wake,
        })
    }
    pub fn wake_pending(&self) {
        (self.wake)()
    }
    pub fn local_panel_ready(&self) -> bool {
        matches!(self.status(), Service::Ready(url) if url.strip_prefix("http://") == Some(PANEL_ADDR))
    }
    pub fn status(&self) -> Service {
        self.state.lock().unwrap().clone()
    }
    pub fn delta(&mut self, row: usize, text: &str) {
        if self.session.buffer(row, text) {
            let _ = self.timer.try_send(());
        }
    }
    pub fn drain(&mut self, mut dispatch: impl FnMut(Action<'_>) -> bool) {
        self.session.flush();
        for _ in 0..16 {
            let Ok(cmd) = self.rx.try_recv() else { return };
            self.bridge.process(cmd, &mut self.session, &mut dispatch);
        }
        if !self.rx.is_empty() {
            (self.wake)()
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.bridge.close();
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}
#[test]
fn reject_public_or_wrong_backend() {
    let mut config = serde_json::json!({"TCP":{"443":{"HTTPS":true}},"Web":{"pc.example.ts.net:443":{"Handlers":{"/":{"Proxy":BACKEND}}}}});
    assert_eq!(host(&config).as_deref(), Some("pc.example.ts.net"));
    config["AllowFunnel"] = serde_json::json!({"pc.example.ts.net:443":true});
    assert_eq!(host(&config), None);
    config["AllowFunnel"] = serde_json::json!({});
    config["Web"]["pc.example.ts.net:443"]["Handlers"]["/"]["Proxy"] =
        "http://127.0.0.1:47881".into();
    assert_eq!(host(&config), None);
}
