use super::*;
use crate::app::knowledge::SmartAction as Smart;

impl Ui<'_, '_> {
    pub(super) fn tooltips(&mut self) {
        let (x, y) = self.a.mouse();
        let Some((r, action)) = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)) else {
            return;
        };
        let caption = match action {
            Act::Smart(Smart::Run) => "增量整理已授权项目中新增和变化的资料",
            Act::Smart(Smart::Menu) => "选择整理范围、查看历史或设置",
            Act::Smart(Smart::Selected) => "智能整理选中的工作日志",
            Act::Smart(Smart::Stop) => "停止当前整理任务",
            _ if r.w > 29. || r.h > 29. => return,
            Act::Close => "返回编辑器",
            Act::Navigation => "切换导航栏",
            Act::Inspector => "切换详情栏",
            Act::Page(Page::Settings) => "自动整理和数据管理",
            Act::JournalReader => "分页阅读工作日志",
            Act::Page(Page::Reader) => "分页阅读文章",
            Act::Page(Page::Article | Page::Log) => "退出阅读",
            Act::Quick => "随手记",
            Act::Select(_) => "选择或取消选择",
            Act::NoteDay => "调整日期和时间",
            Act::Step(step) if *step < 0 => "上一时段",
            Act::Step(_) => "下一时段",
            Act::Search => "搜索文章",
            Act::NewProject => "新建项目",
            Act::ReaderPage(step) if *step < 0 => "上一页",
            Act::ReaderPage(_) => "下一页",
            Act::ReaderSize(step) if *step < 0 => "减小字号",
            Act::ReaderSize(_) => "增大字号",
            Act::ReaderWidth => "切换阅读宽度",
            Act::ReaderTheme => "切换明暗主题",
            _ => return,
        };
        tooltip::draw_instant_tip(self.a, self.f, *r, caption);
    }

    pub(super) fn visible(&self, r: Rect) -> bool {
        let hit = self.clip.intersect(r);
        hit.w > 0. && hit.h > 0.
    }

    pub(super) fn hit(&mut self, r: Rect, action: Act) -> bool {
        let hit = self.clip.intersect(r);
        if hit.w <= 0. || hit.h <= 0. {
            return false;
        }
        self.hits.push((hit, action));
        let (x, y) = self.a.mouse();
        hit.contains(x, y)
    }

    pub(super) fn fill(&mut self, r: Rect, radius: f32, color: Color) {
        if self.visible(r) {
            self.f.rect_clipped(r, radius, color, self.clip);
        }
    }

    pub(super) fn rule(&mut self, x: f32, y: f32, w: f32) {
        self.fill(Rect::new(x, y, w, 1.), 0., self.p.separator);
    }

    pub(super) fn icon(&mut self, x: f32, y: f32, icon: Icon, color: Color) {
        if self.visible(row(x - 10., y, 20., 20.)) {
            icons::stroke(self.f, icon, (x, y), color, self.clip);
        }
    }

    pub(super) fn type_at(&mut self, r: Rect, s: &str, size: f32, bold: bool, color: Color) {
        if !self.visible(r) || s.is_empty() {
            return;
        }
        let font: fn(f32) -> Font = if bold {
            |s| Font::ui(s).bold()
        } else {
            Font::ui
        };
        let text = fit_with(
            self.f,
            s.lines().next().unwrap_or(""),
            size,
            font,
            r.w,
            false,
        );
        self.f.text(
            font(size),
            (r.x, ui_baseline(self.a, r, size)),
            &text,
            color,
            self.clip.intersect(r),
        );
    }

    pub(super) fn text(&mut self, x: f32, cy: f32, w: f32, s: &str, c: Color) {
        self.type_at(row(x, cy, w, 24.), s, self.a.fonts.ui, false, c);
    }

    pub(super) fn small(&mut self, x: f32, cy: f32, w: f32, s: &str, c: Color) {
        self.type_at(row(x, cy, w, 22.), s, self.a.fonts.ui_small, false, c);
    }

    pub(super) fn title(&mut self, x: f32, cy: f32, w: f32, size: f32, s: &str) {
        self.type_at(row(x, cy, w, size + 12.), s, size, true, self.p.text);
    }

    pub(super) fn centered(&mut self, r: Rect, s: &str, c: Color) {
        let w = self.f.measure(Font::ui(self.a.fonts.ui), s).min(r.w);
        self.text((r.x + (r.w - w) * 0.5).round(), center(r).1, w + 0.1, s, c);
    }

    pub(super) fn paragraph(&mut self, x: f32, y: f32, w: f32, s: &str, c: Color) -> f32 {
        let mut top = y;
        let font = Font::ui(self.a.fonts.ui);
        for paragraph in s.split('\n') {
            for line in winc_layout::wrap_text(paragraph, w.max(10.), |s| self.f.measure(font, s)) {
                self.text(x, top + 11., w, line, c);
                top += 22.;
            }
        }
        top
    }

    pub(super) fn btn(&mut self, r: Rect, text: &str, primary: bool, action: Act) {
        if !self.visible(r) {
            return;
        }
        let hovered = self.hit(r, action);
        let role = if primary {
            ButtonRole::Primary
        } else {
            ButtonRole::Normal
        };
        self.f.within(self.clip, |f| {
            draw_action_button(self.a, f, r, text, role, true, hovered)
        });
    }

    pub(super) fn unavailable(&mut self, r: Rect, reason: &str) {
        if self.visible(r) {
            self.f.within(self.clip, |f| {
                draw_action_button(self.a, f, r, reason, ButtonRole::Normal, false, false)
            });
        }
    }

    pub(super) fn link(&mut self, r: Rect, text: &str, action: Act) {
        if self.hit(r, action) {
            self.fill(r, RADIUS_ROW, self.p.hover);
        }
        self.centered(r, text, self.p.accent);
    }

    pub(super) fn tool(&mut self, x: f32, y: f32, icon: Icon, action: Act) {
        let r = row(x - 14., y, 28., 28.);
        let over = self.hit(r, action);
        if over {
            self.fill(r, RADIUS_ROW, self.p.hover);
        }
        self.icon(
            x,
            y,
            icon,
            if over { self.p.text } else { self.p.text_muted },
        );
    }

    pub(super) fn segments<const N: usize>(
        &mut self,
        r: Rect,
        options: [(&str, Act); N],
        selected: usize,
    ) {
        let width = (r.w - 4.) / N as f32;
        let slot = |i| Rect::new(r.x + 2. + i as f32 * width, r.y + 2., width, r.h - 4.);
        controls::segment_track(
            self.f,
            self.p,
            r,
            self.p.editor_bg,
            (selected < N).then(|| slot(selected)),
            self.clip,
        );
        for (i, (name, action)) in options.into_iter().enumerate() {
            if self.hit(slot(i), action) && i != selected {
                self.fill(slot(i), RADIUS_ROW, self.p.hover);
            }
            self.centered(
                slot(i),
                name,
                if i == selected {
                    self.p.text
                } else {
                    self.p.text_muted
                },
            );
        }
    }

    pub(super) fn nav(
        &mut self,
        r: Rect,
        icon: Icon,
        s: &str,
        count: &str,
        selected: bool,
        action: Act,
    ) {
        let over = self.hit(r, action);
        let p = self.p;
        if selected || over {
            self.fill(r, RADIUS_ROW, if selected { p.selected } else { p.hover });
        }
        let tint = if selected { p.accent } else { p.text_muted };
        let y = center(r).1;
        self.icon(r.x + 17., y, icon, tint);
        self.text(
            r.x + 35.,
            y,
            r.w - if count.is_empty() { 43. } else { 82. },
            s,
            p.text,
        );
        self.centered(row(r.right() - 44., y, 40., 24.), count, tint);
    }

    pub(super) fn property(&mut self, r: Rect, name: &str, value: &str, color: Color) {
        let y = center(r).1;
        self.text(r.x, y, 74., name, self.p.text_muted);
        self.text(r.x + 76., y, r.w - 76., value, color);
    }

    pub(super) fn toggle(&mut self, r: Rect, name: &str, value: bool, action: Act) {
        if self.hit(r, action) {
            self.fill(r, RADIUS_ROW, self.p.hover);
        }
        self.text(r.x, center(r).1, r.w - 44., name, self.p.text);
        let track = row(r.right() - 36., center(r).1, 34., 18.);
        controls::switch(
            self.f,
            self.p,
            track,
            if value { 1. } else { 0. },
            self.clip,
        );
    }

    pub(super) fn field(
        &mut self,
        r: Rect,
        field: &mut TextField,
        hint: &str,
        active: bool,
        multiline: bool,
        action: Act,
    ) {
        if !self.visible(r) {
            return;
        }
        self.hit(r, action);
        let a = self.a;
        let mut caret = None;
        self.f.within(self.clip, |f| {
            field_box(a, f, r, a.palette.editor_bg, active, false);
            let area = r.inset(10., if multiline { 8. } else { 0. });
            caret = if multiline {
                let wrap = wrap_area_field(a, f, area.w, field, active);
                draw_area_field(a, f, area, field, wrap, hint, active)
            } else {
                draw_form_field(a, f, area, field, hint, active)
            };
        });
        if active {
            self.cursor = caret;
        }
    }
}
