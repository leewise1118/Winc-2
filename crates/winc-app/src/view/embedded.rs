//! Embedded Markdown with block-local layout reuse and clipped painting.
use super::*;
use crate::app::preview::markdown::laid::{Key, embedded_block};
use winc_preview::markdown::Markdown;
use winc_typeset::{Item, LaidBlock};

pub(crate) type Blocks = Vec<(u64, LaidBlock, Option<String>, f32)>;

pub(super) fn key(app: &App, width: f32, height: f32, previous: Option<Key>) -> Key {
    // During a divider drag, clip the existing layout to the moving viewport.
    // Mouse release and the last animation frame redraw at the final size.
    let (width, height) = match previous {
        Some(old) if app.agent_resizing() => (old.width, old.tall),
        _ => (width, height),
    };
    Key {
        width,
        base: crate::app::preview::markdown::laid::body_size(app),
        text: app.palette.text,
        background: app.palette.editor_bg,
        images: 0,
        numbers: false,
        code_wrap: !app.state.markdown_code_nowrap,
        tall: height,
        bleed: (0., 0.),
        headings: false,
    }
}

pub(super) fn layout(
    app: &mut App,
    frame: &mut Frame<'_>,
    key: Key,
    md: &Markdown,
    cache: &mut Blocks,
    transcript: bool,
) {
    cache.truncate(md.blocks.len());
    for (j, (block, hash)) in md.blocks.iter().zip(md.hashes.iter().copied()).enumerate() {
        let (_, below) = winc_typeset::margins(block, key.base, false);
        let gap = md.blocks.get(j + 1).map_or(below, |next| {
            below.max(winc_typeset::margins(next, key.base, false).0)
        });
        if cache.get(j).is_some_and(|v| v.0 == hash) {
            cache[j].3 = gap;
            continue;
        }
        let copy = match block {
            winc_preview::markdown::Block::Code { text, .. } => Some(text.clone()),
            _ => None,
        };
        let entry = (hash, embedded_block(app, frame, key, block, transcript), copy, gap);
        if j == cache.len() {
            cache.push(entry)
        } else {
            cache[j] = entry
        }
    }
}

pub(super) fn paint(
    frame: &mut Frame<'_>,
    b: &LaidBlock,
    (left, y): (f32, f32),
    log: Rect,
    visible: &mut Vec<u32>,
    mut visit: impl FnMut(&mut Frame<'_>, &Item),
) {
    visible.clear();
    b.visible(log.y - y, log.y + log.h - y, visible);

    let at = |r: &Rect| Rect::new(left + r.x, y + r.y, r.w, r.h);
    for &index in visible.iter() {
        let item = &b.items[index as usize];
        visit(frame, item);
        match item {
            Item::Text {
                x,
                baseline,
                text,
                font,
                color,
                ..
            } => {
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
}

#[derive(Default)]
pub(crate) struct Draft {
    source: String,
    key: Option<Key>,
    blocks: Blocks,
    starts: Vec<usize>,
    hits: Vec<(Rect, usize)>,
    positions: Vec<(usize, usize)>,
    pub(crate) source_extra: f32,
    line_height: f32,
}

impl Draft {
    pub(crate) fn at(&self, x: f32, y: f32, source: &str) -> Option<usize> {
        if source != self.source {
            return None;
        }
        self.hits
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, pos)| *pos)
    }

    pub(super) fn prepare(&mut self, app: &mut App, frame: &mut Frame<'_>, width: f32) {
        self.hits.clear();
        let k = key(app, width.max(1.), 120., self.key);
        let source = app.conversation.input.text();
        if self.key == Some(k) && self.source == source {
            return;
        }
        if self.key != Some(k) {
            self.blocks.clear();
        }
        self.key = Some(k);
        source.clone_into(&mut self.source);
        let md = winc_preview::markdown::parse(source);
        use winc_preview::markdown::Block;
        if !md.blocks.iter().any(|b| match b {
            Block::Paragraph(p) => {
                !p.links.is_empty() || p.runs.iter().any(|run| run.style != Default::default())
            }
            _ => true,
        }) {
            self.blocks.clear();
            self.starts.clear();

            return;
        }
        self.starts = md.ranges.iter().map(|r| r.start).collect();
        layout(app, frame, k, &md, &mut self.blocks, false);
    }

    pub(super) fn inline(
        &mut self,
        wrap: &mut fields::AreaWrap,
        field: &crate::field::TextField,
        focused: bool,
    ) {
        self.positions.clear();
        self.line_height = wrap.line_height;
        if self.blocks.is_empty()
            || !field.selected_text().is_empty()
            || !self.starts.windows(2).all(|pair| pair[0] < pair[1])
        {
            return;
        }
        let active = self
            .starts
            .partition_point(|&start| start <= field.caret())
            .saturating_sub(1);
        let spans = self.starts.iter().enumerate().filter_map(|(i, &start)| {
            if (focused && i == active) || start >= self.source.len() {
                return None;
            }
            let end = self.starts.get(i + 1).copied().unwrap_or(self.source.len());
            let rows = (self.blocks[i].1.height / self.line_height).ceil() as usize;
            Some((i, start, end, rows))
        });
        self.positions = wrap.reserve_blocks(spans, field.caret());
    }

    pub(super) fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, top: f32) {
        let mut visible = Vec::new();
        for &(i, row) in &self.positions {
            let start = self.starts[i];
            let b = &self.blocks[i].1;
            let y = top + row as f32 * self.line_height;
            if y >= area.bottom() {
                break;
            }
            if y + b.height > area.y {
                paint(frame, b, (area.x, y), area, &mut visible, |_, item| {
                    if let Item::Text {
                        x,
                        text,
                        span: Some(span),
                        ..
                    } = item
                    {
                        let (a, z) = item.span_y();
                        let mut left = area.x + x;
                        for (j, &w) in span.advances.iter().enumerate() {
                            if let Some(pos) = span
                                .source_of(text, j)
                                .and_then(|pos| start.checked_add(pos))
                                && self.source.is_char_boundary(pos)
                            {
                                self.hits
                                    .push((Rect::new(left, y + a, w, z - a).intersect(area), pos));
                            }
                            left += w;
                        }
                    }
                });
            }
        }
    }
}
