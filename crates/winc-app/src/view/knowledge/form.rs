use super::*;
use crate::app::knowledge::Form;

fn choice_rows(count: usize, cursor: usize, capacity: usize) -> std::ops::Range<usize> {
    let shown = capacity.min(count);
    let start = cursor.saturating_sub(shown / 2).min(count - shown);
    start..start + shown
}

#[test]
fn choice_rows_follow_the_cursor_in_short_and_long_lists() {
    assert_eq!(choice_rows(0, 0, 4), 0..0);
    assert_eq!(choice_rows(2, 1, 4), 0..2);
    for capacity in 1..=12 {
        for cursor in 0..100 {
            let rows = choice_rows(100, cursor, capacity);
            assert_eq!(rows.len(), capacity);
            assert!(rows.contains(&cursor) && rows.end <= 100);
        }
    }
}

impl Ui<'_, '_> {
    pub(super) fn choice_list(&mut self) {
        let Some(choices) = self.a.knowledge.choices.as_ref() else {
            return;
        };
        let p = self.p;
        let screen = self.a.layout.window;
        let count = choices.options.len();
        let cursor = choices.cursor.min(count.saturating_sub(1));
        let line = if screen.h < 270. { 30. } else { 35. };
        let capacity = ((screen.h - 78.) / line).floor().clamp(1., 12.) as usize;
        let rows = choice_rows(count, cursor, capacity);
        let width = (screen.w - 32.).clamp(1., 420.);
        let height = 54. + line * rows.len().max(1) as f32;
        let card = Rect::new(
            ((screen.w - width) * 0.5).round(),
            ((screen.h - height) * 0.5).round(),
            width,
            height,
        );
        // Only the popup can receive input. Its scroll position follows the
        // keyboard cursor and does not disturb the form's own scroll offset.
        self.hits.clear();
        self.cursor = None;
        self.areas = [Rect::default(); 3];
        self.clip = screen;
        self.hit(screen, Act::DismissChoice);
        self.f.rect(screen, p.scrim);
        draw_card(self.f, p, card, RADIUS_CARD, p.popup_bg);
        let y = card.y + 22.;
        self.title(card.x + 16., y, width - 134., 15., &choices.title);
        if count > rows.len() {
            self.small(
                card.right() - 112.,
                y,
                70.,
                &format!("{} / {count}", cursor + 1),
                p.text_muted,
            );
        }
        self.tool(card.right() - 21., y, Icon::Close, Act::DismissChoice);
        self.rule(card.x + 10., card.y + 42., width - 20.);
        let top = card.y + 46.;
        if rows.is_empty() {
            self.centered(
                row(card.x, top + line / 2., width, line),
                "暂无可选项",
                p.text_muted,
            );
        }
        let first = rows.start;
        let track = Rect::new(card.right() - 7., top, 4., rows.len() as f32 * line);
        for index in rows {
            let cy = top + (index - first) as f32 * line + line * 0.5;
            let r = row(card.x + 8., cy, width - 19., line);
            let hover = self.hit(r, Act::Choose(index));
            let active = index == cursor;
            if active || hover {
                self.fill(
                    r.inset(0., 1.),
                    RADIUS_ROW,
                    if active { p.selected } else { p.hover },
                );
            }
            if active {
                self.icon(r.x + 15., cy, Icon::Check, p.accent);
            }
            self.text(r.x + 32., cy, r.w - 41., &choices.options[index], p.text);
        }
        if let Some(thumb) = scrollbar_thumb(track, first as f32 * line, count as f32 * line) {
            self.fill(thumb, 2., p.scrollbar);
        }
    }

    /// Work kind accepts free typing and a selection from the same field.
    fn with_kind_picker(&mut self, mut r: Rect, action: &Act, index: usize) -> Rect {
        if r.w >= 72. && matches!((action, index), (Act::NewProject, 1) | (Act::Edit(_), 4)) {
            let arrow = row(r.right() - 30., center(r).1, 30., r.h.min(30.));
            r.w -= 34.;
            if self.visible(arrow) {
                let hovered = self.hit(arrow, Act::PickKind);
                self.fill(
                    arrow,
                    RADIUS_ROW,
                    if hovered {
                        self.p.selected
                    } else {
                        self.p.hover
                    },
                );
                icons::chevron(
                    self.f,
                    center(arrow),
                    7.,
                    icons::Direction::Down,
                    if hovered {
                        self.p.accent
                    } else {
                        self.p.text_muted
                    },
                    self.clip,
                );
            }
        }
        r
    }

    /// Zoom can reduce the available area below the normal window minimum.
    /// Keep the focused input and its submit button together in this case.
    pub(super) fn short_form(&mut self, form: &mut Form) {
        let screen = self.a.layout.window;
        let p = self.p;
        let width = (screen.w - 8.).clamp(1., 580.);
        let height = (screen.h - 8.).clamp(1., 270.);
        let card = Rect::new(
            (screen.w - width) * 0.5,
            (screen.h - height) * 0.5,
            width,
            height,
        );
        let x = card.x + 9.;
        let w = (width - 18.).max(0.);
        self.f.rect(screen, p.scrim);
        draw_card(self.f, p, card, RADIUS_CARD, p.popup_bg);
        let cy = card.bottom() - 23.;
        let submit = w.min(104.);
        let count = form.fields.len();
        let i = form.focus.min(count.saturating_sub(1));
        let mut y = card.y + 7.;
        if height >= 125. {
            let r = row(x + w - 120., y + 12., 120., 26.);
            let project = matches!(
                form.action,
                Act::Quick | Act::Edit(_) | Act::NewArticle | Act::EditArticle(_)
            );
            let label = form
                .labels
                .get(i)
                .filter(|s| !s.is_empty())
                .unwrap_or(&form.title);
            let text = if count > 1 {
                format!("{} / {count}   {label}", i + 1)
            } else {
                label.clone()
            };
            if project && w >= 185. {
                let hover = self.hit(r, Act::NoteProject);
                controls::popup_value(
                    self.a,
                    self.f,
                    r,
                    project_name(&self.a.knowledge.data, form.project),
                    false,
                    hover,
                    self.clip,
                );
                self.title(x, y + 12., w - r.w - 5., 14., &text);
            } else {
                self.title(x, y + 12., w, 14., &text);
            }
            y += 32.;
        }
        if height >= 154. && !self.a.knowledge.message.is_empty() {
            self.text(x, y + 10., w, &self.a.knowledge.message, p.error);
            y += 25.;
        }
        let available = cy - 22. - y;
        if let Some(field) = form.fields.get_mut(i)
            && available >= 20.
            && w > 28.
        {
            let multi = form.multiline == Some(i);
            let h = if multi { available } else { available.min(35.) };
            let input = self.with_kind_picker(Rect::new(x, y, w, h), &form.action, i);
            self.field(input, field, "", true, multi, Act::Focus(i));
            if available >= 70. && !multi {
                if form.action == Act::Quick {
                    self.link(row(x, y + 56., 92., 26.), "调整日期", Act::NoteDay);
                    self.link(row(x + 100., y + 56., 78., 26.), "补记昨天", Act::Yesterday);
                } else if form.action == Act::Report {
                    self.link(row(x, y + 56., 115., 26.), "交给 Agent", Act::ReportAgent);
                } else {
                    self.small(x, y + 56., w, &form.hint, p.text_muted);
                }
            }
        }
        if w >= 209. && count > 1 {
            self.tool(
                x + 14.,
                cy,
                Icon::ChevronLeft,
                Act::Focus((i + count - 1) % count),
            );
            self.tool(x + 45., cy, Icon::ChevronRight, Act::Focus((i + 1) % count));
        }
        if w >= 138. {
            self.tool(x + w - submit - 19., cy, Icon::Close, Act::Cancel);
        }
        self.btn(
            row(x + w - submit, cy, submit, 30.),
            &form.submit,
            true,
            Act::Submit,
        );
    }

    pub(super) fn form(&mut self, form: &mut Form) -> f32 {
        let report = form.action == Act::Report;
        let multiline = form.multiline;
        let hint = &form.hint;
        let focus = form.focus;
        let p = self.p;
        let screen = self.a.layout.window;
        let width = (screen.w - 32.).clamp(260., if multiline.is_some() { 720. } else { 568. });
        let font = Font::ui(self.a.fonts.ui);
        let hint_lines = hint
            .lines()
            .map(|s| winc_layout::wrap_text(s, width - 40., |v| self.f.measure(font, v)).len())
            .sum::<usize>();
        let hint_height = (hint_lines as f32 * 22.).max(22.);
        let message = &self.a.knowledge.message;
        let errors: Vec<_> = message
            .lines()
            .flat_map(|s| winc_layout::wrap_text(s, width - 40., |v| self.f.measure(font, v)))
            .take(3)
            .collect();
        let error_height = errors.len() as f32 * 22.;
        let extra_button = if report && width < 382. { 38. } else { 0. };
        let desired: f32 = 123.
            + error_height
            + extra_button
            + hint_height
            + form.labels.len() as f32 * 42.
            + if multiline.is_some() { 144. } else { 0. };
        let height = desired.min(screen.h - 32.).max(150.);
        let card = Rect::new(
            ((screen.w - width) * 0.5).round(),
            ((screen.h - height) * 0.42).round(),
            width,
            height,
        );
        let x = card.x + 20.;
        let w = card.w - 40.;
        let y = card.y + 27.;
        self.f.rect(screen, p.scrim);
        draw_card(self.f, p, card, RADIUS_CARD, p.popup_bg);
        self.icon(x + 8., y, Icon::Edit, p.accent);
        if matches!(
            form.action,
            Act::Edit(_) | Act::NewArticle | Act::EditArticle(_)
        ) {
            let name = project_name(&self.a.knowledge.data, form.project);
            let width = (w * 0.39).min(175.);
            let target = row(x + w - width - 26., y, width, 30.);
            let hover = self.hit(target, Act::NoteProject);
            controls::popup_value(self.a, self.f, target, name, false, hover, self.clip);
            self.title(x + 28., y, w - width - 60., 16., &form.title);
        } else {
            self.title(x + 28., y, w - 56., 16., &form.title);
        }
        self.tool(card.right() - 24., y, Icon::Close, Act::Cancel);
        self.rule(x, y + 23., w);
        for (i, error) in errors.iter().enumerate() {
            self.text(x, card.y + 65. + i as f32 * 22., w, error, p.error);
        }
        let body = Rect::new(
            x - 4.,
            card.y + 56. + error_height,
            w + 8.,
            (card.h - 115. - error_height - extra_button).max(0.),
        );
        let multiline_height = (body.h - 8.).clamp(32., 176.);
        let extra_height = multiline_height - 32.;
        let mut scroll = self.a.knowledge.scroll[1];
        if self.a.knowledge.form_focus != Some(focus) || self.a.knowledge.areas[1].h != body.h {
            let field_top = focus as f32 * 42.
                + if multiline.is_some_and(|index| index < focus) {
                    extra_height
                } else {
                    0.
                };
            let field_bottom = field_top
                + if multiline == Some(focus) {
                    multiline_height + 8.
                } else {
                    40.
                };
            scroll = winc_layout::scroll_to_show(scroll, field_top, field_bottom, body.h);
        }
        let content = form.fields.len() as f32 * 42.
            + if multiline.is_some() {
                extra_height
            } else {
                0.
            }
            + if hint.is_empty() {
                4.
            } else {
                8. + hint_height
            };
        scroll = scroll.clamp(0., (content - body.h).max(0.));
        self.start(1, body);
        let mut top = body.y + 4. - scroll;
        let label_width = if w >= 400. { 110. } else { 76. };
        for (i, (field, name)) in form.fields.iter_mut().zip(&form.labels).enumerate() {
            let multi = multiline == Some(i);
            let h = if multi { multiline_height } else { 32. };
            let offset = if name.is_empty() { 0. } else { label_width };
            self.text(x, top + 16., label_width - 8., name, p.text_muted);
            let input =
                self.with_kind_picker(Rect::new(x + offset, top, w - offset, h), &form.action, i);
            self.field(input, field, "", i == focus, multi, Act::Focus(i));
            top += h + 10.;
        }
        if !hint.is_empty() {
            top = self.paragraph(x, top, w, hint, p.text_muted) + 4.;
        }
        self.finish_at(1, top, scroll);
        let foot = card.bottom() - 31.;
        if report {
            self.btn(
                row(x, foot - extra_button, 115., 30.),
                "交给 Agent",
                false,
                Act::ReportAgent,
            );
        }
        self.btn(
            row(card.right() - 206., foot, 74., 30.),
            "取消",
            false,
            Act::Cancel,
        );
        self.btn(
            row(card.right() - 123., foot, 103., 30.),
            &form.submit,
            true,
            Act::Submit,
        );
        scroll
    }

    pub(super) fn quick_note(
        &mut self,
        fields: &mut [TextField],
        focus: usize,
        project: &str,
        hint: &str,
    ) {
        let p = self.p;
        let screen = self.a.layout.window;
        let width = (screen.w - 32.).clamp(280., 572.);
        let narrow = width < 455.;
        let message = &self.a.knowledge.message;
        let font = Font::ui(self.a.fonts.ui);
        let errors: Vec<_> = message
            .lines()
            .flat_map(|s| winc_layout::wrap_text(s, width - 40., |v| self.f.measure(font, v)))
            .take(3)
            .collect();
        let height = if narrow { 262. } else { 218. } + errors.len() as f32 * 22.;
        let card = Rect::new(
            ((screen.w - width) * 0.5).round(),
            ((screen.h - height) * 0.42).round(),
            width,
            height,
        );
        let x = card.x + 20.;
        let w = card.w - 40.;
        let y = card.y + 28.;
        self.f.rect(screen, p.scrim);
        draw_card(self.f, p, card, RADIUS_CARD, p.popup_bg);
        self.icon(x + 8., y, Icon::Edit, p.accent);
        self.title(x + 28., y, w - 150., 16., "随手记");
        self.small(card.right() - 120., y, 75., "本地草稿", p.text_muted);
        self.tool(card.right() - 24., y, Icon::Close, Act::Cancel);
        self.field(
            Rect::new(x, y + 31., w, 41.),
            &mut fields[0],
            "刚刚做了什么？",
            focus == 0,
            false,
            Act::Focus(0),
        );
        let cy = y + 101.;
        let pw = if narrow {
            w.min(175.)
        } else {
            (w - 289.).min(210.)
        };
        self.icon(x + 9., cy, Icon::Folder, p.text_muted);
        let r = row(x + 20., cy, pw - 20., 30.);
        let hover = self.hit(r, Act::NoteProject);
        controls::popup_value(self.a, self.f, r, project, false, hover, self.clip);
        let cy = cy + if narrow { 42. } else { 0. };
        let dx = if narrow { x } else { x + pw + 10. };
        self.tool(
            if narrow { x + w - 15. } else { dx + 10. },
            if narrow { cy - 42. } else { cy },
            Icon::Calendar,
            Act::NoteDay,
        );
        let dx = dx + if narrow { 0. } else { 26. };
        self.field(
            row(dx, cy, 106., 30.),
            &mut fields[1],
            "日期",
            focus == 1,
            false,
            Act::Focus(1),
        );
        self.field(
            row(dx + 112., cy, 61., 30.),
            &mut fields[2],
            "时间",
            focus == 2,
            false,
            Act::Focus(2),
        );
        self.link(row(x + w - 68., cy, 68., 28.), "补记昨天", Act::Yesterday);
        self.rule(x, cy + 24., w);
        for (i, error) in errors.iter().enumerate() {
            self.text(x, cy + 39. + i as f32 * 22., w, error, p.error);
        }
        let foot = card.bottom() - 32.;
        self.small(
            x,
            foot,
            w - 122.,
            if hint.is_empty() {
                "任务号和时长可以稍后补充。"
            } else {
                hint
            },
            p.text_muted,
        );
        self.btn(
            row(card.right() - 134., foot, 114., 32.),
            "保存   Enter",
            true,
            Act::Submit,
        );
    }
}
