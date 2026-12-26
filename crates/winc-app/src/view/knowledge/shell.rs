use super::*;

impl Ui<'_, '_> {
    pub(super) fn tabs(&mut self, r: Rect, active: usize) {
        self.segments(
            r,
            [
                ("工作区", Act::Close),
                ("知识库", Act::Page(Page::Library)),
                ("工作日志", Act::Page(Page::Log)),
            ],
            active,
        );
    }

    pub(super) fn top(&mut self, r: Rect, name: &str, icon: Icon, back: bool) {
        let p = self.p;
        let cy = r.y + 20.;
        let mut left = r.x + 12.;
        if self.a.layout.controls_left.w > 0. {
            left = left.max(self.a.layout.controls_left.right() + 5.);
        }
        let mut right = r.right() - 12.;
        if self.a.layout.controls.w > 0. {
            right = right.min(self.a.layout.controls.x - 8.);
        }
        self.tool(left + 14., cy, Icon::Sidebar, Act::Navigation);
        left += 36.;
        self.tool(right - 14., cy, Icon::PanelRight, Act::Inspector);
        right -= 32.;
        let key = winc_keymap::shortcut(Action::QuickNote).unwrap_or_default();
        let w = if right - left > 390. {
            155.
        } else if right - left > 205. {
            80.
        } else {
            28.
        };
        let r = row(right - w, cy, w, 28.);
        if self.hit(r, Act::Quick) {
            self.fill(r, RADIUS_ROW, p.hover);
        }
        self.icon(r.x + 14., cy, Icon::Plus, p.accent);
        if w > 50. {
            self.text(r.x + 29., cy, 46., "随手记", p.accent);
        }
        if w > 100. {
            self.small(r.x + 76., cy, w - 82., &key, p.text_muted);
        }
        right = r.x - 6.;
        if right - left > 260. && back {
            let back = row(left, cy, 99., 28.);
            if self.hit(back, Act::Close) {
                self.fill(back, RADIUS_ROW, p.hover);
            }
            self.icon(left + 12., cy, Icon::ArrowLeft, p.text_muted);
            self.text(left + 28., cy, 70., "返回编辑器", p.text_muted);
            left += 110.;
        }
        let tab = row(left, cy, (right - left).min(180.), 28.);
        if tab.w > 42. {
            self.fill(tab, RADIUS_TAB, p.tab_edge);
            self.fill(tab.inset(1., 1.), RADIUS_TAB - 1., p.tab_fill);
            self.icon(tab.x + 15., cy, icon, p.accent);
            self.text(tab.x + 30., cy, tab.w - 60., name, p.text);
        }
        self.tool(tab.right() - 14., cy, Icon::Close, Act::Close);
    }

    pub(super) fn footer(&mut self, r: Rect, name: &str) {
        let p = self.p;
        let cy = center(r).1;
        if !self.a.knowledge.message.is_empty() {
            let undo = self.a.knowledge.can_undo();
            self.icon(r.x + 20., cy, Icon::Info, p.accent);
            self.small(
                r.x + 35.,
                cy,
                r.w - if undo { 154. } else { 80. },
                &self.a.knowledge.message,
                p.text,
            );
            if undo {
                self.link(row(r.right() - 113., cy, 67., 24.), "撤销", Act::Undo);
            }
            self.tool(r.right() - 23., cy, Icon::Close, Act::Dismiss);
            return;
        }
        self.icon(r.x + 20., cy, Icon::HardDrive, p.text_muted);
        self.small(r.x + 36., cy, 70., "本地存储", p.text_muted);
        if r.w > 400. {
            self.icon(r.x + 102., cy, Icon::ChevronRight, p.text_dim);
            self.small(r.x + 119., cy, r.w - 425., name, p.text_muted);
        }
        self.tool(r.right() - 22., cy, Icon::Gear, Act::Page(Page::Settings));
        self.link(
            row(r.right() - 124., cy, 80., 24.),
            "项目关联",
            Act::Page(Page::Projects),
        );
        self.link(
            row(r.right() - 213., cy, 82., 24.),
            "今日回顾",
            Act::Page(Page::Review),
        );
    }

    pub(super) fn side_footer(&mut self, r: Rect) {
        self.rule(r.x + 12., r.bottom() - 51., r.w - 24.);
        self.nav(
            row(r.x + 9., r.bottom() - 26., r.w - 59., 32.),
            Icon::Folders,
            "管理项目关联",
            "",
            false,
            Act::Page(Page::Projects),
        );
        self.tool(
            r.right() - 26.,
            r.bottom() - 26.,
            Icon::Gear,
            Act::Page(Page::Settings),
        );
    }

    pub(super) fn tip(&mut self, r: Rect, icon: Icon, title: &str, description: &str) {
        let (x, y) = center(r);
        self.fill(
            row(x - 24., y - 64., 48., 48.),
            RADIUS_ISLAND,
            self.p.accent.alpha(0.12),
        );
        self.icon(x, y - 64., icon, self.p.accent);
        let w = self.f.measure(Font::ui(17.).bold(), title).min(r.w);
        self.title(x - w / 2., y - 12., w + 1., 17., title);
        self.centered(row(r.x, y + 19., r.w, 30.), description, self.p.text_muted);
    }
}
