use super::*;
mod repository;
use winc_bridge::{
    desktop::{Desktop, Service},
    session::Action,
};
use winc_protocol::{Message, Role, Source, State};

#[cfg(windows)]
#[test]
fn dsh_panel_and_restore_follow_launcher_opt_in() {
    // Isolate the environment and never open a real user profile or network service.
    const CHILD: &str = "WINC_DSH_TEST_CHILD";
    if let Some(expected) = std::env::var_os(CHILD) {
        let enabled = expected == "1";
        let root = PathBuf::from(std::env::var_os("PDE_ROOT").unwrap());
        let mut app = App::for_test(winc_editor::Editor::default(), winc_config::Config::default());
        let phone = App::agent_phone(cpui_render::Rect::new(0., 0., 500., 40.));
        assert_eq!(phone.w > 0., enabled);
        app.open_path(&root.join("other"));
        assert!(app.saved_dsh_roots().is_none());
        app.open_path(&root.join("project"));
        let expected = enabled.then(|| vec![root.join("project"), root.join("extra")]);
        assert_eq!(app.saved_dsh_roots(), expected);
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for dir in ["project", "extra", "other", "Apps/Tailscale/private"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(
        root.join("Apps/Tailscale/private/auto-dsh.txt"),
        format!("{}\n{}\n", root.join("project").display(), root.join("extra").display()),
    ).unwrap();
    for mode in ["0", "1"] {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "app::conversation::mobile::dsh_panel_and_restore_follow_launcher_opt_in"])
            .env(CHILD, mode)
            .env("WINC_MOBILE_LOCAL", mode)
            .env("PDE_ROOT", root)
            .status().unwrap();
        assert!(status.success());
    }
}

fn excerpt(value: &str) -> String {
    let mut chars = value.chars();
    let mut text: String = chars.by_ref().take(2000).collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
const WAITING: u8 = 0;
const ONLINE: u8 = 1;
const CLOSED: u8 = 2;

pub(super) struct Sharing {
    pub(super) service: Desktop,
    id: String,
    state: Arc<AtomicU8>,
    notify: Arc<dyn Fn() + Send + Sync>,
    roots: Vec<PathBuf>,
    automatic: bool,
    launch_panel: bool,
    panel: Option<(String, std::process::Child)>,
}

#[test]
#[ignore = "run winc-bridge/build.ps1 with -Mobile to supply the isolated ACP fixture"]
fn panel_draft_and_permission() {
    use std::time::{Duration, Instant};
    fn receive_until(c: &mut Conversation, done: impl Fn(&Conversation) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done(c) {
            assert!(Instant::now() < deadline, "ACP fixture deadline exceeded");
            for event in c.client.as_ref().unwrap().drain() {
                c.receive(event);
                assert!(!c.failed, "ACP fixture failed");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let mut cmd = std::process::Command::new(std::env::var_os("WINC_PANEL_FIXTURE").unwrap());
    cmd.args(["--fixture", "--permissions"]);
    let mut c = Conversation::default();
    c.client = Some(AsyncClient::start(cmd, temp.path().into(), || {}));
    receive_until(&mut c, |c| c.session.is_some());
    c.input.set_text("电脑草稿保留");
    c.input.set_caret("电脑".len(), false);
    c.input.set_caret("电脑草稿".len(), true);
    c.chips.push(Chip {
        path: temp.path().join("local-only"),
        range: Some(1..3),
        lines: None,
        snippet: None,
        png: None,
    });
    c.extra.push("desktop only".into());
    let text = "检查失败用例";
    assert!(c.submit_blocks(vec![text.into()], text, true));
    assert!(!c.submit_blocks(vec!["second".into()], "second", true));
    assert!(c.busy && !c.stopping);
    receive_until(&mut c, |c| c.pending.contains_key("70"));
    assert_eq!(c.messages[0], (true, format!("手机 · {text}")));
    assert_eq!(c.messages[1], (false, "正在检查".into()));
    c.choose("70", 0);
    receive_until(&mut c, |c| c.pending.contains_key("71"));
    c.stop();
    assert!(c.busy && c.stopping && c.pending.is_empty());
    receive_until(&mut c, |c| !c.busy);
    assert_eq!(c.status, "cancelled");
    assert_eq!(c.input.text(), "电脑草稿保留");
    assert_eq!(c.input.selected_text(), "草稿");
    assert_eq!(c.chips[0].range, Some(1..3));
    assert_eq!(c.extra, ["desktop only"]);
}
impl Sharing {
    fn show_panel(&mut self, cwd: &std::path::Path) -> Option<()> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        if !self.service.local_panel_ready() {
            return None;
        }
        if let Some((id, mut child)) = self.panel.take() {
            if matches!(child.try_wait(), Ok(None))
                && child
                    .stdin
                    .as_mut()
                    .is_some_and(|p| writeln!(p, "show").is_ok())
            {
                self.panel = Some((id, child));
                return Some(());
            }
            self.service.bridge.revoke(&id);
        }
        let root = std::path::PathBuf::from(std::env::var_os("PDE_ROOT")?);
        let mut cmd = Command::new(root.join("Apps/Node/runtime/windows-x64/node.exe"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .arg(root.join("SourceCode/WincDshBridge/native.mjs"))
            .arg(cwd)
            .current_dir(root.join("SourceCode/WincDshBridge"))
            .env(
                "WINC_PANEL_V2",
                if self.service.session.panel.is_some() {
                    "1"
                } else {
                    "0"
                },
            )
            .env("WINC_DSH_AUTO", if self.automatic { "1" } else { "0" })
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (id, token) = self.service.bridge.local_panel()?;
        if !child
            .stdin
            .as_mut()
            .is_some_and(|p| writeln!(p, "{token}").is_ok())
        {
            self.service.bridge.revoke(&id);
            return None;
        }
        let output = child.stdout.take()?;
        let state = Arc::new(AtomicU8::new(WAITING));
        self.state = state.clone();
        let wake = self.notify.clone();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let value = match line.as_str() {
                    "dsh:online" => ONLINE,
                    "dsh:waiting" => WAITING,
                    _ => continue,
                };
                if state.swap(value, Ordering::AcqRel) != value {
                    wake();
                }
            }
            state.store(CLOSED, Ordering::Release);
            wake();
        });
        self.panel = Some((id, child));
        Some(())
    }
}
impl Conversation {
    pub(super) fn submit_blocks(&mut self, blocks: Vec<String>, text: &str, mobile: bool) -> bool {
        if self.busy
            || self.stopping
            || self.controls.pending.is_some()
            || !self.queue.is_empty()
            || !self.pending.is_empty()
            || self.steering.is_some()
            || self.failed
            || self.controls.readonly
            || self.session.is_none()
            || text.trim().is_empty()
        {
            return false;
        }
        let Some(client) = &self.client else {
            return false;
        };
        if let Err(e) = client.prompt_blocks(blocks) {
            self.status = e.to_string();
            return false;
        }
        let body = if mobile {
            format!("手机 · {text}")
        } else {
            text.into()
        };
        self.active_reply = None;
        self.turn_start = self.messages.len();
        self.turn_clock = Some(std::time::Instant::now());
        self.activity_time = super::history::now_micros();
        self.mark_knowledge_turn(Vec::new());
        self.archived = false;
        self.followed = None;
        self.transcript.scroll = None;
        self.messages.push((true, body));
        self.busy = true;
        self.streaming = false;
        self.stopping = false;
        self.status = winc_i18n::t!("workspace-agent-generating").into();
        true
    }
    fn with_turn(&mut self, apply: impl FnOnce(&mut winc_bridge::session::Session, &str)) {
        if let Some(m) = &mut self.mobile {
            let session = &mut m.service.session;
            if let Some(turn) = session.current().0.map(str::to_owned) {
                apply(session, &turn)
            }
        }
    }
    pub(super) fn mobile_state(&mut self, state: State) {
        self.with_turn(|s, turn| s.transition(turn, state));
    }
    pub(super) fn mobile_delta(&mut self, row: usize, text: &str) {
        if let Some(m) = &mut self.mobile {
            m.service.delta(row, text);
        }
    }
    pub(super) fn mobile_summary(&mut self, row: usize, role: Role, text: &str) {
        self.with_turn(|s, turn| {
            s.upsert(Message {
                id: format!("{turn}-m{row}"),
                turn: turn.into(),
                role,
                source: Source::Agent,
                text: text.into(),
            })
        });
    }
    pub(super) fn mobile_permission(&mut self, row: usize, waiting: bool) {
        if waiting
            && let Some(p) = self.pending.values().find(|v| v.row == row)
            && let Some(m) = &mut self.mobile
        {
            m.service.session.ask(
                row,
                p.command.chars().take(8192).collect(),
                p.directory.clone(),
                p.once_index.is_some() && p.command.chars().count() <= 8192,
            );
        }
        self.mobile_summary(
            row,
            Role::Permission,
            if waiting {
                "请在电脑确认"
            } else {
                "电脑已处理"
            },
        );
        if self.busy && !self.stopping {
            self.mobile_state(if self.pending.is_empty() {
                State::Running
            } else {
                State::WaitingPermission
            });
        }
    }
    fn panel_catalog(roots: &[PathBuf]) -> winc_protocol::Frame {
        let mut entries = Vec::new();
        let mut remaining = 512000usize;
        for path in roots {
            let mut view = Conversation::default();
            view.cwd = path.clone();
            for r in view
                .records()
                .into_iter()
                .filter(|r| r.get("archived").and_then(Json::as_bool) != Some(true))
                .take(30)
            {
                let Some(id) = r.get("sessionId").and_then(Json::as_str) else {
                    continue;
                };
                let title = r
                    .get("title")
                    .and_then(Json::as_str)
                    .unwrap_or(id)
                    .chars()
                    .take(100)
                    .collect();
                let mut lines = Vec::new();
                if let Some(rows) = r.get("messages").and_then(Json::as_array) {
                    for row in rows.iter().rev().take(50) {
                        if let Some([u, t]) = row.as_array()
                            && let (Some(user), Some(text)) = (u.as_bool(), t.as_str())
                        {
                            let body = excerpt(text);
                            if body.len() > remaining {
                                break;
                            }
                            remaining -= body.len();
                            lines.push((user, body));
                        }
                    }
                }
                lines.reverse();
                entries.push((id.to_string(), title, path.display().to_string(), lines));
            }
        }
        winc_protocol::Frame::PanelList {
            roots: roots.iter().map(|p| p.display().to_string()).collect(),
            entries,
        }
    }
    fn mobile_library(&self) -> Vec<(String, Vec<(bool, String)>)> {
        self.records()
            .iter()
            .filter_map(|r| {
                if r.get("archived").and_then(Json::as_bool) == Some(true) {
                    return None;
                }
                let title = r.get("title")?.as_str()?.chars().take(60).collect();
                let mut rows: Vec<_> = r
                    .get("messages")?
                    .as_array()?
                    .iter()
                    .rev()
                    .filter_map(|row| {
                        let a = row.as_array()?;
                        if a.len() != 2 {
                            return None;
                        }
                        Some((a.first()?.as_bool()?, excerpt(a.get(1)?.as_str()?)))
                    })
                    .take(20)
                    .collect();
                rows.reverse();
                Some((title, rows))
            })
            .take(20)
            .collect()
    }
    pub(super) fn mobile_connected(&mut self, id: &str) {
        if let Some(m) = &mut self.mobile
            && m.id.is_empty()
            && m.roots.contains(&self.cwd)
        {
            m.id = id.into();
            m.service.session.bind_new(id.into());
            if m.service.session.panel.is_some() {
                m.service.session.panel = Some(Self::panel_catalog(&m.roots));
            }
            m.service.wake_pending();
        } else {
            self.mobile = None;
        }
    }
    pub(crate) fn dsh_online(&self) -> bool {
        self.mobile
            .as_ref()
            .is_some_and(|m| m.state.load(Ordering::Acquire) == ONLINE)
    }
    pub(crate) fn dsh_enabled(&self) -> bool {
        self.mobile
            .as_ref()
            .is_some_and(|m| m.state.load(Ordering::Acquire) != CLOSED)
    }
}
impl App {
    fn saved_dsh_roots(&self) -> Option<Vec<PathBuf>> {
        if !winc_bridge::desktop::local_panel_enabled() {
            return None;
        }
        let path = PathBuf::from(std::env::var_os("PDE_ROOT")?)
            .join("Apps/Tailscale/private/auto-dsh.txt");
        let text = std::fs::read_to_string(path).ok()?;
        let roots: Vec<_> = text.lines().take(16).map(PathBuf::from).collect();
        (roots.first()?.as_path() == self.editor.root()?).then_some(roots)
    }
    pub(in crate::app) fn start_saved_dsh(&mut self) {
        if self.saved_dsh_roots().is_none() {
            return;
        }
        self.start_agent(false);
        self.conversation.restore_dsh = true;
        self.resume_dsh();
    }
    pub(super) fn resume_dsh(&mut self) {
        let c = &self.conversation;
        if !c.restore_dsh || c.busy || c.session.is_none() || c.failed || c.controls.readonly {
            return;
        }
        self.conversation.restore_dsh = false;
        if self.conversation.mobile.is_none()
            && let Some(roots) = self.saved_dsh_roots()
        {
            self.open_dsh_mode(Some(roots));
        }
    }
    pub(in crate::app) fn open_dsh(&mut self) {
        self.conversation.restore_dsh = false;
        self.open_dsh_mode(None);
    }
    fn open_dsh_mode(&mut self, saved: Option<Vec<PathBuf>>) {
        if !winc_bridge::desktop::local_panel_enabled() {
            return;
        }
        self.sync_agent_workspace();
        let mut extra = self.extra_folders();
        extra.extend(self.git.worktrees.iter().map(|w| w.path.clone()));
        if let Some(roots) = &saved {
            extra.retain(|p| roots.contains(p));
            if !roots.contains(&self.conversation.cwd) {
                return;
            }
        }
        let c = &mut self.conversation;
        if let Some(m) = &mut c.mobile {
            if !m.launch_panel && m.show_panel(&c.cwd).is_none() {
                self.flash("无法打开 DSH Go，请检查 PDE 环境");
            }
            return;
        }
        let (Some(id), Some(root)) = (c.session.clone(), c.workspace.clone()) else {
            self.flash("请先连接工作区的 Agent");
            return;
        };
        if c.busy || c.failed || c.controls.readonly {
            self.flash("请在 Agent 会话空闲后开启 DSH Go");
            return;
        }
        if c.cwd != root && !extra.contains(&c.cwd) {
            self.flash("请先在 Winc 中打开当前工作目录");
            return;
        }
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        let name = root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = proxy.send_event(UserEvent::Mobile);
        });
        let wake = notify.clone();
        let Some(mut service) = Desktop::start(id.clone(), name, move || wake()) else {
            c.status = "无法启动共享".into();
            return;
        };
        service.session.allow_control(true);
        let mut roots = vec![root.clone()];
        {
            for path in extra {
                if roots.len() < 16 && path.is_dir() && !roots.contains(&path) {
                    roots.push(path)
                }
            }
            service.session.panel = Some(Conversation::panel_catalog(&roots));
        }
        {
            service.session.library = Some(c.mobile_library());
            for (index, (user, body)) in c
                .messages
                .iter()
                .enumerate()
                .rev()
                .take(50)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                if c.tools.values().any(|t| t.row == index) {
                    continue;
                }
                service.session.upsert(Message {
                    id: format!("prior-{index}"),
                    turn: "prior".into(),
                    source: if *user {
                        Source::Desktop
                    } else {
                        Source::Agent
                    },
                    role: if *user { Role::User } else { Role::Assistant },
                    text: excerpt(body),
                });
            }
        }
        let shell = self.format.formatter.shell().clone();
        let program = self.config.git_path.clone();
        service.bridge.repository(move |_| {
            repository::configured(root.clone(), shell.clone(), program.clone())
        });
        c.mobile = Some(Sharing {
            service,
            id,
            state: Arc::new(AtomicU8::new(WAITING)),
            notify,
            roots,
            automatic: saved.is_some(),
            launch_panel: true,
            panel: None,
        });
    }
    pub(in crate::app) fn poll_mobile(&mut self) {
        self.sync_agent_workspace();
        let c = &mut self.conversation;
        let Some(mut m) = c.mobile.take() else { return };
        if m.state.load(Ordering::Acquire) == CLOSED {
            c.status = "DSH Go 已关闭".into();
            self.request_redraw();
            return;
        }
        if m.id.is_empty() && !c.failed {
            c.mobile = Some(m);
            return;
        }
        if c.session.as_ref() != Some(&m.id) || !m.roots.contains(&c.cwd) {
            return;
        }
        let status = m.service.status();
        if status == Service::Unavailable {
            c.status = "DSH Go 启动失败，请检查其他 Winc 窗口是否已开启远程连接".into();
            c.controls.menu.clear();
        } else {
            if m.launch_panel && matches!(status, Service::Ready(_)) {
                m.launch_panel = false;
                if m.show_panel(&c.cwd).is_none() {
                    self.flash("无法启动 DSH Go，请检查 PDE 环境");
                    return;
                }
            }

            let mut cancelled = Vec::new();
            let mut create = false;
            let mut navigate = None;
            let mut chosen = None;
            m.service.drain(|action| match action {
                Action::Decide(row, allow) => {
                    if chosen.is_some() || c.stopping {
                        return false;
                    }
                    let Some((id, perm)) = c.pending.iter().find(|(_, p)| p.row == row) else {
                        return false;
                    };
                    let index = if allow {
                        let Some(i) = perm.once_index else {
                            return false;
                        };
                        if perm.command.chars().count() > 8192 {
                            return false;
                        }
                        i
                    } else {
                        usize::MAX
                    };
                    chosen = Some((id.clone(), index));
                    true
                }
                Action::Open(dir, target) => {
                    if c.busy
                        || c.failed
                        || c.controls.readonly
                        || c.controls.pending.is_some()
                        || !c.queue.is_empty()
                        || !c.pending.is_empty()
                        || c.steering.is_some()
                        || c.approval.is_some()
                    {
                        return false;
                    }
                    let Some(path) = m
                        .roots
                        .iter()
                        .find(|p| p.display().to_string() == dir && p.is_dir())
                    else {
                        return false;
                    };
                    let mut view = Conversation::default();
                    view.cwd = path.clone();
                    let record = if let Some(id) = target {
                        let Some(r) = view.records().into_iter().find(|r| {
                            r.get("sessionId").and_then(Json::as_str) == Some(id)
                                && r.get("archived").and_then(Json::as_bool) != Some(true)
                        }) else {
                            return false;
                        };
                        if c.cwd == *path && c.matches_record(&r) {
                            return false;
                        }
                        if self.agent_sessions.iter().any(|x| {
                            x.cwd == *path
                                && x.matches_record(&r)
                                && (x.busy
                                    || x.failed
                                    || x.session.is_none()
                                    || !x.pending.is_empty())
                        }) {
                            return false;
                        }
                        Some(r)
                    } else {
                        None
                    };
                    navigate = Some((path.clone(), record));
                    true
                }
                Action::Create => {
                    create = !c.busy
                        && !c.failed
                        && !c.controls.readonly
                        && c.controls.pending.is_none()
                        && c.queue.is_empty()
                        && c.pending.is_empty()
                        && c.steering.is_none()
                        && c.approval.is_none();
                    create
                }
                Action::Send(text) => c.submit_blocks(vec![text.into()], text, true),
                Action::Cancel => {
                    cancelled.extend(c.pending.values().map(|p| p.row));
                    c.stop();
                    c.stopping
                }
            });
            if let Some((id, index)) = chosen {
                c.mobile = Some(m);
                c.choose(&id, index);
                self.request_redraw();
                return;
            }
            if let Some((path, record)) = navigate {
                c.archive();
                let profiles = c.controls.profiles.clone();
                m.id.clear();
                let existing = record.as_ref().and_then(|r| {
                    self.agent_sessions
                        .iter()
                        .position(|x| x.cwd == path && x.matches_record(r))
                });
                if let Some(i) = existing {
                    self.switch_session(i);
                    let c = &mut self.conversation;
                    c.mobile = Some(m);
                    if let Some(id) = c.session.clone() {
                        c.mobile_connected(&id)
                    }
                } else {
                    self.park_conversation(true);
                    let c = &mut self.conversation;
                    c.cwd = path;
                    c.workspace = self.editor.root().map(ToOwned::to_owned);
                    c.controls.profiles = profiles;
                    if let Some(r) = record {
                        c.browse(&r);
                        self.restart_agent(false)
                    } else {
                        self.start_agent(false)
                    }
                    if !self.conversation.failed {
                        self.conversation.mobile = Some(m);
                    }
                }
                self.request_redraw();
                return;
            }
            if create {
                c.archive();
                m.service.session.library = Some(c.mobile_library());
                m.id.clear();
                self.new_parallel();
                if !self.conversation.failed {
                    self.conversation.mobile = Some(m);
                }
                return;
            }
            c.mobile = Some(m);
            for row in cancelled {
                c.mobile_permission(row, false);
            }
        }
        self.request_redraw();
    }
}
