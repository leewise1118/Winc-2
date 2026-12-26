use super::embedded;
use super::*;
use winc_typeset::Item;

// Spread a burst over a short interval. Never hold back the first character
// or leave a backlog when frames are slow. Offsets are UTF-8 byte indices.
fn reveal(text: &str, shown: usize, elapsed: f32, age: f32) -> usize {
    let remaining = 0.080 - age;
    if remaining <= 0. || shown >= text.len() || !text.is_char_boundary(shown) {
        return text.len();
    }
    let step = ((text.len() - shown) as f32 * elapsed / (remaining + elapsed)).ceil() as usize;
    let mut end = (shown + step.max(1)).min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    end
}

#[test]
fn agent_reveal_advances_on_utf8_boundaries_and_flushes() {
    let text = "你好🌍 abcdefghijklmnopqrstuvwxyz";
    let first = reveal(text, 0, 0.016, 0.);
    assert!(first > 0 && first < text.len() && text.is_char_boundary(first));
    let next = reveal(text, first, 0.016, 0.016);
    assert!(next > first && text.is_char_boundary(next));
    assert_eq!(reveal(text, next, 0.016, 0.081), text.len());
    assert_eq!(reveal("好", 0, 0., 0.), 3);
}

const TURN_GAP: f32 = 21.;

fn starts_turn(messages: &[(bool, String)], i: usize) -> bool {
    i > 0 && messages[i].0 && !messages[i - 1].0
}

#[test]
fn agent_separator_only_after_reply() {
    let messages = [true, false, false, true, true].map(|user| (user, String::new()));
    assert_eq!(
        (0..messages.len())
            .filter(|&i| starts_turn(&messages, i))
            .collect::<Vec<_>>(),
        [3]
    );
}

fn active_heading(app: &App, frame: &mut Frame<'_>, heading: Rect, log: Rect) {
    let clip = heading.intersect(log);
    let p = &app.palette;
    let c = &app.conversation;
    let seconds = if app.animations_on() {
        c.turn_clock.map_or(0., |at| at.elapsed().as_secs_f32())
    } else {
        0.
    };
    icons::agent_pulse(
        frame,
        (heading.x + 9., center(heading).1),
        seconds,
        p.accent,
        clip,
    );
    let mut x = heading.x + 21.;
    let sweep = (seconds % 2.4) * 4. - 2.;
    for (i, ch) in ["A", "g", "e", "n", "t"].iter().enumerate() {
        let intensity = (1. - (sweep - i as f32).abs() / 1.7).max(0.) * 0.65;
        let mix = |a: f32, b: f32| a + (b - a) * intensity;
        let color = Color {
            r: mix(p.accent.r, p.text.r),
            g: mix(p.accent.g, p.text.g),
            b: mix(p.accent.b, p.text.b),
            a: p.accent.a,
        };
        x = ui_text(frame, app, x, heading, ch, color, clip);
    }
    let status = format!("  \u{b7}  {}", c.progress_text());
    if x + frame.measure(Font::ui(app.fonts.ui - 1.), &status) <= heading.right() {
        label(
            frame,
            app,
            app.fonts.ui - 1.,
            (x, heading),
            &status,
            p.text_muted,
            clip,
        );
    }
}

pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>, log: Rect) {
    if log.w < 30. || log.h < 1. {
        return;
    }
    let mut t = std::mem::take(&mut app.conversation.transcript);
    // Composer height and permission bars change without resizing the window.
    let mut key = embedded::key(app, log.w - 8., app.layout.editor.h, t.key);
    key.images = app.preview.markdown.images_version;
    let reflow = t.key != Some(key);
    let anchor = t.scroll.and_then(|top| {
        let i = t.ends.partition_point(|end| end.y <= top);
        let before = if i == 0 { 0. } else { t.ends[i - 1].y };
        t.ends
            .get(i)
            .map(|end| (i, (top - before) / (end.y - before)))
    });
    if reflow {
        t.blocks.clear();
        t.key = Some(key);
    }
    let count = app.conversation.messages.len();
    let now = std::time::Instant::now();
    let elapsed = t
        .last_frame
        .replace(now)
        .map_or(1. / 60., |at| (now - at).as_secs_f32());
    let live = app.conversation.busy && app.animations_on() && t.scroll.is_none();
    let tail = app
        .conversation
        .messages
        .last()
        .map_or("", |m| m.1.as_str());
    let mut size = tail.len();
    t.animating = false;
    if live
        && app.conversation.streaming
        && let Some(at) = t.delta_at
    {
        let shown = if count == t.last_count {
            t.last_size
        } else {
            0
        };
        size = reveal(tail, shown, elapsed.min(0.032), (now - at).as_secs_f32());
        t.animating = size < tail.len();
    }
    let mode = app.agent_sidebar.detail;
    if count != t.blocks.len() || count != t.ends.len() || mode != t.detail {
        let rows = app.conversation.activity_rows(mode);
        // Appending a call can change the heading of an earlier group.
        if let Some(i) = t
            .activity
            .iter()
            .find_map(|(i, old)| (rows.get(i) != Some(old)).then_some(*i))
        {
            t.blocks.truncate(i);
        }
        t.detail = mode;
        t.activity = rows;
    }
    if count != t.blocks.len() || count != t.ends.len() || size != t.last_size {
        // The former tail may still have unrevealed characters when a new message arrives.
        let start = t.blocks.len().min(count).saturating_sub(1);
        t.blocks.resize_with(count, Vec::new);
        t.ends.truncate(start);
        let mut end = t.ends.last().copied().unwrap_or_default();
        t.all.truncate(end.bytes);
        t.paths.truncate(end.paths);
        for i in start..count {
            let (user, text) = &app.conversation.messages[i];
            if *user {
                end.prompt = end.y;
                if starts_turn(&app.conversation.messages, i) {
                    end.y += TURN_GAP;
                }
            }
            let detail;
            let source = if let Some(row) = t.activity.get(&i) {
                end.y += row.height();
                if !row.open {
                    t.blocks[i].clear();
                    t.ends.push(end);
                    continue;
                }
                detail = app.conversation.activity_detail(i);
                &detail
            } else {
                end.y += 26.;
                if i + 1 == count { &text[..size] } else { text }
            };
            let md = winc_preview::markdown::parse(source);
            embedded::layout(app, frame, key, &md, &mut t.blocks[i], true);
            for j in 0..t.blocks[i].len() {
                t.index_paths(i, j, end.chars);
                let b = &t.blocks[i][j].1;
                end.chars += b.chars + 1;
                end.y += b.height + t.blocks[i][j].3;
                t.all.push_str(&b.text);
                t.all.push('\n');
            }
            end.bytes = t.all.len();
            end.paths = t.paths.len();
            t.ends.push(end);
        }
        if reflow
            && let Some((i, fraction)) = anchor
            && let Some(end) = t.ends.get(i)
        {
            let before = if i == 0 { 0. } else { t.ends[i - 1].y };
            t.scroll = Some(before + fraction * (end.y - before));
        }
        t.last_count = count;
        t.last_size = size;
    }
    let mut buttons = Vec::new();
    let end = t.ends.last().copied().unwrap_or_default();
    let pulse = app.conversation.show_pulse();
    let reply = app.conversation.active_reply;
    let pending = pulse && reply.is_none();
    // Reserve the first heading before any text arrives, outside the Markdown cache.
    t.max = (end.y + if pending { 26. } else { 0. } - log.h).max(0.);
    t.last_prompt = end.prompt.min(t.max);
    if let Some(row) = t.seek_message.take()
        && row < t.ends.len()
    {
        // A journal link is in transcript coordinates. Resolve it after reflow
        // so changes in the panel width or font do not shift the destination.
        let top = row.checked_sub(1).map_or(0., |i| t.ends[i].y);
        t.scroll = Some(top.min(t.max));
    }
    let gap = t.max - t.top;
    if live && gap > 0.5 && gap < log.h {
        t.top = t.max - gap * (-elapsed * 28.).exp();
        t.animating = true;
    } else {
        t.top = t.scroll.unwrap_or(t.max).min(t.max);
    }
    t.links.clear();
    t.hits.clear();
    t.copies.clear();
    let first = t.ends.partition_point(|end| end.y <= t.top);
    let before = first.checked_sub(1).map(|i| t.ends[i]).unwrap_or_default();
    let mut y = log.y + before.y - t.top;
    let mut offset = before.chars;
    let mut visible = Vec::new();
    let mut shown = Vec::new();
    let mut wanted = Vec::new();
    for i in first..count {
        if y >= log.bottom() {
            break;
        }
        let user = &app.conversation.messages[i].0;
        if starts_turn(&app.conversation.messages, i) {
            let line = Rect::new(log.x, (y + (TURN_GAP - 1.) / 2.).round(), log.w, 1.);
            frame.rect_clipped(line, 0., app.palette.border, log);
            y += TURN_GAP;
        }
        let blocks = &t.blocks[i];
        if let Some(activity) = t.activity.get(&i) {
            for (text, group) in [(&activity.group, true), (&activity.title, false)] {
                let Some(text) = text else { continue };
                let rect = Rect::new(log.x, y, log.w, 24.);
                y += 24.;
                if rect.bottom() <= log.y || rect.y >= log.bottom() {
                    continue;
                }
                let mut right = rect.right();
                if !group {
                    let (location, diff) = app.conversation.tool_links(i);
                    for (enabled, id, title) in [
                        (diff, "diff", winc_i18n::t!("workspace-agent-diff")),
                        (location, "location", winc_i18n::t!("workspace-agent-open")),
                    ] {
                        if enabled {
                            right -= 48.;
                            let r = Rect::new(right, rect.y, 48., 24.).intersect(log);
                            buttons.push((r, id.into(), i));
                            ui_text(frame, app, right, rect, title, app.palette.accent, r);
                        }
                    }
                }
                let left = rect.x
                    + if !group
                        && mode == crate::app::conversation::Detail::Compact
                        && !activity.reasoning
                    {
                        12.
                    } else {
                        3.
                    };
                let clip = Rect::new(left, rect.y, (right - left).max(0.), 24.).intersect(log);
                let size = (app.fonts.ui - 1.).max(10.);
                let text = ellipsize(frame, text, size, clip.w);
                let (mx, my) = app.mouse();
                let color = if !group && activity.failed {
                    app.palette.warning
                } else if clip.contains(mx, my) {
                    app.palette.accent
                } else {
                    app.palette.text_muted
                };
                label(frame, app, size, (left, rect), &text, color, clip);
                buttons.push((clip, if group { "group".into() } else { String::new() }, i));
            }
            if !activity.open {
                continue;
            }
        } else {
            if y + 26. > log.y {
                let heading = Rect::new(log.x, y, log.w, 26.);
                let r = Rect::new(log.right() - 56., y, 56., 26.).intersect(log);
                let (id, title) = if *user {
                    ("edit", winc_i18n::t!("workspace-agent-edit"))
                } else {
                    ("copy", winc_i18n::t!("workspace-agent-copy"))
                };
                buttons.push((r, id.into(), i));
                ui_text(frame, app, r.x, r, title, app.palette.accent, log);
                if pulse && reply == Some(i) && !*user {
                    active_heading(
                        app,
                        frame,
                        Rect::new(log.x, y, (log.w - 60.).max(0.), 26.),
                        log,
                    );
                } else {
                    ui_text(
                        frame,
                        app,
                        log.x,
                        heading,
                        if *user {
                            winc_i18n::t!("workspace-agent-you")
                        } else {
                            "Agent"
                        },
                        app.palette.accent,
                        log,
                    );
                }
            }
            y += 26.;
        }
        let patch = app.conversation.has_patch(i);
        for (_, b, copy, gap) in blocks {
            if y + b.height >= log.y && y < log.y + log.h {
                let left = log.x + 4.;
                embedded::paint(
                    frame,
                    b,
                    (left, y),
                    log,
                    &mut visible,
                    |frame, item| match item {
                        Item::Image { rect, path, .. } => {
                            use crate::app::preview::markdown::ImageSlot;
                            let r = Rect::new(left + rect.x, y + rect.y, rect.w, rect.h);
                            let hit = r.intersect(log);
                            if hit.w <= 0. || hit.h <= 0. { return; }
                            let scale = frame.scale();
                            let size = ((r.w * scale).round() as u32, (r.h * scale).round() as u32);
                            let md = &app.preview.markdown;
                            if let Some(ImageSlot::Ready { pixels, .. }) = md.images.get(path) {
                                if let Some(px) = pixels.iter().find(|px| (px.width, px.height) == size) {
                                    frame.pixels((r.x, r.y), px.width, px.height, &px.rgba, log);
                                } else {
                                    wanted.push((path.clone(), size));
                                }
                                shown.push(path.clone());
                                if let Some(url) = md.urls.get(path)
                                    && !winc_preview::image::is_data_url(url)
                                {
                                    t.links.push((hit, url.as_str().into()));
                                }
                            }
                        }
                        Item::Link { rect, url, .. } => {
                            let r = Rect::new(left + rect.x, y + rect.y, rect.w, rect.h);
                            t.links.push((r.intersect(log), url.clone()))
                        }
                        Item::Text {
                            x,
                            span: Some(span),
                            ..
                        } => {
                            let (a, z) = item.span_y();
                            if patch && copy.is_some() {
                                let start = b
                                    .text
                                    .char_indices()
                                    .nth(span.start)
                                    .map_or(b.text.len(), |(i, _)| i);
                                let line =
                                    &b.text[b.text[..start].rfind('\n').map_or(0, |i| i + 1)..];
                                let shade = match line.as_bytes().first() {
                                    Some(b'+') => Some(app.palette.diff_added),
                                    Some(b'-') => {
                                        let mut shade = app.palette.diff_deleted;
                                        shade.line = app.palette.error.alpha(0.12);
                                        shade.mark = app.palette.error;
                                        Some(shade)
                                    }
                                    _ => None,
                                };
                                if let Some(shade) = shade {
                                    frame.rect_clipped(
                                        Rect::new(left, y + a, log.w - 8., z - a),
                                        0.,
                                        shade.line,
                                        log,
                                    );
                                    frame.rect_clipped(
                                        Rect::new(left, y + a, 3., z - a),
                                        0.,
                                        shade.mark,
                                        log,
                                    );
                                }
                            }
                            let mut xx = left + x;
                            for (j, &w) in span.advances.iter().enumerate() {
                                let n = offset + span.start + j;
                                let r = Rect::new(xx, y + a, w, z - a);
                                t.hits.push((r, n, n + 1));
                                if t.selection
                                    .is_some_and(|(s, e)| (s.min(e)..s.max(e)).contains(&n))
                                {
                                    frame.rect_clipped(r, 0., app.palette.selection, log);
                                }
                                xx += w;
                            }
                        }
                        _ => {}
                    },
                );
                if let Some(code) = copy {
                    let r = Rect::new(log.right() - 50., y, 50., 22.).intersect(log);
                    ui_text(
                        frame,
                        app,
                        r.x,
                        r,
                        winc_i18n::t!("workspace-agent-copy"),
                        app.palette.accent,
                        log,
                    );
                    t.copies.push((r, code.clone()));
                }
            }
            offset += b.chars + 1;
            y += b.height + gap;
        }
    }
    if pending {
        let top = log.y + end.y - t.top;
        if top < log.bottom() && top + 26. > log.y {
            active_heading(app, frame, Rect::new(log.x, top, log.w, 26.), log);
        }
    }
    let missing: Vec<_> = wanted.iter().map(|(path, _)| path.clone()).collect();
    for (path, size) in wanted {
        app.request_markdown_pixels(&path, size);
    }
    app.release_markdown_images(&shown, &missing);
    let c = &app.conversation;
    if c.expanded || c.approval.is_some() {
        let detail = if c.approval.is_some() {
            c.status.clone()
        } else {
            format!("{}\n{}", c.status, c.diagnostics)
        };
        let mut field = crate::field::TextField::multiline();
        field.set_text(&detail);
        let wrap = wrap_area_field(app, frame, log.w, &mut field, false);
        frame.rect_clipped(log, 4., app.palette.editor_bg, log);
        draw_area_field(app, frame, log, &mut field, wrap, "", false);
        buttons.clear();
        t.hits.clear();
        t.links.clear();
        t.copies.clear();
    }
    app.conversation.buttons = buttons;
    app.conversation.transcript = t;
}
