use super::*;
use crate::app::lifecycle::alert::AlertButton;
use winc_config::{create_debug_configs, debug_configs_path, load_debug_configs};
use winc_core::Lines;
use winc_editor::shell::LspPlace;
use winc_i18n::t;

/// The state file may be shared with diagnostics. Never store environment
/// values or commands in plaintext, and bind trust to the adapter binary path.
pub(crate) fn fingerprint(config: &DebugConfig, program: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(program.as_os_str().as_encoded_bytes());
    digest.update([0]);
    digest.update(config.approval().as_bytes());
    format!("dap-v1:{:x}", digest.finalize())
}

pub(super) struct Approval {
    root: PathBuf,
    config: DebugConfig,
    program: PathBuf,
}
pub(super) enum Ready {
    Edit(PathBuf),
    Configs(Vec<DebugConfig>, usize, Box<Approval>, Vec<String>),
    List(Vec<DebugConfig>, Vec<String>),
    Client(Client),
}
impl DebugState {
    pub(super) fn allows_terminal(&self) -> bool {
        self.config.as_ref().is_some_and(|c| {
            c.request == DebugRequest::Launch
                && c.console == winc_config::DebugConsole::IntegratedTerminal
        }) && matches!(LspPlace::of(&self.root), LspPlace::Local)
    }
}
fn launch_codelldb(program: &Path, root: &Path) -> Result<winc_dap::Launch, String> {
    use std::net::TcpListener;
    use std::process::Command;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(program);
    cmd.args(["--connect", &port.to_string()]).current_dir(root);
    let mut spawned = winc_lsp::wire::spawn(&mut cmd).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if let Ok(Some(exit)) = spawned.control.try_wait() {
                    return Err(format!("CodeLLDB exited before connecting: {}", exit.text));
                }
                if Instant::now() >= deadline {
                    spawned.control.kill();
                    let _ = spawned.control.wait();
                    return Err("Timed out waiting for CodeLLDB to connect".into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                spawned.control.kill();
                let _ = spawned.control.wait();
                return Err(e.to_string());
            }
        }
    };
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    let writer = stream.try_clone().map_err(|e| e.to_string())?;
    Ok(winc_dap::Launch::Spawned(winc_dap::Spawned {
        stdin: Box::new(writer),
        stdout: Box::new(stream),
        stderr: spawned.stderr,
        control: spawned.control,
    }))
}

impl App {
    pub(crate) fn debug_terminal_result(&self, seq: u32, result: Result<Json, String>) {
        if let Some(c) = &self.native_debug.client {
            c.respond(seq, "runInTerminal", result);
        }
    }

    pub(crate) fn debug_command(&mut self, cmd: &str) {
        match cmd {
            "toggle" => {
                if let Some(doc) = self.editor.active() {
                    self.toggle_debug_breakpoint(doc.text().line_of(doc.selection.head));
                }
            }
            "start" if self.native_debug.phase == Phase::Paused => self.native_debug.control("continue"),
            "start" if self.native_debug.phase == Phase::Idle => self.start_debug(),
            "stop" | "restart" => {
                if self.native_debug.client.is_some() {
                    self.native_debug.stop(cmd == "restart");
                } else {
                    self.native_debug.worker = None;
                    self.native_debug.approval = None;
                    self.native_debug.phase = Phase::Idle;
                    if cmd == "restart" {
                        self.start_debug();
                    }
                }
            }
            "panel" | "console" => {
                use layout::*;
                if cmd == "console" {
                    match self.native_debug.layout.select(DebugView::Console) {
                        Some(DebugDock::BottomPanel) => self.show_debug_panel(),
                        Some(side) => self.show_debug_sidebar(side == DebugDock::RightSidebar),
                        None => {
                            self.native_debug.layout.place(
                                DebugView::Console,
                                Placement::Split(DebugDock::BottomPanel),
                            );
                            self.show_debug_panel();
                        }
                    }
                    self.debug_edit(Input::Repl, "");
                    self.remember_debug();
                } else {
                    self.show_debug_panel();
                    if !self.native_debug.layout.left.is_empty() {
                        self.show_debug_sidebar(false);
                    }
                    if !self.native_debug.layout.right.is_empty() {
                        self.show_debug_sidebar(true);
                    }
                }
            }
            "config" => self.load_debug(true),
            _ => self.native_debug.control(cmd),
        }
        self.request_redraw();
    }
    pub(super) fn start_debug(&mut self) {
        self.show_debug_panel();
        if !self.native_debug.layout.left.is_empty() {
            self.show_debug_sidebar(false);
        }
        if !self.native_debug.layout.right.is_empty() {
            self.show_debug_sidebar(true);
        }
        self.load_debug(false);
    }
    fn debug_worker(&mut self, job: impl FnOnce() -> Result<Ready, String> + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.native_debug.worker = Some(rx);
        let proxy = self.link.proxy.clone();
        winc_editor::background::spawn_blocking(move || {
            let _ = tx.send(job());
            if let Some(proxy) = proxy {
                let _ = proxy.send_event(UserEvent::Dap);
            }
        });
    }
    fn load_debug(&mut self, edit: bool) {
        self.prepare_debug(edit, false);
    }
    pub(super) fn list_debug_configs(&mut self) {
        self.prepare_debug(false, true);
    }
    fn prepare_debug(&mut self, edit: bool, list: bool) {
        let Some(root) = self.editor.root().map(Path::to_owned) else {
            self.native_debug.log(winc_i18n::t!("debug-open-project"));
            return;
        };
        if self.native_debug.phase == Phase::Launching {
            return;
        }
        let file = self.editor.active().and_then(|doc| doc.path.clone());
        let selected = self.native_debug.selected;
        let adapter = self.config.lldb_dap_path.clone();
        let codelldb = self.config.codelldb_path.clone();
        if !edit && !list {
            self.native_debug.phase = Phase::Launching;
        }
        self.native_debug.root = root.clone();
        self.debug_worker(move || {
            let (configs, errors) = load_debug_configs(&root);
            let errors: Vec<_> = errors
                .into_iter()
                .map(|p| format!("{}:{}: {}", p.path.display(), p.line, p.message))
                .collect();
            if list {
                return Ok(Ready::List(configs, errors));
            }
            if edit || (configs.is_empty() && errors.is_empty()) {
                create_debug_configs(&root).map_err(|e| e.to_string())?;
                return Ok(Ready::Edit(debug_configs_path(&root)));
            }
            if configs.is_empty() {
                return Err(errors.join("\n"));
            }
            let index = if selected < configs.len() {
                selected
            } else {
                0
            };
            let cfg = configs[index].expand(&root, file.as_deref())?;
            let place = LspPlace::of(&root);
            if !matches!(place, LspPlace::Local)
                && cfg.console == winc_config::DebugConsole::IntegratedTerminal
            {
                return Err(winc_i18n::t!("debug-remote-console").into());
            }
            let program = if cfg.adapter_type == "codelldb" {
                if !matches!(place, LspPlace::Local) {
                    return Err("CodeLLDB currently supports local workspaces only".into());
                }
                winc_config::find_codelldb(codelldb.as_deref())
                    .ok_or_else(|| "CodeLLDB adapter not found (set debug.codelldbPath)".to_owned())?
            } else {
                place
                    .debug_adapter(adapter.as_deref())
                    .map_err(|e| e.to_string())?
            };
            Ok(Ready::Configs(
                configs,
                index,
                Box::new(Approval {
                    root,
                    config: cfg,
                    program,
                }),
                errors,
            ))
        });
    }
    pub(super) fn poll_debug_launch(&mut self) {
        let Some(rx) = &self.native_debug.worker else { return };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(winc_i18n::t!("debug-worker-exit").into()),
        };
        self.native_debug.worker = None;
        if self.editor.root() != Some(self.native_debug.root.as_path()) {
            if self.native_debug.client.is_none() {
                self.native_debug.phase = Phase::Idle;
            }
            return;
        }
        match result {
            Err(e) => {
                self.native_debug.log(e);
                if self.native_debug.client.is_none() {
                    self.native_debug.phase = Phase::Idle;
                }
            }
            Ok(Ready::Edit(path)) => {
                if self.native_debug.client.is_none() {
                    self.native_debug.phase = Phase::Idle;
                }
                self.open_path(&path);
            }
            Ok(Ready::Client(client)) => {
                self.native_debug.session_id += 1;
                self.native_debug.capabilities = None;
                self.native_debug.inspect = Default::default();
                let adapter_id = if self
                    .native_debug
                    .config
                    .as_ref()
                    .is_some_and(|c| c.adapter_type == "codelldb")
                {
                    "lldb"
                } else {
                    "lldb-dap"
                };
                self.native_debug.pending.insert(
                    client.initialize_for(adapter_id, cfg!(unix) && self.native_debug.allows_terminal()),
                    Query::Init,
                );
                self.native_debug.client = Some(client);
            }
            Ok(Ready::List(configs, errors)) => {
                self.native_debug.configs = configs;
                for e in errors {
                    self.native_debug.log(e);
                }
                let mut menu: Vec<_> = self
                    .native_debug
                    .configs
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let label = if self.native_debug.client.is_some() {
                            t!("debug-switch-session", name = c.name.clone()).to_string()
                        } else {
                            c.name.clone()
                        };
                        (label, Action::Config(i))
                    })
                    .collect();
                menu.push(("debug.json".into(), Action::Cmd("config")));
                self.native_debug.menu = Some(DebugMenu::new(self.mouse(), menu));
            }
            Ok(Ready::Configs(configs, index, approval, errors)) => {
                let approval = *approval;
                for e in errors {
                    self.native_debug.log(e);
                }
                self.native_debug.configs = configs;
                self.native_debug.selected = index;
                if approval.config.request == DebugRequest::Attach
                    && approval.config.pid.is_none()
                    && approval.config.program.is_none()
                {
                    if matches!(LspPlace::of(&approval.root), LspPlace::Local) {
                        self.native_debug.approval = Some(approval);
                        self.pick_debug_process();
                    } else {
                        self.native_debug.phase = Phase::Idle;
                        self.native_debug.log(winc_i18n::t!("debug-remote-target"));
                    }
                } else {
                    self.check_debug_trust(approval);
                }
            }
        }
    }
    pub(crate) fn debug_pid(&mut self, pid: Option<u32>) {
        let Some(mut approval) = self.native_debug.approval.take() else {
            return;
        };
        if pid.is_none() || self.editor.root() != Some(approval.root.as_path()) {
            self.native_debug.phase = Phase::Idle;
            return;
        }
        approval.config.pid = pid;
        self.check_debug_trust(approval);
    }
    fn check_debug_trust(&mut self, approval: Approval) {
        let cfg = &approval.config;
        let trusted = cfg.request != DebugRequest::Attach
            && self.state.command_approved(
                &cfg.approval_key(&approval.root),
                &fingerprint(cfg, &approval.program),
            );
        let title = t!("terminal-run-confirm", name = cfg.name.clone());
        let mut args = cfg.arguments();
        if let Json::Object(ref mut map) = args {
            map.remove("env");
        }
        let keys = cfg
            .env
            .iter()
            .map(|p| p.0.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let detail = format!(
            "{}\n{} {}\n{}\nenv: {}",
            approval.root.display(),
            approval.program.display(),
            cfg.request.as_str(),
            args.write(2),
            keys
        );
        self.native_debug.approval = Some(approval);
        if trusted {
            self.debug_approved(true);
        } else if !self.show_alert(
            &title,
            &detail,
            vec![
                AlertButton::new(t!("terminal-run-confirm-action")),
                AlertButton::cancel(t!("common-cancel")),
            ],
            None,
            |i, _| Some(UserEvent::NativeDebugApproved(i == 0)),
        ) {
            self.debug_approved(false);
        }
    }
    pub(crate) fn debug_approved(&mut self, ok: bool) {
        let Some(a) = self.native_debug.approval.take() else {
            return;
        };
        if !ok || self.editor.root() != Some(a.root.as_path()) {
            self.native_debug.phase = Phase::Idle;
            return;
        }
        let key = a.config.approval_key(&a.root);
        let fingerprint = fingerprint(&a.config, &a.program);
        if a.config.request != DebugRequest::Attach {
            self.update_state(move |s| s.approve_command_only(&key, &fingerprint));
        }
        let is_codelldb = a.config.adapter_type == "codelldb";
        self.native_debug.adapter = a.program.clone();
        self.native_debug.select_watches(&a.config.name);
        self.native_debug.config = Some(a.config);
        let shell = self.format.formatter.shell().clone();
        let wake = self.link.proxy.clone();
        self.debug_worker(move || {
            let launch = if is_codelldb {
                launch_codelldb(&a.program, &a.root)?
            } else {
                shell
                    .lsp_launch(&a.root, &a.program, &[], &[])
                    .map_err(|e| e.to_string())?
            };
            let client = Client::start(launch, move || {
                if let Some(p) = &wake {
                    let _ = p.send_event(UserEvent::Dap);
                }
            })
            .map_err(|e| e.to_string())?;
            Ok(Ready::Client(client))
        });
    }
}

impl App {
    /// Keep restored layout preferences, but never carry a live session,
    /// expressions or pending approval across workspace boundaries.
    pub(in crate::app) fn reset_debug_session(&mut self) {
        self.native_debug.stop(false);
        self.stop_debug_terminal();
        self.native_debug = DebugState {
            layout: std::mem::take(&mut self.native_debug.layout),
            mcp: self.native_debug.mcp.take(),
            session_id: self.native_debug.session_id.wrapping_add(1),
            ..Default::default()
        };
    }
}
