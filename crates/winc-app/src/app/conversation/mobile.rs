use super::*;
mod repository;
use winc_bridge::{
    desktop::{Desktop, Service},
    session::Action,
};
use winc_protocol::{Message, Role, Source, State};

#[derive(Clone)]
pub(crate) enum Item {
    Menu,
    Start(String, std::path::PathBuf, bool),
    Copy,
    Decide(String, bool),
    Revoke(String),
    Close,
}
pub(super) struct Sharing {
    pub(super) service: Desktop,
    id: String,
    devices: BTreeMap<String, String>,
    status: Service,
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
    fn mobile_menu(&mut self) {
        let menu = &mut self.controls.menu;
        menu.clear();
        self.controls.page = 0;
        let mut add = |label: String, item| menu.push((label, Choice::Mobile(item)));
        if let Some(m) = &self.mobile {
            add("关闭共享并撤销全部设备".into(), Item::Close);
            if let Service::Ready(host) = m.service.status() {
                if let Some((id, name)) = m.service.bridge.pending() {
                    add(format!("确认配对 · {name}"), Item::Decide(id.clone(), true));
                    add("拒绝配对".into(), Item::Decide(id, false));
                } else {
                    add(format!("复制配对信息 · {host}"), Item::Copy);
                }
                for (id, name) in &m.devices {
                    add(format!("撤销 · {name}"), Item::Revoke(id.clone()));
                }
            } else {
                add("正在检查 Tailscale Serve…".into(), Item::Menu)
            }
        } else if let (Some(id), Some(root)) = (&self.session, &self.workspace) {
            if self.busy || self.failed || self.controls.readonly || &self.cwd != root {
                self.status = "请在工作区打开空闲的在线会话".into();
                return;
            }
            add(format!("工作区 · {}", root.display()), Item::Menu);
            add("消息和 Git 历史可能包含敏感信息".into(), Item::Menu);
            add("请先确认 Tailscale ACL 仅允许可信设备".into(), Item::Menu);
            add(
                "开启只读共享".into(),
                Item::Start(id.clone(), root.clone(), false),
            );
            add(
                "允许发送与停止 · Agent 可执行命令和改文件".into(),
                Item::Start(id.clone(), root.clone(), true),
            );
        } else {
            self.status = "请先连接工作区的 Agent".into()
        }
    }
}
impl App {
    pub(super) fn mobile_choice(&mut self, item: Item) {
        self.sync_agent_workspace();
        let c = &mut self.conversation;
        match item {
            Item::Menu => {}
            Item::Start(id, root, control) => {
                if c.mobile.is_some()
                    || c.session.as_ref() != Some(&id)
                    || c.workspace.as_ref() != Some(&root)
                    || root != c.cwd
                    || c.busy
                    || c.failed
                    || c.controls.readonly
                {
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
                let Some(mut service) = Desktop::start(id.clone(), name, move || {
                    let _ = proxy.send_event(UserEvent::Mobile);
                }) else {
                    c.status = "无法启动共享".into();
                    return;
                };
                service.session.allow_control(control);
                let shell = self.format.formatter.shell().clone();
                let program = self.config.git_path.clone();
                service.bridge.repository(move |_| {
                    repository::configured(root.clone(), shell.clone(), program.clone())
                });
                c.mobile = Some(Sharing {
                    service,
                    id,
                    devices: Default::default(),
                    status: Service::Checking,
                });
            }
            Item::Close => {
                c.mobile = None;
                c.status = "已关闭手机共享".into();
                return;
            }
            Item::Copy => {
                if let Some(m) = &c.mobile
                    && let Service::Ready(host) = m.service.status()
                    && let Ok(key) = m.service.bridge.issue()
                {
                    c.status = "配对信息已复制 · 两分钟有效".into();
                    self.set_clipboard(format!("{host}#{key}"), false);
                }
                return;
            }
            Item::Decide(id, allow) => {
                if let Some(m) = &mut c.mobile
                    && let Some((pending, name)) = m.service.bridge.pending()
                    && id == pending
                {
                    m.service.bridge.decide(&id, allow);
                    if allow {
                        m.devices.insert(id, name);
                    }
                }
            }
            Item::Revoke(id) => {
                if let Some(m) = &mut c.mobile {
                    m.service.bridge.revoke(&id);
                    m.devices.remove(&id);
                }
            }
        }
        c.mobile_menu()
    }
    pub(in crate::app) fn poll_mobile(&mut self) {
        self.sync_agent_workspace();
        let c = &mut self.conversation;
        let Some(mut m) = c.mobile.take() else { return };
        if c.session.as_ref() != Some(&m.id) || c.workspace.as_ref() != Some(&c.cwd) {
            return;
        }
        let status = m.service.status();
        if status == Service::Unavailable {
            c.status = "共享关闭 · 请检查 Tailscale Serve、Funnel 和证书".into();
            c.controls.menu.clear();
        } else {
            let refresh = status != m.status || m.service.bridge.pending().is_some();
            m.status = status;
            let mut cancelled = Vec::new();
            m.service.drain(|action| match action {
                Action::Send(text) => c.submit_blocks(vec![text.into()], text, true),
                Action::Cancel => {
                    cancelled.extend(c.pending.values().map(|p| p.row));
                    c.stop();
                    c.stopping
                }
            });
            c.mobile = Some(m);
            for row in cancelled {
                c.mobile_permission(row, false);
            }
            if refresh
                && matches!(c.controls.popup.first(), Some((_, Choice::Mobile(Item::Close))))
            {
                c.mobile_menu();
                c.controls.refresh_menu = true;
                self.refresh_agent_menu();
            }
        }
        self.request_redraw();
    }
}
