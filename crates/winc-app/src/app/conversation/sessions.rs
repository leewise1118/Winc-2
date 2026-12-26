use super::*;
use winc_keymap::Action;
use winc_i18n::t;

pub(crate) struct Prompt {
    pub(crate) id: usize,
    pub(crate) blocks: Vec<String>,
    pub(crate) images: Vec<(String, Vec<u8>)>,
    pub(super) chips: Vec<Chip>,
    pub(super) extra: Vec<String>,
    pub(super) authorization: Option<knowledge::Authorization>,
}
impl Conversation {
    fn display_prompt(&mut self, prompt: &Prompt) {
        let references = prompt.authorization.as_ref().map(|v| v.references()).unwrap_or_default();
        self.mark_knowledge_turn(references);
        self.active_reply = None;
        let mut body = prompt.blocks[0].clone();
        let mut images = prompt.images.iter();
        for chip in &prompt.chips {
            if super::references::mime(&chip.path).is_some() {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                if let Some((mime, bytes)) = images.next()
                    && let Some(path) = self.store_picture(mime, bytes)
                {
                    body.push_str(&super::pictures::markdown(&path));
                    continue;
                }
                body.push_str("\u{1f4ce} ");
                body.push_str(&chip.path.file_name().unwrap_or_default().to_string_lossy());
            }
        }
        self.messages.push((true, body));
        self.transcript.scroll = None;
        self.streaming = false;
    }
    pub(crate) fn can_steer(&self) -> bool {
        self.steering_supported
            && self.busy
            && !self.stopping
            && !self.failed
            && self.pending.is_empty()
            && self.steering.is_none()
            && !self.controls.readonly
            && self.controls.pending.is_none()
            && self.session.is_some()
    }
    pub(super) fn steer_prompt(&mut self, id: usize) {
        if !self.can_steer() {
            return;
        }
        let Some(p) = self.queue.iter().find(|p| p.id == id) else {
            return;
        };
        let Some(client) = &self.client else { return };
        let blocks = match p.authorized_blocks(&self.cwd) {
            Ok(blocks) => blocks,
            Err(error) => {
                self.steer_failed = Some(id);
                self.status = error;
                return;
            }
        };
        match client.steer(blocks, p.images.clone()) {
            Ok(request) => self.steering = Some((request, id)),
            Err(e) => {
                self.steer_failed = Some(id);
                self.status = e.to_string();
            }
        }
    }
    pub(super) fn finish_steer(&mut self, result: Result<String, String>) {
        let Some((_, id)) = self.steering.take() else {
            return;
        };
        let data = result.as_ref().ok().and_then(|s| Json::parse(s));
        match data
            .as_ref()
            .and_then(|v| v.get("outcome"))
            .and_then(Json::as_str)
        {
            Some("injected" | "startedNewTurn") => {
                if let Some(i) = self.queue.iter().position(|p| p.id == id)
                    && let Some(p) = self.queue.remove(i)
                {
                    self.finish_thought();
                    self.display_prompt(&p);
                    self.activity_time = super::history::now_micros();
                    if !self.busy {
                        self.archive();
                    }
                }
            }
            Some("promptRequired") => {
                self.status = t!("workspace-agent-enqueue").into();
            }
            _ => {
                self.steer_failed = Some(id);
                self.status = result
                    .err()
                    .unwrap_or_else(|| t!("workspace-agent-steer-failed").into());
                return;
            }
        }
        if self.steer_failed == Some(id) {
            self.steer_failed = None;
        }
    }
    pub(super) fn send_next(&mut self) {
        if self.busy
            || self.steering.is_some()
            || self.steer_failed.is_some()
            || !self.pending.is_empty()
            || self.failed
            || self.stopping
            || self.controls.pending.is_some()
            || self.controls.readonly
            || self.session.is_none()
        {
            return;
        }
        let Some(client) = &self.client else { return };
        let Some(prompt) = self.queue.front() else {
            return;
        };
        let blocks = match prompt.authorized_blocks(&self.cwd) {
            Ok(blocks) => blocks,
            Err(error) => {
                self.steer_failed = Some(prompt.id);
                self.status = error;
                return;
            }
        };
        match client.prompt_with_images(blocks, prompt.images.clone()) {
            Ok(_) => {
                let prompt = self.queue.pop_front().unwrap();
                self.activity_time = super::history::now_micros();
                self.archived = false;
                self.turn_start = self.messages.len();
                self.display_prompt(&prompt);
                if let Some(m) = &mut self.mobile {
                    m.service.session.start(&prompt.blocks[0], winc_protocol::Source::Desktop);
                }
                self.turn_clock = Some(std::time::Instant::now());
                self.busy = true;
                self.followed = None;
                self.status = t!("workspace-agent-generating").into();
            }
            Err(e) => {
                self.status = e.to_string();
                self.failed = true
            }
        }
    }
    pub(super) fn queue_menu(&mut self) {
        if self.busy {
            self.controls
                .menu
                .push((t!("workspace-agent-stop-now").into(), Choice::Stop))
        } else if self.stopping || self.steer_failed.is_some() {
            self.controls
                .menu
                .push((t!("workspace-agent-continue").into(), Choice::Continue))
        }
        for (i, p) in self.queue.iter().enumerate() {
            if self.steering.is_some_and(|(_, id)| id == p.id) {
                continue;
            }
            if self.can_steer() {
                self.controls.menu.push((
                    format!(
                        "{} {} {}",
                        t!("workspace-agent-steer"),
                        i + 1,
                        p.blocks[0].chars().take(34).collect::<String>()
                    ),
                    Choice::Steer(p.id),
                ));
            }
            for (title, edit) in [
                (t!("workspace-agent-edit"), true),
                (t!("workspace-agent-cancel-item"), false),
            ] {
                self.controls.menu.push((
                    format!(
                        "{title} · {} · {}",
                        i + 1,
                        p.blocks[0].chars().take(34).collect::<String>()
                    ),
                    Choice::Queued(p.id, edit),
                ));
            }
        }
    }
    pub(super) fn draft(&self) -> bool {
        !self.comments.is_empty() || !self.input.text().is_empty() || !self.chips.is_empty() || !self.extra.is_empty()
    }
    pub(super) fn manage_queue(&mut self, i: usize, edit: bool) {
        if self.steering.is_some_and(|(_, id)| id == i) {
            return;
        }
        if edit && self.draft() {
            self.status = t!("workspace-agent-empty-draft").into();
            return;
        }
        if self.steer_failed == Some(i) {
            self.steer_failed = None;
        }
        if let Some(index) = self.queue.iter().position(|p| p.id == i)
            && let Some(p) = self.queue.remove(index)
            && edit
        {
            self.input.set_text(&p.blocks[0]);
            self.draft_sources = p.authorization.map(|a| a.draft_sources).unwrap_or_default();
            self.chips = p.chips;
            self.extra = p.extra;
        }
    }
    pub(super) fn session_title(&self) -> String {
        let (profile, title) = self.session_details();
        format!("{profile} · {title}")
    }
    fn session_details(&self) -> (String, String) {
        let name = self.controls.profile.as_deref().unwrap_or("Agent");
        let title = self
            .messages
            .iter()
            .find(|v| v.0)
            .map_or(self.input.text(), |v| v.1.as_str());
        let state = if !self.pending.is_empty() {
            "!"
        } else if self.busy {
            "…"
        } else {
            ""
        };
        let title = title
            .chars()
            .take(60)
            .collect::<String>()
            .replace(['\r', '\n'], " ");
        (format!("{name} {state}"), title)
    }
}
impl App {
    pub(super) fn edit_prompt(&mut self, index: usize) {
        let c = &self.conversation;
        if c.draft() {
            self.flash(t!("workspace-agent-empty-draft"));
            return;
        }
        let refs = c.turns.get(&(c.archived_prefix.len() + index))
            .map_or(&[][..], |turn| turn.references.as_slice());
        let versions = match self.knowledge_draft_versions(refs) {
            Ok(versions) => versions,
            Err(error) => {
                self.flash(error);
                return;
            }
        };
        let c = &mut self.conversation;
        if let Some((true, body)) = c.messages.get(index) {
            c.draft_sources = versions;
            c.input.set_text(body);
            c.input.set_caret(body.len(), false)
        }
    }
    pub(crate) fn live_session(&self, i: usize) -> Option<&Conversation> {
        if self.agent_sidebar.archived {
            return None;
        }
        if i == 0 {
            Some(&self.conversation)
        } else {
            self.agent_sessions.get(i - 1)
        }
    }

    pub(super) fn saved_session(&self, i: usize) -> Option<&Json> {
        let offset = if self.agent_sidebar.archived {
            0
        } else {
            1 + self.agent_sessions.len()
        };
        self.agent_sidebar.records.get(i.checked_sub(offset)?)
    }

    pub(super) fn session_markdown(&self, i: usize) -> Option<String> {
        let render =
            |user: bool, body: &str| format!("## {}\n\n{body}", if user { "You" } else { "Agent" });
        let parts: Vec<_> = if let Some(c) = self.live_session(i) {
            c.messages
                .iter()
                .map(|(user, body)| render(*user, body))
                .collect()
        } else {
            self.saved_session(i)?
                .get("messages")?
                .as_array()?
                .iter()
                .filter_map(|m| {
                    let pair = m.as_array()?;
                    Some(render(pair.first()?.as_bool()?, pair.get(1)?.as_str()?))
                })
                .collect()
        };
        Some(parts.join("\n\n"))
    }

    pub(super) fn session_actions(
        &self,
        i: usize,
        title: String,
        items: &mut Vec<(String, Choice)>,
    ) {
        let live = self.live_session(i);
        let current = i == 0 && live.is_some();
        if current && self.conversation.controls.readonly && self.conversation.failed {
            items.push((t!("workspace-agent-resume").into(), Choice::Resume));
        }
        if current && self.conversation.messages.iter().any(|m| m.0) {
            items.push((t!("workspace-agent-last-prompt").into(), Choice::Latest));
        }
        if !title.is_empty() {
            items.push((
                t!("workspace-agent-copy-title").into(),
                Choice::CopyText(title),
            ));
        }
        if live.is_none_or(|c| !c.messages.is_empty()) {
            items.push((t!("workspace-agent-export").into(), Choice::Export(i)));
            use crate::app::workspace::switcher::SessionAction::*;
            for action in [Summarize, ContinueSummary, SelectForMerge] {
                items.push((action.label().into(), Choice::KnowledgeSession(i, action)));
            }
        }
        let Some(c) = live else { return };
        if c.session.is_some() && !c.controls.readonly {
            items.push((t!("workspace-agent-context").into(), Choice::Usage(i)));
            if current && c.controls.commands.iter().any(|s| s == "/compact") {
                items.push((t!("workspace-agent-compress").into(), Choice::Compact));
            }
            items.push((
                t!("workspace-agent-follow").into(),
                if current {
                    Choice::Follow
                } else {
                    Choice::FollowBackground(i - 1, c.controls.follow)
                },
            ));
            if current {
                c.controls.extra_options(items);
            }
        }
        if c.busy {
            items.push((
                t!("workspace-agent-stop-now").into(),
                if current {
                    Choice::Stop
                } else {
                    Choice::StopBackground(i - 1)
                },
            ));
        } else if current && !c.messages.is_empty() {
            items.push((t!("workspace-agent-archive").into(), Choice::Archive));
        }
    }

    pub(in crate::app) fn session_menu(&mut self) {
        let menu = &mut self.conversation.controls.menu;
        menu.clear();
        menu.push((t!("workspace-agent-new-session").into(), Choice::New));
        menu.push((t!("workspace-agent-history").into(), Choice::History));
        menu.push((t!("workspace-agent-archived").into(), Choice::ShowArchived));
        for (mode, label) in [
            (Detail::Compact, t!("workspace-agent-compact-view")),
            (Detail::Standard, t!("workspace-agent-standard-view")),
            (Detail::Full, t!("workspace-agent-full-view")),
        ] {
            let mark = if mode == self.agent_sidebar.detail {
                "\u{2713} "
            } else {
                ""
            };
            menu.push((format!("{mark}{label}"), Choice::Detail(mode)));
        }
        let action = Action::GitNewWorktree;
        menu.push((action.title().into(), Choice::GitAction(action)));
        for (index, w) in self.git.worktrees.iter().enumerate() {
            if Some(index) != self.git.current_worktree() {
                menu.push((
                    format!("↗ {}", w.path.display()),
                    Choice::Worktree(w.path.clone()),
                ))
            }
        }
    }
    pub(super) fn park_conversation(&mut self, keep_empty: bool) {
        let c = &mut self.conversation;
        let profile = c.controls.profile.clone();
        let follow = c.controls.follow;
        if keep_empty
            || c.git_result.is_some()
            || !c.messages.is_empty()
            || c.draft()
            || c.busy
            || !c.queue.is_empty()
            || !c.changes.is_empty()
        {
            c.controls.menu.clear();
            c.controls.popup.clear();
            c.transcript = Default::default();
            c.mobile = None;
            self.agent_sessions.push(std::mem::take(c))
        } else {
            *c = Conversation::default()
        }
        c.controls.profile = profile;
        c.controls.follow = follow;
    }
    pub(in crate::app) fn new_parallel(&mut self) {
        if self
            .session_panel(self.agent_in_editor())
            .is_some_and(|(_, overlay)| overlay)
        {
            self.agent_sidebar.open = false;
        }
        self.park_conversation(false);
        self.agent_sidebar.scroll = 0.;
        self.start_agent(false);
        if self.agent_sidebar.open && self.agent_sidebar.archived {
            self.show_sessions(false);
        }
        self.request_redraw();
    }
    pub(super) fn switch_session(&mut self, index: usize) {
        if let Some(other) = self.agent_sessions.get_mut(index) {
            self.conversation.controls.popup.clear();
            self.conversation.mobile = None;
            std::mem::swap(&mut self.conversation, other);
            if !self.conversation.started && self.conversation.workspace.is_some() {
                self.start_agent(false);
            }
            self.follow_activity();
        }
    }
    pub(super) fn archive_session(&mut self) {
        let c = &mut self.conversation;
        if c.busy
            || c.draft()
            || !c.queue.is_empty()
            || !c.changes.is_empty()
            || c.git_result.is_some()
        {
            self.flash(t!("workspace-agent-busy-session"));
            return;
        }
        c.archived = true;
        if let Some(other) = self.agent_sessions.pop() {
            self.conversation = other
        } else {
            self.restart_agent(true)
        }
        if self.agent_sidebar.open {
            self.show_sessions(false);
        }
    }
    pub(super) fn open_record(&mut self, record: &Json) {
        let matches = |c: &Conversation| c.matches_record(record);
        if matches(&self.conversation) {
            return;
        }
        if let Some(i) = self.agent_sessions.iter().position(matches) {
            self.switch_session(i);
            return;
        }
        let cwd = self.conversation.cwd.clone();
        let workspace = self.conversation.workspace.clone();
        let profiles = self.conversation.controls.profiles.clone();
        self.park_conversation(true);
        let c = &mut self.conversation;
        c.cwd = cwd;
        c.workspace = workspace;
        c.controls.profiles = profiles;
        c.browse(record);
        self.restart_agent(false);
    }
}

#[derive(Default)]
pub(crate) struct SessionSidebar {
    // Keep transcript pixels independent of the active editor tab and its viewport.
    pub(crate) pictures: Option<Box<crate::app::preview::markdown::MarkdownPreview>>,
    pub(crate) detail: Detail,
    pub(crate) open: bool,
    pub(crate) archived: bool,
    pub(crate) scroll: f32,
    pub(super) width: Option<f32>,
    pub(super) history_cache: super::workspace_sessions::Cache,
    records: Vec<Json>,
}

impl Conversation {
    pub(super) fn matches_record(&self, record: &Json) -> bool {
        record.get("sessionId").and_then(Json::as_str)
            == self.session.as_deref().or(self.resume.as_deref())
            && record.get("profile").and_then(Json::as_str) == self.controls.profile.as_deref()
    }
}

impl App {
    pub(in crate::app) fn show_sessions(&mut self, archived: bool) {
        if self.link.key.is_some() {
            self.agent_sidebar.open = false;
            self.panels.sidebar.switcher.archived = archived;
            self.panels.sidebar.switcher.offset = 0;
            self.show_workspaces();
            return;
        }
        let mut records = self.conversation.records();
        records.retain(|r| {
            r.get("archived").and_then(Json::as_bool).unwrap_or(false) == archived
                && !self.conversation.matches_record(r)
                && !self.agent_sessions.iter().any(|c| c.matches_record(r))
        });
        self.agent_sidebar = SessionSidebar {
            pictures: self.agent_sidebar.pictures.take(),
            history_cache: Default::default(),
            open: true,
            detail: self.agent_sidebar.detail,
            width: self.agent_sidebar.width,
            archived,
            scroll: 0.,
            records,
        };
        self.request_redraw();
    }

    fn session_width(available: f32, preferred: Option<f32>) -> f32 {
        preferred
            .unwrap_or_else(|| (available * 0.32).clamp(200., 276.))
            .clamp(200., available - 340.)
    }

    // The narrow drawer overlays the conversation. A wide panel keeps both visible.
    pub(crate) fn session_panel(&self, editor: bool) -> Option<(Rect, bool)> {
        if !self.agent_sidebar.open {
            return None;
        }
        let row = self.agent_header(editor).0;
        let area = if editor {
            self.layout.editor
        } else {
            self.sidebar_view_rect(winc_layout::SidebarView::Agent)
        };
        let y = row.y + row.h;
        let overlay = row.w < 560.;
        let w = if overlay {
            (row.w - 28.).max(0.)
        } else {
            Self::session_width(row.w, self.agent_sidebar.width)
        };
        Some((
            Rect::new(row.x, y, w, (area.y + area.h - y).max(0.)),
            overlay,
        ))
    }

    pub(in crate::app) fn resize_sessions(&mut self, editor: bool, width: Option<f32>) {
        if self
            .session_panel(editor)
            .is_some_and(|(_, overlay)| !overlay)
        {
            let available = self.agent_header(editor).0.w;
            self.agent_sidebar.width = width.map(|w| Self::session_width(available, Some(w)));
            self.request_redraw();
        }
    }

    pub(crate) fn agent_resizing(&self) -> bool {
        self.text_width_changing() || matches!(self.pointer.drag, Drag::AgentSessions { .. })
    }

    pub(crate) fn session_divider_active(&self) -> bool {
        matches!(self.pointer.drag, Drag::AgentSessions { .. })
            || self.pointer.hover == Hover::Agent(crate::app::workspace::AgentHit::SessionDivider)
    }

    // Slots identify action targets; their order on screen is independent of focus.
    pub(crate) fn session_order(&self) -> Vec<usize> {
        let mut slots: Vec<_> = (0..self.session_count()).collect();
        let key = |i| {
            if let Some(c) = self.live_session(i) {
                (
                    c.activity_time,
                    c.session.as_deref().or(c.resume.as_deref()),
                    c.controls.profile.as_deref(),
                )
            } else {
                let r = self.saved_session(i).unwrap();
                (
                    super::history::activity_time(r),
                    r.get("sessionId").and_then(Json::as_str),
                    r.get("profile").and_then(Json::as_str),
                )
            }
        };
        slots.sort_by(|&a, &b| key(b).cmp(&key(a)));
        slots
    }

    pub(crate) fn session_count(&self) -> usize {
        self.agent_sidebar.records.len()
            + if self.agent_sidebar.archived {
                0
            } else {
                1 + self.agent_sessions.len()
            }
    }
    pub(crate) fn session_scroll_max(&self, side: Rect) -> f32 {
        (self.session_count() as f32 * 38. - (side.h - 76.).max(0.)).max(0.)
    }
    pub(crate) fn session_label(&self, i: usize) -> (String, String) {
        let mut index = i;
        if !self.agent_sidebar.archived {
            if i == 0 {
                return self.conversation.session_details();
            }
            if let Some(c) = self.agent_sessions.get(i - 1) {
                return c.session_details();
            }
            index -= 1 + self.agent_sessions.len();
        }
        let r = &self.agent_sidebar.records[index];
        let title = r.get("title").and_then(Json::as_str).unwrap_or_default();
        let profile = r.get("profile").and_then(Json::as_str).unwrap_or_default();
        (profile.to_string(), title.replace(['\n', '\r'], " "))
    }
    pub(in crate::app) fn select_session_row(&mut self, mut i: usize, overlay: bool) {
        if !self.agent_sidebar.archived {
            if i <= self.agent_sessions.len() {
                if i > 0 {
                    self.agent_choice(Choice::Switch(i - 1));
                }
                self.agent_sidebar.open = !overlay;
                return;
            }
            i -= 1 + self.agent_sessions.len();
        }
        if let Some(record) = self.agent_sidebar.records.get(i).cloned() {
            let scroll = self.agent_sidebar.scroll;
            self.agent_choice(Choice::Record(record));
            if overlay {
                self.agent_sidebar.open = false;
            } else {
                self.show_sessions(false);
                self.agent_sidebar.scroll = scroll;
            }
        }
    }

    pub(in crate::app) fn preview_agent_patch(&mut self) {
        if let Some(text) = self.conversation.refs.get("@git").cloned() {
            self.show_output_tab("@git · Git Diff", &text);
        }
    }
}
