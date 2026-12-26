//! A read-only text layout for both the article pane and paged screen mode.
//! It uses the editor's Markdown parser. Images are represented by their alt
//! text, so opening a knowledge record never fetches a remote resource.
use super::*;
use crate::app::knowledge::Hub;
use std::fmt::Write;
use winc_preview::markdown::{self, Block, Inline};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Heading,
    Text,
    Code,
    Table,
    Header,
    Rule,
}

/// Activities contain plain user text. A pasted code fence, URL or heading
/// should neither swallow the next item nor change the reader's layout.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            escaped.push('\\');
        }
        escaped.push(if matches!(c, '\r' | '\n') { ' ' } else { c });
    }
    escaped
}

fn journal_document(hub: &Hub) -> String {
    let mut doc = String::new();
    let mut day = "";
    for a in hub.activities() {
        if !hub.matches_filter(a) {
            continue;
        }
        if day != a.day {
            day = &a.day;
            let _ = writeln!(doc, "# {day}\n");
        }
        let _ = writeln!(doc, "### {}　{}\n", escape(&a.time), escape(&a.text));
        let mut fields = vec![
            escape(project_name(&hub.data, a.project)),
            format!("日志 #{}", a.id),
        ];
        if !a.task.is_empty() {
            fields.push(escape(&a.task));
        }
        if a.minutes > 0 {
            fields.push(format!(
                "{}{}",
                if a.confirmed { "" } else { "约 " },
                duration(a.minutes)
            ));
        }
        let _ = writeln!(doc, "{}\n", fields.join("　·　"));
        for (label, value) in [
            ("结果", &a.result),
            ("后续", &a.follow_up),
            ("摘要", &a.summary),
        ] {
            if !value.is_empty() {
                let _ = writeln!(doc, "{label}　{}\n", escape(value));
            }
        }
    }
    if doc.is_empty() {
        doc.push_str("当前筛选范围没有工作记录。");
    }
    doc
}

#[derive(Debug)]
struct Line {
    body: Vec<String>,
    indent: f32,
    size: f32,
    kind: Kind,
    quote: bool,
    before: f32,
    height: f32,
    row_end: bool,
    marker: Option<String>,
}

/// Single-document layout. Pointer movement, scrolling and switching between
/// pages only repaint the visible spans. Text, geometry or scale changes reflow.
#[derive(Debug)]
pub(crate) struct ReaderCache {
    body: String,
    size: f32,
    scale: f32,
    width: f32,
    height: f32,
    lines: Vec<Line>,
    pages: Vec<Vec<(usize, f32)>>,
}

impl Line {
    fn bold(&self) -> bool {
        matches!(self.kind, Kind::Heading | Kind::Header)
    }
}

fn plain(s: &Inline) -> String {
    let mut images = s.images.iter();
    let mut parts = s.text.split(markdown::IMAGE_MARK);
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        text.push('[');
        text.push_str(images.next().map_or("图片", |image| image.alt.as_str()));
        text.push(']');
        text.push_str(part);
    }
    text
}

struct Layout<'a, 'b> {
    frame: &'a mut Frame<'b>,
    width: f32,
    base: f32,
    lines: Vec<Line>,
}

impl Layout<'_, '_> {
    fn wrap(&mut self, text: &str, width: f32, font: Font) -> Vec<String> {
        text.split('\n')
            .flat_map(|line| {
                winc_layout::wrap_text(line, width.max(16.), |s| self.frame.measure(font, s))
                    .into_iter()
                    .map(str::to_owned)
            })
            .collect()
    }

    fn text(&mut self, s: &str, x: f32, size: f32, kind: Kind, quote: bool) {
        let style = match kind {
            Kind::Heading => Font::ui(size).bold(),
            Kind::Code => Font::mono(size),
            _ => Font::ui(size),
        };
        let width = self.width - x - if kind == Kind::Code { 16. } else { 0. };
        for (i, text) in self.wrap(s, width, style).into_iter().enumerate() {
            self.lines.push(Line {
                body: vec![text],
                indent: x,
                size,
                kind,
                quote,
                before: if i != 0 {
                    0.
                } else if kind == Kind::Heading {
                    18.
                } else {
                    9.
                },
                height: (size * 1.56).ceil(),
                row_end: true,
                marker: None,
            });
        }
    }

    fn blocks(&mut self, blocks: &[Block], x: f32, quote: bool) {
        let size = self.base;
        let x = x.min(self.width * 0.35);
        for block in blocks {
            match block {
                Block::Paragraph(s) => self.text(&plain(s), x, size, Kind::Text, quote),
                Block::Heading(level, s) => {
                    let scale = match level {
                        1 => 1.8,
                        2 => 1.42,
                        3 => 1.18,
                        _ => 1.07,
                    };
                    self.text(&plain(s), x, size * scale, Kind::Heading, quote);
                }
                Block::Code { text, .. } | Block::Math(text, _) => {
                    self.text(text, x, size * 0.9, Kind::Code, quote);
                }
                Block::List(start, items) => {
                    for (i, item) in items.iter().enumerate() {
                        let label = match (item.task, start) {
                            (Some(true), _) => "☑".into(),
                            (Some(false), _) => "☐".into(),
                            (None, Some(n)) => format!("{}.", n.saturating_add(i as u64)),
                            _ => "•".into(),
                        };
                        let at = self.lines.len();
                        self.blocks(&item.blocks, x + size * 1.92, quote);
                        if let Some(line) = self.lines.get_mut(at) {
                            line.before = 4.;
                            line.marker = Some(label);
                        }
                    }
                }
                Block::Quote(_, blocks) => self.blocks(blocks, x + 18., true),
                Block::Footnote(_, blocks) => self.blocks(blocks, x + 12., quote),
                Block::Details {
                    summary, blocks, ..
                } => {
                    self.text(&plain(summary), x, size, Kind::Heading, quote);
                    self.blocks(blocks, x + 12., quote);
                }
                Block::Rule(_) => self.text("", x, size, Kind::Rule, quote),
                Block::Table(_, rows, has_header) => {
                    let count = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    let width = (self.width - x) / count as f32;
                    for (i, row) in rows.iter().enumerate() {
                        let header = i == 0 && *has_header;
                        let font = if header {
                            Font::ui(size).bold()
                        } else {
                            Font::ui(size)
                        };
                        let cells: Vec<_> = row
                            .iter()
                            .map(|c| self.wrap(&plain(c), width - 16., font))
                            .collect();
                        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
                        for part in 0..height {
                            self.lines.push(Line {
                                body: (0..count)
                                    .map(|j| {
                                        cells
                                            .get(j)
                                            .and_then(|c| c.get(part))
                                            .cloned()
                                            .unwrap_or_default()
                                    })
                                    .collect(),
                                indent: x,
                                size,
                                kind: if header { Kind::Header } else { Kind::Table },
                                quote,
                                before: if i == 0 && part == 0 { 10. } else { 0. },
                                height: (size * 1.8).ceil(),
                                row_end: part + 1 == height,
                                marker: None,
                            });
                        }
                    }
                }
            }
        }
    }
}

/// Each page holds indices into the same document. A repeated table header
/// therefore always matches the source header, even after a font change.
fn pages(lines: &[Line], height: f32) -> Vec<Vec<(usize, f32)>> {
    let mut pages = vec![Vec::new()];
    let mut top = 0.;
    let mut header = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.kind != Kind::Table && (line.kind != Kind::Header || line.before > 0.) {
            header.clear();
        }
        let mut needed = line.height;
        if matches!(line.kind, Kind::Heading | Kind::Header) {
            for next in &lines[i + 1..] {
                needed += next.before + next.height;
                if next.kind != line.kind || needed > height {
                    break;
                }
            }
        }
        if needed > height {
            needed = line.height;
        }
        if top > 0. && top + line.before + needed > height {
            pages.push(Vec::new());
            top = 0.;
            if line.kind == Kind::Table {
                let head_height: f32 = header.iter().map(|&j: &usize| lines[j].height).sum();
                if head_height + line.height <= height {
                    for &j in &header {
                        pages.last_mut().unwrap().push((j, top));
                        top += lines[j].height;
                    }
                }
            }
        }
        if line.kind == Kind::Header {
            header.push(i);
        }
        if top > 0. {
            top += line.before;
        }
        pages.last_mut().unwrap().push((i, top));
        top += line.height;
    }
    pages
}

impl Ui<'_, '_> {
    pub(super) fn reader(&mut self) -> usize {
        let k = &self.a.knowledge;
        self.p = if k.reader_light {
            &WINC_DAY
        } else {
            &WINC_NIGHT
        };
        let p = self.p;
        let screen = self.a.layout.window;
        self.fill(screen, 0., p.editor_bg);
        let width = [790.0f32, 620., 1024.][k.reader_width % 3].min((screen.w - 58.).max(100.));
        let top = if k.reader_journal { 65. } else { 36. };
        let h = (screen.h - 69. - top).max(50.);
        let size = if k.reader_size > 0 {
            k.reader_size.clamp(12, 32) as f32
        } else {
            16.
        };
        let body = Rect::new(((screen.w - width) / 2.).round(), top, width, h);
        if k.reader_journal {
            let cy = 28.;
            let (start, end) = k.interval();
            let date = if start == end {
                start
            } else {
                format!("{start} 至 {end}")
            };
            self.segments(
                row(body.right() - 112., cy, 112., 28.),
                [
                    ("日", Act::Period(0)),
                    ("周", Act::Period(1)),
                    ("月", Act::Period(2)),
                ],
                k.period,
            );
            self.tool(body.x + 14., cy, Icon::ChevronLeft, Act::Step(-1));
            self.tool(body.x + 46., cy, Icon::ChevronRight, Act::Step(1));
            self.text(body.x + 70., cy, width - 190., &date, p.text_muted);
            self.rule(body.x, cy + 24., width);
        }
        self.clip = body;
        let count = if k.reader_journal {
            self.markdown(body, &journal_document(k), size, Some(k.reader_page))
                .1
        } else if let Some(article) = k.data.article(k.article) {
            self.markdown(body, &article.body, size, Some(k.reader_page))
                .1
        } else {
            1
        };
        self.clip = screen;
        let y = screen.bottom() - 28.;
        let x = (screen.w / 2.).round();
        self.rule(body.x, y - 27., body.w);
        self.tool(x - 62., y, Icon::ChevronLeft, Act::ReaderPage(-1));
        self.centered(
            row(x - 46., y, 92., 28.),
            &format!("{} / {count}", (k.reader_page + 1).min(count)),
            p.text_muted,
        );
        self.tool(x + 62., y, Icon::ChevronRight, Act::ReaderPage(1));
        let left = if width < 500. { 12. } else { body.x };
        if screen.w > 406. {
            self.tool(left + 12., y, Icon::Minus, Act::ReaderSize(-1));
            self.centered(
                row(left + 26., y, 29., 28.),
                &format!("{size}"),
                p.text_muted,
            );
            self.tool(left + 69., y, Icon::Plus, Act::ReaderSize(1));
        }
        let right = screen.w - left;
        let previous = if k.reader_journal {
            Page::Log
        } else {
            Page::Article
        };
        self.tool(right - 13., y, Icon::Close, Act::Page(previous));
        self.tool(
            right - 47.,
            y,
            if k.reader_light {
                Icon::Moon
            } else {
                Icon::Sun
            },
            Act::ReaderTheme,
        );
        if screen.w > 451. {
            self.tool(right - 84., y, Icon::Compare, Act::ReaderWidth);
        }
        count
    }

    pub(super) fn markdown(
        &mut self,
        area: Rect,
        body: &str,
        size: f32,
        page: Option<usize>,
    ) -> (f32, usize) {
        let app = self.a;
        let mut cache = app.knowledge.reader_cache.borrow_mut();
        let height = if page.is_some() {
            area.h
        } else {
            f32::INFINITY
        };
        let scale = self.f.scale();
        if cache.as_ref().is_none_or(|c| {
            c.size != size
                || c.width != area.w
                || c.height != height
                || c.scale != scale
                || c.body != body
        }) {
            let doc = markdown::parse(body);
            let mut layout = Layout {
                frame: self.f,
                width: area.w,
                base: size,
                lines: vec![],
            };
            layout.blocks(&doc.blocks, 0., false);
            let lines = layout.lines;
            let pages = pages(&lines, height);
            *cache = Some(ReaderCache {
                body: body.into(),
                size,
                scale,
                width: area.w,
                height,
                lines,
                pages,
            });
        }
        let ReaderCache { pages, lines, .. } = cache.as_ref().unwrap();
        let current = page.unwrap_or_default().min(pages.len() - 1);
        let spans = &pages[current];
        let bottom = spans
            .last()
            .map_or(area.y, |(i, y)| area.y + y + lines[*i].height);
        let first = spans.partition_point(|(i, y)| area.y + y + lines[*i].height <= self.clip.y);
        for &(i, offset) in &spans[first..] {
            if area.y + offset >= self.clip.bottom() {
                break;
            }
            let line = &lines[i];
            let r = Rect::new(
                area.x + line.indent,
                area.y + offset,
                area.w - line.indent,
                line.height,
            );
            if !self.visible(r) {
                continue;
            }
            if line.quote {
                self.fill(Rect::new(r.x - 13., r.y, 3., r.h), 1., self.p.accent);
            }
            match line.kind {
                Kind::Header | Kind::Table => {
                    if line.bold() {
                        self.fill(r, 0., self.p.group_bg);
                    }
                    let width = r.w / line.body.len() as f32;
                    for (j, cell) in line.body.iter().enumerate() {
                        let x = r.x + j as f32 * width;
                        self.type_at(
                            Rect::new(x + 8., r.y, width - 16., r.h),
                            cell,
                            line.size,
                            line.bold(),
                            self.p.text,
                        );
                        self.fill(Rect::new(x, r.y, 1., r.h), 0., self.p.border);
                    }
                    self.fill(Rect::new(r.right() - 1., r.y, 1., r.h), 0., self.p.border);
                    if line.row_end {
                        self.rule(r.x, r.bottom() - 1., r.w);
                    }
                }
                Kind::Rule => self.rule(r.x, center(r).1, r.w),
                Kind::Code => {
                    self.fill(r, 0., self.p.group_bg);
                    self.f.text(
                        Font::mono(line.size),
                        (r.x + 8., ui_baseline(self.a, r, line.size)),
                        &line.body[0],
                        self.p.syntax_type,
                        r.intersect(self.clip),
                    );
                }
                _ => {
                    if let Some(label) = &line.marker {
                        self.type_at(
                            Rect::new(r.x - line.size * 1.9, r.y, line.size * 1.85, r.h),
                            label,
                            line.size,
                            false,
                            self.p.accent,
                        );
                    }
                    self.type_at(
                        r,
                        &line.body[0],
                        line.size,
                        line.bold(),
                        if line.quote {
                            self.p.text_muted
                        } else {
                            self.p.text
                        },
                    );
                }
            }
        }
        (bottom, pages.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn paginate(kinds: &[Kind], height: f32) -> Vec<Vec<usize>> {
        let lines: Vec<_> = kinds
            .iter()
            .map(|&kind| Line {
                body: vec![],
                indent: 0.,
                size: 12.,
                kind,
                quote: false,
                before: 0.,
                height: 10.,
                row_end: true,
                marker: None,
            })
            .collect();
        pages(&lines, height)
            .into_iter()
            .map(|p| p.into_iter().map(|(i, _)| i).collect())
            .collect()
    }

    #[test]
    fn keeps_heading_with_first_line() {
        use Kind::*;
        assert_eq!(
            paginate(&[Text, Text, Heading, Text], 30.),
            vec![vec![0, 1], vec![2, 3]]
        );
    }

    #[test]
    fn repeats_table_headers_only_inside_table() {
        use Kind::*;
        assert_eq!(
            paginate(&[Header, Table, Table, Table, Table, Text], 30.),
            vec![vec![0, 1, 2], vec![0, 3, 4], vec![5]]
        );
    }
}
