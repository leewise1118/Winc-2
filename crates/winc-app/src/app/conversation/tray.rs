use super::*;
use activity::Patch;

#[derive(Default)]
pub(crate) struct Tray {
    pub wrap_key: Option<(usize, f32, f32)>,
    pub wrapped: Vec<String>,
    pub hits: Vec<(Rect, Action)>,
    pub folded: bool,
    pub first: usize,
    pub request: usize,
    pub expanded: bool,
    pub page: usize,
    pub option: usize,
    pub patch: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Action {
    Fold,
    Menu,
    Shift(usize),
    Move(usize),
    Steer(usize),
    Edit(usize),
    Remove(usize),
    Request(usize),
    Expand,
    Page(usize),
    Option(usize),
    Copy(usize),
    Diff(usize, usize),
    Decide(usize, usize),
}

impl Conversation {
    pub(crate) fn waiting_permission(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(crate) fn request(&self) -> Option<(&Permission, usize, usize)> {
        let mut list: Vec<_> = self.pending.values().collect();
        list.sort_by_key(|p| p.row);
        let i = self.tray.request.min(list.len().saturating_sub(1));
        Some((*list.get(i)?, i, list.len()))
    }
    fn request_patches<'a>(&'a self, p: &'a Permission) -> &'a [Patch] {
        if p.diff.diffs.is_empty()
            && let Some(tool) = p.tool_id.as_ref().and_then(|id| self.tools.get(id))
        {
            return &tool.diffs;
        }
        &p.diff.diffs
    }
    pub(crate) fn patch_count(&self, p: &Permission) -> usize {
        self.request_patches(p).len()
    }
    pub(crate) fn card_height(&self, space: f32) -> f32 {
        if self.pending.is_empty() {
            0.
        } else if self.tray.expanded && space >= 216. {
            204.
        } else {
            126.
        }
    }
    pub(crate) fn queue_rows(&self, space: f32) -> usize {
        if self.tray.folded {
            return 0;
        }
        self.queue
            .len()
            .min(4)
            .min(((space - self.card_height(space) - 76.) / 28.) as usize)
    }
    pub(crate) fn tray_height(&self, space: f32) -> f32 {
        self.card_height(space)
            + if self.queue.is_empty() || space - self.card_height(space) < 40. {
                0.
            } else {
                30. + 28. * self.queue_rows(space) as f32
            }
    }
    fn move_prompt(&mut self, id: usize, target: usize) {
        if id != target
            && let Some(from) = self.queue.iter().position(|p| p.id == id)
            && let Some(to) = self.queue.iter().position(|p| p.id == target)
            && let Some(p) = self.queue.remove(from)
        {
            self.queue.insert(to, p);
        }
    }
}
impl App {
    pub(in crate::app) fn drag_prompt(&mut self, id: usize, x: f32, y: f32) {
        let c = &mut self.conversation;
        if let Some(&(_, Action::Move(target))) = c
            .tray
            .hits
            .iter()
            .find(|(r, a)| matches!(a, Action::Move(_)) && r.contains(x, y))
        {
            c.move_prompt(id, target);
            self.request_redraw();
        }
    }
    pub(in crate::app) fn click_tray(&mut self, i: usize) {
        use Action::*;
        let c = &mut self.conversation;
        let Some(&(r, action)) = c.tray.hits.get(i) else {
            return;
        };
        match action {
            Fold => c.tray.folded = !c.tray.folded,
            Menu => {
                self.agent_choice(Choice::Queue);
                self.show_agent_menu(r);
            }
            Shift(n) => c.tray.first = n,
            Steer(id) => c.steer_prompt(id),
            Move(id) => self.pointer.drag = Drag::AgentQueue { id },
            Edit(id) | Remove(id) => {
                self.agent_choice(Choice::Queued(id, matches!(action, Edit(_))))
            }
            Request(n) => {
                c.tray.request = n;
                c.tray.reset_detail();
            }
            Expand => {
                c.tray.expanded = !c.tray.expanded;
                c.tray.page = 0;
            }
            Page(n) => c.tray.page = n,
            Option(n) => c.tray.option = n,
            Copy(row) => {
                if let Some(p) = c.pending.values().find(|p| p.row == row) {
                    let command = p.command.clone();
                    self.set_clipboard(command, false)
                }
            }
            Decide(row, index) => {
                if let Some((id, _)) = c
                    .pending
                    .iter()
                    .find(|(_, p)| p.row == row && index < p.choices.len())
                {
                    c.choose(&id.clone(), index);
                }
            }
            Diff(row, index) => {
                if let Some(p) = c.pending.values().find(|p| p.row == row) {
                    let patches = c.request_patches(p);
                    if let Some(d) = patches.get(index) {
                        let title = d.path.clone();
                        let language = winc_syntax::detect(&title);
                        use winc_editor::diff_view::{DiffSide, DiffView};
                        let left = DiffSide::new("−", &d.before, None, language);
                        let right = DiffSide::new("+", &d.after, None, language);
                        c.tray.patch = (index + 1) % patches.len();
                        self.show_compare(&title, DiffView::new(left, right));
                    }
                }
            }
        }
    }
}
impl Tray {
    pub(super) fn reset_detail(&mut self) {
        self.page = 0;
        self.option = 0;
        self.patch = 0;
        self.expanded = false;
        self.hits.clear();
        self.wrap_key = None;
        self.wrapped.clear();
    }
}
