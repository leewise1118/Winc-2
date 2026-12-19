use super::*;
use crate::app::preview::markdown::laid::{Key, agent_block};
use winc_typeset::Item;

pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>, log: Rect) {
    if log.w < 30. || log.h < 1. {
        return;
    }
    let mut t = std::mem::take(&mut app.conversation.transcript);
    let key = Key {
        width: log.w - 8.,
        base: app.fonts.ui,
        text: app.palette.text,
        background: app.palette.editor_bg,
        images: 0,
        numbers: false,
        tall: log.h,
        bleed: (0., 0.),
        headings: false,
    };
    if t.key != Some(key) {
        t.blocks.clear();
        t.key = Some(key);
    }
    let count = app.conversation.messages.len();
    let size = app.conversation.messages.last().map_or(0, |m| m.1.len());
    if count != t.blocks.len() || size != t.last_size {
        let start = t.blocks.len().saturating_sub(1);
        t.blocks.resize_with(count, Vec::new);
        for i in start..count {
            let md = winc_preview::markdown::parse(&app.conversation.messages[i].1);
            let cache = &mut t.blocks[i];
            cache.truncate(md.blocks.len());
            for (j, (block, hash)) in md.blocks.iter().zip(md.hashes).enumerate() {
                if cache.get(j).is_some_and(|v| v.0 == hash) {
                    continue;
                }
                let copy = match block {
                    winc_preview::markdown::Block::Code { text, .. } => Some(text.clone()),
                    _ => None,
                };
                let entry = (hash, agent_block(app, frame, key, block), copy);
                if j == cache.len() {
                    cache.push(entry)
                } else {
                    cache[j] = entry
                }
            }
        }
        t.last_size = size;
        t.all.clear();
        for (_, b, _) in t.blocks.iter().flatten() {
            t.all.push_str(&b.text);
            t.all.push('\n');
        }
    }
    let mut buttons = Vec::new();
    let choices = (0..count)
        .filter_map(|i| app.conversation.options(i))
        .map(|(_, v)| v.len())
        .sum::<usize>();
    let height = t
        .blocks
        .iter()
        .flatten()
        .map(|(_, b, _)| b.height + 10.)
        .sum::<f32>()
        + count as f32 * 26.
        + choices as f32 * 28.;
    t.max = (height - log.h).max(0.);
    t.top = t.scroll.unwrap_or(t.max).min(t.max);
    t.hits.clear();
    t.copies.clear();
    let mut y = log.y - t.top;
    let mut offset = 0;
    let mut visible = Vec::new();
    for (i, ((user, _), blocks)) in app.conversation.messages.iter().zip(&t.blocks).enumerate() {
        if y > log.y + log.h {
            break;
        }
        if y + 26. > log.y {
            let heading = Rect::new(log.x, y, log.w, 26.);
            let tool = app.conversation.is_tool(i);
            if tool {
                let (location, diff) = app.conversation.tool_links(i);
                let mut x = log.right();
                for (enabled, id, label) in [
                    (diff, "diff", winc_i18n::t!("workspace-agent-diff")),
                    (location, "location", winc_i18n::t!("workspace-agent-open")),
                ] {
                    if enabled {
                        x -= 50.;
                        let r = Rect::new(x, y, 50., 26.).intersect(log);
                        buttons.push((r, id.to_string(), i));
                        ui_text(frame, app, x, r, label, app.palette.accent, r);
                    }
                }
                buttons.push((heading.intersect(log), String::new(), i));
            }
            ui_text(
                frame,
                app,
                log.x,
                heading,
                if *user {
                    winc_i18n::t!("workspace-agent-you")
                } else if tool {
                    winc_i18n::t!("workspace-agent-details")
                } else {
                    "Agent"
                },
                app.palette.accent,
                log,
            );
        }
        y += 26.;
        for (_, b, copy) in blocks {
            if y + b.height >= log.y && y < log.y + log.h {
                visible.clear();
                b.visible(log.y - y, log.y + log.h - y, &mut visible);
                let left = log.x + 4.;
                let at = |r: &Rect| Rect::new(left + r.x, y + r.y, r.w, r.h);
                for &index in &visible {
                    let item = &b.items[index as usize];
                    match item {
                        Item::Text {
                            x,
                            baseline,
                            text,
                            font,
                            color,
                            span,
                            ..
                        } => {
                            if let Some(span) = span {
                                let (a, z) = item.span_y();
                                let mut xx = left + x;
                                for (j, &w) in span.advances.iter().enumerate() {
                                    let n = offset + span.start + j;
                                    let r = Rect::new(xx, y + a, w, z - a);
                                    t.hits.push((r, n, n + 1));
                                    if t.selection
                                        .is_some_and(|(s, e)| (s.min(e)..s.max(e)).contains(&n))
                                    {
                                        frame.rect_clipped(r, 0., app.palette.current_file, log);
                                    }
                                    xx += w;
                                }
                            }
                            text.draw(frame, *font, (left + x, y + baseline), *color, log);
                        }
                        Item::Fill {
                            rect,
                            color,
                            radius,
                        } => frame.rect_clipped(at(rect), *radius, *color, log),
                        Item::Corners { rect, color, radii } => {
                            frame.rect_clipped(at(rect), *radii, *color, log)
                        }
                        Item::Path {
                            strokes,
                            width,
                            color,
                            ..
                        } => {
                            let moved: Vec<_> = strokes
                                .iter()
                                .map(|&s| winc_typeset::shift(s, left, y))
                                .collect();
                            frame.stroke(&moved, *width, *color, log);
                        }
                        _ => {}
                    }
                }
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
            y += b.height + 10.;
        }
        if let Some((id, options)) = app.conversation.options(i) {
            for (index, (label, _)) in options.iter().enumerate() {
                let row = Rect::new(log.x, y, log.w, 26.);
                if y + 26. > log.y && y < log.y + log.h {
                    frame.rect_clipped(row, 4., app.palette.current_file, log);
                    ui_text(frame, app, row.x + 6., row, label, app.palette.accent, log);
                    buttons.push((row.intersect(log), id.to_owned(), index));
                }
                y += 28.;
            }
        }
    }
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
        t.copies.clear();
    }
    app.conversation.buttons = buttons;
    app.conversation.transcript = t;
}
