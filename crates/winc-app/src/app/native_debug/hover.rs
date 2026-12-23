//! 暂停时直接向选中栈帧求值。只在正文中查询，移动到卡片后保持原来的目标。
use super::*;
use std::ops::Range;
use winc_core::Lines;
use winc_editor::{Document, DocumentId};

const WINDOW: usize = 256;
const MAX_ROWS: usize = 128;
const MAX_DEPTH: usize = 8;

#[derive(Default)]
pub(crate) struct DebugHover {
    target: Option<Target>,
    body: Option<Json>,
}

#[derive(PartialEq, Eq)]
struct Target {
    doc: DocumentId,
    revision: u64,
    span: Range<usize>,
    expr: String,
}

impl Target {
    fn current(&self, doc: &Document) -> bool {
        (self.doc, self.revision) == (doc.id, doc.revision)
    }
}

fn name(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// 只取指针所在成员及其左侧的访问链；悬停在 foo 时不读取 foo.bar。
fn member(chars: &[char], at: usize) -> Option<(Range<usize>, String)> {
    if at >= chars.len() || !name(chars[at]) {
        return None;
    }
    let mut end = at;
    while end < chars.len() && name(chars[end]) {
        end += 1;
    }
    let mut start = at;
    while start > 0 && name(chars[start - 1]) {
        start -= 1;
    }
    if chars[start].is_ascii_digit() {
        return None;
    }
    let span = start..end;
    while start > 0 {
        let left = &chars[..start];
        let separator = if left.ends_with(&['.']) {
            1
        } else if left.ends_with(&['-', '>']) || left.ends_with(&[':', ':']) {
            2
        } else {
            break;
        };
        let previous = start - separator;
        start = previous;
        while start > 0 && name(chars[start - 1]) {
            start -= 1;
        }
        if start == previous || chars[start].is_ascii_digit() {
            return None;
        }
    }
    Some((span, chars[start..end].iter().collect()))
}

/// 选区优先。拒绝命令、调用和赋值，避免仅移动指针就执行代码。
fn selection_expr(value: &str) -> bool {
    !value.is_empty()
        && !value.contains("++")
        && !value.contains("--")
        && value.chars().all(|c| name(c) || " .->:[]*&+/%".contains(c))
}

fn target(doc: &Document, at: usize) -> Option<Target> {
    let (line, col) = doc.text().pos_to_line_col(at);
    let line_start = doc.text().line_start(line);
    let content = doc.text().line_content(line);
    let slice = content.slice();
    let selected = doc.selection.range();
    let (span, expr) = if selected.contains(&at)
        && selected.len() <= WINDOW
        && selected.start >= line_start
        && selected.end <= line_start + slice.len_chars()
    {
        let value: String = slice
            .get_chars_at(selected.start - line_start)?
            .take(selected.len())
            .collect();
        let value = value.trim();
        if !selection_expr(value) {
            return None;
        }
        (selected, value.to_owned())
    } else {
        let from = col.saturating_sub(WINDOW);
        let chars: Vec<_> = slice.get_chars_at(from)?.take(2 * WINDOW + 1).collect();
        let (word, expr) = member(&chars, col - from)?;
        let base = line_start + from;
        (base + word.start..base + word.end, expr)
    };
    Some(Target {
        doc: doc.id,
        revision: doc.revision,
        span,
        expr,
    })
}

impl App {
    pub(in crate::app) fn dismiss_debug_hover(&mut self) {
        if self.native_debug.hover.target.is_none() {
            return;
        }
        let visible = self.native_debug.hover.body.is_some();
        self.native_debug.hover = DebugHover::default();
        self.native_debug
            .pending
            .retain(|_, q| !matches!(q, Query::Hover(..)));
        if visible {
            self.request_redraw();
        }
    }

    pub(in crate::app) fn check_debug_hover(&mut self, point: Option<(f32, f32)>, in_card: bool) {
        let Some(target) = &self.native_debug.hover.target else {
            return;
        };
        if !self.editor.active().is_some_and(|doc| target.current(doc))
            || (!in_card
                && !point
                    .and_then(|(x, y)| self.pos_under(x, y))
                    .is_some_and(|at| target.span.contains(&at)))
        {
            self.dismiss_debug_hover();
        }
    }

    pub(in crate::app) fn request_debug_hover(&mut self, at: usize) {
        if self.native_debug.phase != Phase::Paused
            || self
                .native_debug
                .pending
                .values()
                .any(|q| matches!(q, Query::Repl | Query::Hover(..)))
        {
            return;
        }
        let Some(frame) = self.native_debug.frame else {
            return;
        };
        let Some(t) = self.editor.active().and_then(|doc| target(doc, at)) else {
            return;
        };
        if self.native_debug.hover.target.as_ref() == Some(&t) {
            return;
        }
        self.dismiss_debug_hover();
        let args = Json::object([
            ("expression", text(&t.expr)),
            ("context", text("hover")),
            ("frameId", number(frame)),
        ]);
        let query = Query::Hover(self.native_debug.generation, t.expr.clone());
        self.native_debug.hover.target = Some(t);
        self.native_debug.request("evaluate", args, query);
    }

    pub(crate) fn debug_hover_rows(&self) -> Option<(usize, Vec<(String, i64)>)> {
        let t = self.native_debug.hover.target.as_ref()?;
        if !self.cursor_inside()
            || self.native_debug.phase != Phase::Paused
            || !t.current(self.editor.active()?)
        {
            return None;
        }
        let mut rows = Vec::new();
        self.native_debug
            .hover_row(&mut rows, 0, &t.expr, self.native_debug.hover.body.as_ref()?);
        Some((t.span.start, rows))
    }
}

impl DebugState {
    pub(super) fn hover_result(&mut self, expr: String, body: Json) {
        if self.hover.target.as_ref().is_some_and(|t| t.expr == expr) {
            self.hover.body = Some(body);
        }
    }

    fn hover_row(&self, rows: &mut Vec<(String, i64)>, depth: usize, label: &str, item: &Json) {
        let r = id(item, "variablesReference").unwrap_or(0);
        let children = self.variables.get(&r);
        let mark = if r <= 0 {
            ""
        } else if children.is_some() {
            "▾ "
        } else {
            "▸ "
        };
        let ty = string(item, "type");
        let value = string(item, if depth == 0 { "result" } else { "value" });
        let mut row = format!("{}{mark}", "    ".repeat(depth));
        row.extend(label.chars().take(WINDOW));
        if !ty.is_empty() {
            row.push_str(": ");
            row.extend(ty.chars().take(WINDOW));
        }
        row.push_str(" = ");
        row.extend(value.chars().take(1024));
        rows.push((row.replace(['\n', '\r', '\t'], " "), r));
        if depth < MAX_DEPTH
            && let Some(children) = children
        {
            for item in children {
                if rows.len() >= MAX_ROWS {
                    break;
                }
                self.hover_row(rows, depth + 1, string(item, "name"), item);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expression_ends_at_hovered_member() {
        let chars = "x = foo.bar->baz + y".chars().collect::<Vec<_>>();
        assert_eq!(member(&chars, 5), Some((4..7, "foo".into())));
        assert_eq!(member(&chars, 9), Some((8..11, "foo.bar".into())));
        assert_eq!(member(&chars, 15), Some((13..16, "foo.bar->baz".into())));
        assert!(member(&chars, 2).is_none());
        assert!(selection_expr("a[2] + b->value"));
        for s in ["f()", "a++", "x = 1", "`bt", "x; y"] {
            assert!(!selection_expr(s));
        }
    }

    #[test]
    fn selected_expression_uses_character_offsets_and_is_limited_to_one_line() {
        let mut doc = Document::from_text(DocumentId(1), "名 = foo + bar;\nptr->member");
        doc.selection.anchor = 13;
        doc.selection.head = 4;
        let selected = target(&doc, 6).unwrap();
        assert_eq!(selected.expr, "foo + bar");
        assert_eq!(selected.span, 4..13);
        assert_eq!(target(&doc, 21).unwrap().expr, "ptr->member");
        assert!(target(&doc, 14).is_none());
        doc.selection.anchor = 24;
        assert_eq!(target(&doc, 6).unwrap().expr, "foo");
        assert_eq!(target(&doc, 21).unwrap().expr, "ptr->member");
    }

    #[test]
    fn expanded_object_shows_members_and_discards_old_results() {
        let mut d = DebugState::default();
        d.hover.target = Some(Target {
            doc: DocumentId(0),
            revision: 0,
            span: 0..1,
            expr: "x".into(),
        });
        d.hover_result("y".into(), Json::Null);
        assert!(d.hover.body.is_none());
        d.hover_result(
            "x".into(),
            Json::object([("variablesReference", number(4)), ("result", text("{...}"))]),
        );
        d.variables.insert(
            4,
            vec![Json::object([
                ("name", text("count")),
                ("type", text("int")),
                ("value", text("42")),
            ])],
        );
        let mut rows = vec![];
        d.hover_row(&mut rows, 0, "x", d.hover.body.as_ref().unwrap());
        assert_eq!(
            rows,
            vec![("▾ x = {...}".into(), 4), ("    count: int = 42".into(), 0)]
        );
        d.invalidate();
        assert!(d.hover.body.is_none());
    }
}
