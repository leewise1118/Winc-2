use super::*;
use crate::app::conversation::tray::Action;
use Action::*;

struct Buttons {
    hits: Vec<(Rect, Action)>,
    mouse: (f32, f32),
}
impl Buttons {
    fn add(&mut self, app: &App, frame: &mut Frame<'_>, r: Rect, title: &str, action: Action) {
        let hot = r.contains(self.mouse.0, self.mouse.1);
        let p = &app.palette;
        let r = r.inset(1., 2.);
        if hot || matches!(action, Decide(..)) {
            frame.rect_clipped(r, 5., if hot { p.current_file } else { p.sidebar_bg }, r);
        }
        let x = r.x + ((r.w - frame.measure(Font::ui(app.fonts.ui), title)) / 2.).max(2.);
        ui_text(
            frame,
            app,
            x,
            r,
            title,
            if hot || matches!(action, Decide(..)) {
                p.accent
            } else {
                p.text
            },
            r,
        );
        self.hits.push((r, action));
    }
}

pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>, log: Rect, input: Rect) {
    let c = &app.conversation;
    let width = (input.w - 68.).max(10.);
    if let Some((request, _, _)) = c.request() {
        let key = (request.row, width, app.fonts.ui);
        if c.tray.wrap_key != Some(key) {
            let wrapped = wrap(frame, app.fonts.ui, &request.command, width);
            app.conversation.tray.wrapped = wrapped;
            app.conversation.tray.wrap_key = Some(key);
        }
    }
    let c = &app.conversation;
    let space = input.y - log.y;
    let h = c.tray_height(space);
    let mut b = Buttons {
        hits: Vec::new(),
        mouse: app.mouse(),
    };
    if h > 0. && input.w >= 100. {
        let y = (input.y - h - 5.).max(log.y);
        let card = c.card_height(space);
        if let Some((request, i, total)) = c.request() {
            let r = Rect::new(input.x, y, input.w, card - 4.).intersect(Rect::new(
                input.x,
                y,
                input.w,
                (input.y - y).max(0.),
            ));
            let p = &app.palette;
            frame.rect_clipped(r, 7., p.tab_fill, r);
            frame.rect_clipped(Rect::new(r.x, r.y + 7., 3., r.h - 14.), 2., p.warning, r);
            let left = r.x + 8.;
            let right = r.right() - 6.;
            let row = |x: f32, w: f32| Rect::new(x, y, w, 28.).intersect(r);
            let mut end = right;
            if total > 1 {
                end -= 90.;
                b.add(
                    app,
                    frame,
                    row(end, 22.),
                    "‹",
                    Request((i + total - 1) % total),
                );
                ui_text(
                    frame,
                    app,
                    end + 23.,
                    row(end + 22., 46.),
                    &format!("{}/{}", i + 1, total),
                    p.text_muted,
                    r,
                );
                b.add(
                    app,
                    frame,
                    row(end + 68., 22.),
                    "›",
                    Request((i + 1) % total),
                );
            }
            let count = c.patch_count(request);
            if count > 0 {
                let index = c.tray.patch % count;
                end -= 68.;
                b.add(
                    app,
                    frame,
                    row(end, 68.),
                    &format!("Diff {}/{}", index + 1, count),
                    Diff(request.row, index),
                );
            }
            end -= 48.;
            b.add(
                app,
                frame,
                row(end, 48.),
                t!("workspace-agent-copy"),
                Copy(request.row),
            );
            let title = row(left, (end - left).max(0.));
            ui_text(
                frame,
                app,
                left,
                title,
                t!("workspace-agent-approval-required"),
                p.warning,
                title,
            );
            let body = Rect::new(left, y + 28., right - left, (r.h - 86.).max(0.)).intersect(r);
            frame.rect_clipped(body, 4., p.sidebar_bg, body);
            let size = app.fonts.ui;
            let lines = if body.h > 60. { 5 } else { 1 };
            let chunks = &c.tray.wrapped;
            let pages = chunks.len().div_ceil(lines).max(1);
            let page = c.tray.page.min(pages - 1);
            for (n, line) in chunks.iter().skip(page * lines).take(lines).enumerate() {
                let line_rect = Rect::new(
                    left + 5.,
                    body.y + n as f32 * body.h / lines as f32,
                    body.w - 52.,
                    body.h / lines as f32,
                );
                mono_label(
                    frame,
                    app,
                    size,
                    (line_rect.x, line_rect),
                    line,
                    p.text,
                    line_rect,
                );
            }
            if chunks.len() > 1 || c.tray.expanded {
                b.add(
                    app,
                    frame,
                    Rect::new(right - 44., body.y, 44., body.h.min(32.)),
                    if c.tray.expanded { "▴" } else { "•••" },
                    Expand,
                );
            }
            let dir = Rect::new(left, body.bottom(), body.w, 24.).intersect(r);
            let mut clip = dir;
            if pages > 1 && (c.tray.expanded || space < 216.) {
                clip.w = (clip.w - 108.).max(0.);
                b.add(
                    app,
                    frame,
                    Rect::new(right - 108., dir.y, 24., dir.h),
                    "‹",
                    Page((page + pages - 1) % pages),
                );
                ui_text(
                    frame,
                    app,
                    right - 82.,
                    dir,
                    &format!("{}/{}", page + 1, pages),
                    p.text_muted,
                    dir,
                );
                b.add(
                    app,
                    frame,
                    Rect::new(right - 24., dir.y, 24., dir.h),
                    "›",
                    Page((page + 1) % pages),
                );
            }
            ui_text(
                frame,
                app,
                left,
                dir,
                &request.directory,
                p.text_muted,
                clip,
            );
            let choices = &request.choices;
            let n = choices.len();
            let max = choices
                .iter()
                .map(|v| frame.measure(Font::ui(size), &v.0) + 16.)
                .fold(0., f32::max);
            let paged = n > 1 && max * n as f32 > body.w;
            let opt = c.tray.option.min(n.saturating_sub(1));
            let button = |x, w| Rect::new(x, dir.bottom(), w, 32.).intersect(r);
            if paged {
                b.add(
                    app,
                    frame,
                    button(left, 28.),
                    "‹",
                    Option((opt + n - 1) % n),
                );
                b.add(
                    app,
                    frame,
                    button(right - 28., 28.),
                    "›",
                    Option((opt + 1) % n),
                );
            }
            for (j, (name, _)) in choices.iter().enumerate() {
                if paged && j != opt {
                    continue;
                }
                let w = body.w / n as f32;
                let rect = if paged {
                    button(left + 28., body.w - 56.)
                } else {
                    button(left + w * j as f32, w)
                };
                let label = if paged {
                    format!("({}/{}) {}", j + 1, n, name)
                } else {
                    name.clone()
                };
                b.add(app, frame, rect, &label, Decide(request.row, j));
            }
        }
        if h > card {
            let rows = c.queue_rows(space);
            let first = c.tray.first.min(c.queue.len().saturating_sub(rows));
            let r = Rect::new(input.x, y + card, input.w, h - card - 2.);
            let p = &app.palette;
            frame.rect_clipped(r, 6., p.tab_fill, r);
            let right = r.right() - 4.;
            let head = |x, w| Rect::new(x, r.y, w, 28.);
            let mut end = right - 32.;
            b.add(app, frame, head(end, 32.), "•••", Menu);
            if rows > 0 && rows < c.queue.len() {
                end -= 56.;
                b.add(
                    app,
                    frame,
                    head(end, 28.),
                    "‹",
                    Shift(first.saturating_sub(1)),
                );
                b.add(app, frame, head(end + 28., 28.), "›", Shift(first + 1));
            }
            let title = head(r.x + 6., end - r.x - 6.);
            ui_text(
                frame,
                app,
                title.x,
                title,
                &format!(
                    "{}  {} · {}",
                    if rows > 0 { "▾" } else { "▸" },
                    if c.steer_failed.is_some() {
                        t!("workspace-agent-steer-failed")
                    } else {
                        t!("workspace-agent-queue")
                    },
                    c.queue.len()
                ),
                p.accent,
                title,
            );
            b.hits.push((title, Fold));
            for (i, q) in c.queue.iter().enumerate().skip(first).take(rows) {
                let sending = c.steering.is_some_and(|(_, id)| id == q.id);
                let failed = c.steer_failed == Some(q.id);
                let insert = c.can_steer() && r.w > 165.;
                let extra = if insert { 56. } else { 0. };
                let row = Rect::new(
                    r.x + 6.,
                    r.y + 28. * (i - first + 1) as f32,
                    (r.w - 90. - extra).max(0.),
                    28.,
                );
                let text = q.blocks[0].lines().next().unwrap_or_default();
                let name = format!(
                    "⠿  {}. {}{}",
                    i + 1,
                    if q.images.is_empty() { "" } else { "📎 " },
                    text
                );
                let name = ellipsize(frame, &name, app.fonts.ui, row.w);
                ui_text(
                    frame,
                    app,
                    row.x,
                    row,
                    &name,
                    if failed { p.warning } else { p.text },
                    row,
                );
                if sending {
                    let wait = Rect::new(right - 80., row.y, 80., 28.);
                    ui_text(
                        frame,
                        app,
                        wait.x,
                        wait,
                        t!("workspace-agent-steering"),
                        p.accent,
                        wait,
                    );
                    continue;
                }
                if insert {
                    b.add(
                        app,
                        frame,
                        Rect::new(right - 136., row.y, 56., 28.),
                        t!("workspace-agent-steer"),
                        Steer(q.id),
                    );
                }
                b.hits.push((row, Move(q.id)));
                b.add(
                    app,
                    frame,
                    Rect::new(right - 80., row.y, 50., 28.),
                    t!("workspace-agent-edit"),
                    Edit(q.id),
                );
                b.add(
                    app,
                    frame,
                    Rect::new(right - 30., row.y, 30., 28.),
                    "×",
                    Remove(q.id),
                );
            }
        }
    }
    app.conversation.tray.hits = b.hits;
}

fn wrap(frame: &mut Frame<'_>, size: f32, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut x = 0.;
    for ch in text.chars() {
        let w = frame.measure(Font::mono(size), ch.encode_utf8(&mut [0; 4]));
        if ch == '\n' || (x + w > width && !line.is_empty()) {
            lines.push(std::mem::take(&mut line));
            x = 0.;
        }
        if ch != '\n' {
            line.push(ch);
            x += w;
        }
    }
    lines.push(line);
    lines
}
