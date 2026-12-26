//! Native work journal and knowledge browser. The editor, its panes and their
//! selection stay alive underneath. Every visible target is clipped to the same
//! viewport as its content, including partially scrolled rows.
use super::*;
use crate::app::knowledge::{Action as Act, Page};
use icons::Icon;
use layout::Shell;
use winc_knowledge::{Activity, Article, Candidate, Decision, Id, Source, State, WorkKind};

mod calendar;
mod compare;
mod form;
mod journal;
mod layout;
mod library;
mod navigation;
mod preferences;
mod projects;
mod reader;
pub(crate) use reader::ReaderCache;
mod review;
mod shell;
mod widgets;

struct Ui<'a, 'b> {
    a: &'a App,
    f: &'a mut Frame<'b>,
    p: &'a Palette,
    clip: Rect,
    hits: Vec<(Rect, Act)>,
    areas: [Rect; 3],
    max_scroll: [f32; 3],
    cursor: Option<Rect>,
}

impl<'a, 'b> Ui<'a, 'b> {
    fn new(a: &'a App, f: &'a mut Frame<'b>) -> Self {
        Self {
            a,
            f,
            p: &a.palette,
            clip: a.layout.window,
            hits: Vec::new(),
            areas: [Rect::default(); 3],
            max_scroll: [0.; 3],
            cursor: None,
        }
    }

    fn start(&mut self, index: usize, area: Rect) -> f32 {
        self.areas[index] = area;
        self.clip = area.intersect(self.a.layout.window);
        area.y - self.a.knowledge.scroll[index]
    }

    fn finish(&mut self, index: usize, bottom: f32) {
        let scroll = self.a.knowledge.scroll[index];
        self.finish_at(index, bottom, scroll);
    }

    fn finish_at(&mut self, index: usize, bottom: f32, scroll: f32) {
        let area = self.areas[index];
        let content = (bottom + scroll - area.y).max(0.);
        self.max_scroll[index] = (content - area.h).max(0.);
        if let Some(thumb) = scrollbar_thumb(
            Rect::new(area.right() - 5., area.y, 4., area.h),
            scroll,
            content,
        ) {
            self.fill(thumb, 2., self.p.scrollbar);
        }
        self.clip = self.a.layout.window;
    }
}

fn row(x: f32, cy: f32, w: f32, h: f32) -> Rect {
    Rect::new(x, cy - h * 0.5, w.max(0.), h)
}

fn project_name(data: &State, id: Id) -> &str {
    data.project(id).map_or("未归类", |p| &p.name)
}

fn kind_name(kind: WorkKind) -> &'static str {
    match kind {
        WorkKind::Company => "公司研发",
        WorkKind::Personal => "个人研发",
        WorkKind::Unknown => "待确认",
    }
}

fn duration(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} 分"),
        (h, 0) => format!("{h} 小时"),
        (h, m) => format!("{h} 小时 {m} 分"),
    }
}

fn source(source: Source, p: &Palette) -> (Icon, &'static str, Color) {
    match source {
        Source::Git => (Icon::GitCommit, "Git", p.syntax_builtin),
        Source::Session => (Icon::MessageSquare, "会话", p.accent),
        Source::Note => (Icon::Edit, "手记", p.syntax_type),
    }
}

pub(super) fn draw_workspace_tabs(a: &mut App, f: &mut Frame<'_>) {
    let r = a.layout.workspaces;
    if r.w < 100. || r.h <= 0. || !a.sidebar_view_shown(winc_layout::SidebarView::Workspaces) {
        return;
    }
    let mut ui = Ui::new(a, f);
    ui.tabs(row(r.x + 8., r.y - 19., r.w - 16., 28.), 0);
    let hits = ui.hits;
    a.knowledge.hits.extend(hits);
}

pub(super) fn draw_status_bar(a: &mut App, f: &mut Frame<'_>) {
    let bar = a.layout.status;
    if bar.w < 260. || a.vim_prompt_open() || !a.status_bar_shown() {
        draw_status(a, f);
        return;
    }
    let prompt = a.knowledge.reminder;
    let compact = bar.w < 480.;
    let quick_width = if compact { 36. } else { 80. };
    let dismiss = prompt && a.knowledge.message.is_empty();
    let reserve = quick_width + if prompt { 90. } else { 0. } + if dismiss { 28. } else { 0. };
    a.layout.status.w -= reserve;
    draw_status(a, f);
    a.layout.status = bar;
    let mut ui = Ui::new(a, f);
    ui.clip = bar;
    ui.fill(
        Rect::new(bar.right() - reserve, bar.y, reserve, bar.h),
        0.,
        ui.p.frame_bg,
    );
    let y = center(bar).1;
    let r = row(
        bar.right() - quick_width + 2.,
        y,
        quick_width - 4.,
        bar.h - 2.,
    );
    if ui.hit(r, Act::Quick) {
        ui.fill(r, RADIUS_ROW, ui.p.hover);
    }
    ui.icon(r.x + 11., y, Icon::Plus, ui.p.accent);
    if !compact {
        ui.text(r.x + 24., y, 49., "随手记", ui.p.accent);
    }
    if prompt {
        let r = row(bar.right() - reserve, y, 90., bar.h - 2.);
        if ui.hit(r, Act::Page(Page::Review)) {
            ui.fill(r, RADIUS_ROW, ui.p.hover);
        }
        ui.icon(r.x + 12., y, Icon::Bell, ui.p.warning);
        ui.text(r.x + 27., y, 60., "回顾今天", ui.p.text);
        if dismiss {
            ui.tool(r.right() + 14., y, Icon::Close, Act::Dismiss);
        }
    }
    let hits = ui.hits;
    a.knowledge.hits.extend(hits);
}

pub(super) fn draw_page(a: &mut App, f: &mut Frame<'_>) -> bool {
    // Modal forms, the reader and the collaboration page must never retain
    // a live grip from the page that was visible on the previous frame.
    a.knowledge.pane_dividers = [Rect::default(); 2];
    a.knowledge.pane_sizes = [0.; 2];
    a.knowledge.pane_limits = [(0., 0.); 2];
    if !matches!(
        a.knowledge.page,
        Some(Page::Article | Page::Reader | Page::Draft)
    ) {
        *a.knowledge.reader_cache.get_mut() = None;
    }
    if !a.frame.incremental.partial || a.knowledge.page.is_some() || a.knowledge.form.is_some() {
        a.knowledge.hits.clear();
    } else {
        let status = a.layout.status;
        a.knowledge
            .hits
            .retain(|(rect, _)| !f.damaged(status) && rect.y >= status.y);
    }
    let Some(page) = a
        .knowledge
        .page
        .or_else(|| a.knowledge.assist.as_ref().map(|_| Page::Settings))
    else {
        return false;
    };
    a.hits.clear();
    a.begin_scrollbars();
    let mut ui = Ui::new(a, f);
    let mut shell = None;
    let reader_count = if ui.a.knowledge.assist.is_some() {
        ui.assist();
        0
    } else if page == Page::Reader {
        ui.reader()
    } else {
        shell = ui.screen(page);
        draw_window_controls(ui.a, ui.f);
        0
    };
    if a.knowledge.form.is_none() && a.knowledge.assist.is_none() {
        ui.choice_list();
        ui.tooltips();
    }
    let Ui {
        hits,
        areas,
        max_scroll,
        ..
    } = ui;
    let k = &mut a.knowledge;
    if let Some(shell) = shell {
        k.pane_dividers = shell.dividers;
        k.pane_sizes = shell.sizes;
        k.pane_limits = shell.limits;
    }
    k.hits = hits;
    k.reader_count = reader_count;
    k.reader_page = k.reader_page.min(reader_count.saturating_sub(1));
    if k.form.is_none() {
        k.areas = areas;
        k.max_scroll = max_scroll;
        for i in 0..3 {
            k.scroll[i] = k.scroll[i].clamp(0., k.max_scroll[i]);
        }
    }
    true
}

pub(super) fn draw_overlay(a: &mut App, f: &mut Frame<'_>) {
    if a.knowledge.assist.is_some() {
        return;
    }
    if let Some(mut form) = a.knowledge.form.take() {
        let mut ui = Ui::new(a, f);
        let screen = a.layout.window;
        let quick = form.action == Act::Quick && form.fields.len() >= 3;
        let scroll = if screen.h < 249.
            || screen.w < 318.
            || (quick && !a.knowledge.message.is_empty() && screen.h < 340.)
        {
            ui.short_form(&mut form);
            0.
        } else if quick {
            ui.quick_note(
                &mut form.fields,
                form.focus,
                project_name(&a.knowledge.data, form.project),
                &form.hint,
            );
            0.
        } else {
            ui.form(&mut form)
        };
        ui.choice_list();
        ui.tooltips();
        let Ui {
            hits,
            areas,
            max_scroll,
            cursor,
            ..
        } = ui;
        a.ime.cursor = cursor;
        a.knowledge.form_focus = Some(form.focus);
        a.knowledge.scroll[1] = scroll.clamp(0., max_scroll[1]);
        a.knowledge.form = Some(form);
        a.knowledge.hits = hits;
        a.knowledge.areas = areas;
        a.knowledge.max_scroll = max_scroll;
        return;
    }
    a.knowledge.form_focus = None;
    if !a.knowledge.message.is_empty() && a.knowledge.page.is_none() {
        let mut ui = Ui::new(a, f);
        let bar = a.layout.window;
        let w = (bar.w - 34.).min(550.).max(1.);
        let rect = row((bar.w - w) * 0.5, bar.bottom() - 53., w, 43.);
        draw_card(ui.f, ui.p, rect, RADIUS_TAB, ui.p.popup_bg);
        let y = center(rect).1;
        let undo = a.knowledge.can_undo();
        ui.icon(rect.x + 17., y, Icon::Info, ui.p.accent);
        ui.text(
            rect.x + 34.,
            y,
            rect.w - if undo { 131. } else { 73. },
            &a.knowledge.message,
            ui.p.text,
        );
        if undo {
            ui.link(row(rect.right() - 85., y, 49., 26.), "撤销", Act::Undo);
        }
        ui.tool(rect.right() - 18., y, Icon::Close, Act::Dismiss);
        let hits = ui.hits;
        a.knowledge.hits.extend(hits);
    }
}

fn content(r: Rect, top: f32, bottom: f32) -> Rect {
    Rect::new(r.x, r.y + top, r.w, (r.h - top - bottom).max(0.))
}

impl Ui<'_, '_> {
    fn pane_dividers(&mut self, shell: &Shell) {
        let dragging = self.a.knowledge.pane_drag;
        let (mx, my) = self.a.mouse();
        for (i, hit) in shell.dividers.into_iter().enumerate() {
            if hit.w <= 0. || hit.h <= 0. {
                continue;
            }
            let active = dragging == Some(i);
            let hovered = dragging.is_none() && hit.contains(mx, my);
            let (width, color) = if active {
                (3., self.p.accent)
            } else if hovered {
                (2., self.p.accent)
            } else {
                (1., self.p.border)
            };
            let gap = (hit.h * 0.5).min(6.);
            let x = (center(hit).0 - width * 0.5).round();
            self.fill(
                Rect::new(x, hit.y + gap, width, hit.h - gap * 2.),
                width / 2.,
                color,
            );
        }
    }

    fn screen(&mut self, page: Page) -> Option<Shell> {
        let k = &self.a.knowledge;
        let data = &k.data;
        let p = self.p;
        let window = self.a.layout.window;
        let (name, ic, inspector) = match page {
            Page::Log => ("工作日志", Icon::Calendar, "当前事项"),
            Page::Review => ("工作回顾", Icon::Checklist, "JIRA 工时草稿"),
            Page::Draft => ("JIRA 工时草稿", Icon::Clipboard, "登记状态"),
            Page::Library => ("知识库", Icon::FileMarkdown, "项目概况"),
            Page::Article => (
                data.article(k.article)
                    .map_or("知识文章", |a| a.title.as_str()),
                Icon::FileMarkdown,
                "文章信息",
            ),
            Page::Audit => ("记忆审核", Icon::Compare, "变更依据"),
            Page::Projects => ("项目关联", Icon::Folders, "关联范围"),
            Page::Settings => ("自动整理", Icon::Gear, "数据管理"),
            Page::Reader => return None,
        };
        let shell = Shell::new(window, !k.hide_nav, !k.hide_inspector, k.pane_widths);
        self.fill(window, 0., p.frame_bg);
        self.fill(shell.main, RADIUS_ISLAND, p.editor_bg);
        self.top(shell.main, name, ic, true);
        self.footer(shell.status, name);
        let r = content(shell.main, 44., 4.);
        let mut entries = if matches!(page, Page::Log | Page::Review | Page::Draft) {
            k.activities()
        } else {
            vec![]
        };
        let ids = entries.iter().map(|v| v.id).collect::<Vec<_>>();
        let total = if ids.is_empty() {
            0
        } else {
            data.jira_minutes(&ids)
        };
        let pending = if matches!(page, Page::Library | Page::Audit | Page::Article) {
            library::review_queue(data, k.project)
        } else {
            Vec::new()
        };
        let candidate = pending
            .iter()
            .copied()
            .find(|c| c.id == k.candidate)
            .or_else(|| pending.first().copied());
        if page == Page::Log {
            entries.retain(|a| k.matches_filter(a));
        }
        let active = entries
            .iter()
            .copied()
            .find(|a| a.id == k.activity)
            .or_else(|| entries.first().copied());
        match page {
            Page::Log => self.timeline(r, &entries, active.map_or(0, |a| a.id), total),
            Page::Review => self.review(r, &entries, total),
            Page::Draft => self.draft(r, &ids, total, 1),
            Page::Projects => self.projects(r, data, k.project),
            Page::Settings => self.preferences(r, data),
            Page::Library => self.library(r, &pending),
            Page::Article => {
                if let Some(a) = data.article(k.article) {
                    self.article(r, a);
                } else {
                    self.library(r, &pending);
                }
            }
            Page::Audit => {
                if let Some(c) = candidate {
                    self.compare_proposal(r, c, data);
                } else {
                    self.tip(
                        r,
                        Icon::Compare,
                        "没有待审核的建议",
                        "可从知识文章提交修改建议。",
                    );
                }
            }
            Page::Reader => {}
        }
        if shell.floating {
            self.fill(shell.main, RADIUS_ISLAND, p.scrim);
            self.hits.clear();
            self.hit(
                shell.main,
                if shell.left.is_some() {
                    Act::Navigation
                } else {
                    Act::Inspector
                },
            );
        }
        if let Some(side) = shell.left {
            self.fill(side, RADIUS_ISLAND, p.sidebar_bg);
            self.navigation(side, page, candidate.map_or(0, |c| c.id), &pending);
        }
        if let Some(side) = shell.right {
            self.fill(side, RADIUS_ISLAND, p.editor_bg);
            let end = if self.a.layout.controls.w > 0. {
                self.a.layout.controls.x - 6.
            } else {
                side.right() - 4.
            };
            self.title(
                side.x + 16.,
                side.y + 21.,
                end - side.x - 53.,
                14.,
                inspector,
            );
            self.tool(end - 14., side.y + 21., Icon::Close, Act::Inspector);
            self.rule(side.x + 13., side.y + 43., side.w - 26.);
            let pane = content(side, 47., 5.);
            match page {
                Page::Log => {
                    if let Some(a) = active {
                        self.activity_info(pane, data, a);
                    } else {
                        self.journal_help(pane);
                    }
                }
                Page::Review => self.draft(pane, &ids, total, 2),
                Page::Draft => self.registration(pane, &entries),
                Page::Article => {
                    if let Some(a) = data.article(k.article) {
                        self.info(pane, a, data);
                    }
                }
                Page::Audit => {
                    if let Some(c) = candidate {
                        self.proposal_sources(pane, c);
                    }
                }
                _ => self.overview(pane, page),
            }
        }
        if k.form.is_some() {
            return None;
        }
        self.pane_dividers(&shell);
        Some(shell)
    }
}
