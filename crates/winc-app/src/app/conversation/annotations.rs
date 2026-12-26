use super::{App, Choice, Conversation, TextField};
use crate::app::PromptKind;
use ropey::Rope;
use std::path::{Path, PathBuf};
use winc_editor::diff_view::{DiffSide, DiffView};
use winc_i18n::t;

// Rope clones share the diff's text. Never use a tab ID as the version: Winc
// can replace a tab's contents without changing its ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    owner: u64,
    path: PathBuf,
    fragment: bool,
    side: usize,
    first: usize,
    last: usize,
    snapshot: [Rope; 2],
    stamp: Option<(u64, std::time::SystemTime)>,
    body: String,
    pub(crate) y: i32,
}

fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = path.metadata().ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn source(view: &DiffView) -> Option<(&Path, bool)> {
    if let Some((_, path, fragment)) = &view.review_origin {
        return Some((path, *fragment));
    }
    view.repo_path.as_deref().map(|path| (path, false))
}

impl Comment {
    pub(crate) fn label(&self) -> String {
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        let sign = if self.side == 0 { "−" } else { "+" };
        format!("{name}  {sign}{}–{}", self.first + 1, self.last + 1)
    }

    fn append(&self, text: &mut String, root: &Path) {
        let path = self.path.strip_prefix(root).unwrap_or(&self.path);
        let side = if self.side == 0 { "old" } else { "new" };
        let scope = if self.fragment {
            "preview-relative"
        } else {
            "snapshot"
        };
        let lines = &self.snapshot[self.side];
        let code = lines.slice(lines.line_to_char(self.first)..lines.line_to_char(self.last + 1));
        text.push_str(&format!(
            "\n\n{} ({side}, {scope} lines {}-{})\n",
            path.display(),
            self.first + 1,
            self.last + 1
        ));
        for line in code.to_string().lines() {
            text.push_str("> ");
            text.push_str(line);
            text.push('\n');
        }
        text.push_str(&format!("\nFeedback: {}", self.body));
    }
}

impl Conversation {
    pub(super) fn comment_menu(&mut self) {
        for (i, note) in self.comments.iter().enumerate() {
            self.controls.menu.push((
                format!("{}  ·  {}", note.label(), note.body),
                Choice::Comment(i),
            ));
        }
    }
}

impl App {
    pub(crate) fn can_comment(&self, view: &DiffView) -> bool {
        view.image.is_none() && source(view).is_some()
    }

    pub(crate) fn comment_at(&self, view: &DiffView, side: usize, line: usize) -> Option<usize> {
        let (path, fragment) = source(view)?;
        self.conversation.comments.iter().position(|note| {
            note.side == side
                && note.first == line
                && note.path == path
                && note.fragment == fragment
                && note.snapshot[0].is_instance(&view.old.text)
                && note.snapshot[1].is_instance(&view.new.text)
        })
    }

    pub(in crate::app) fn begin_comment(&mut self, hit: Option<(usize, usize)>) {
        let Some(index) = self.editor.active else {
            return;
        };
        let Some(view) = self.editor.documents[index].diff.as_deref() else {
            return;
        };
        let Some((path, fragment)) = source(view) else {
            return;
        };
        let owner = self.conversation.row_id();
        if view
            .review_origin
            .as_ref()
            .is_some_and(|(id, _, _)| *id != owner)
        {
            self.flash(t!("review-owner"));
            return;
        }
        let selected = self.diff_selected_lines(index);
        let (side, range) = match hit {
            Some((side, line)) => {
                if let Some(i) = self.comment_at(view, side, line) {
                    self.edit_comment(i);
                    return;
                }
                selected
                    .filter(|(s, r)| *s == side && r.contains(&line))
                    .unwrap_or((side, line..=line))
            }
            None => match selected {
                Some(pair) => pair,
                None => return,
            },
        };
        let text = &view.side(side).text;
        let (first, last) = range.into_inner();
        if last >= text.len_lines()
            || text.line_to_char(last + 1) - text.line_to_char(first) > 16384
        {
            self.flash(t!("workspace-agent-limit"));
            return;
        }
        let note = Comment {
            owner,
            path: path.to_owned(),
            fragment,
            side,
            first,
            last,
            snapshot: [view.old.text.clone(), view.new.text.clone()],
            stamp: stamp(path),
            body: String::new(),
            y: self.mouse().1 as i32,
        };
        self.open_prompt(PromptKind::Review(Box::new(note)), TextField::default());
    }

    pub(in crate::app) fn save_comment(&mut self, mut note: Comment, input: &str) {
        if input.trim().is_empty() {
            return;
        }
        if note.owner != self.conversation.row_id() {
            self.flash(t!("review-owner"));
            return;
        }
        note.body = input.trim().to_owned();
        let notes = &mut self.conversation.comments;
        if let Some(old) = notes.iter_mut().find(|n| {
            n.side == note.side
                && n.first == note.first
                && n.path == note.path
                && n.fragment == note.fragment
                && n.snapshot == note.snapshot
        }) {
            *old = note;
        } else {
            notes.push(note);
        }
        self.show_agent();
    }

    pub(super) fn edit_comment(&mut self, index: usize) {
        let Some(mut note) = self.conversation.comments.get(index).cloned() else {
            return;
        };
        let mut field = TextField::default();
        field.set_text(&note.body);
        field.set_caret(note.body.len(), false);
        note.y = self.mouse().1 as i32;
        self.open_prompt(PromptKind::Review(Box::new(note)), field);
    }

    pub(super) fn visit_comment(&mut self, index: usize) {
        let Some(note) = self.conversation.comments.get(index).cloned() else {
            return;
        };
        let title = format!("{} · {}", t!("review-snapshot"), note.label());
        let lang = winc_syntax::detect(&note.path.to_string_lossy());
        let side = |i: usize, name| {
            let mut side = DiffSide::new(name, "", None, lang);
            side.text = note.snapshot[i].clone();
            side
        };
        let mut view = DiffView::new(side(0, "−"), side(1, "+"));
        view.review_origin = Some((note.owner, note.path, note.fragment));
        self.show_compare(&title, view);
        self.diff_reveal(note.side, note.first);
        self.conversation.controls.menu.extend([
            (t!("review-edit").into(), Choice::EditComment(index)),
            (t!("review-delete").into(), Choice::DeleteComment(index)),
        ]);
    }

    pub(super) fn append_review_comments(&self, text: &mut String) -> Result<(), String> {
        let c = &self.conversation;
        if c.comments.is_empty() {
            return Ok(());
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str("Please address these review comments. Check the current file before editing. Quoted lines are snapshot context.");
        for note in &c.comments {
            self.check_knowledge_path(&note.path)?;
            if note.owner != c.row_id() {
                return Err(t!("review-owner").into());
            }
            if stamp(&note.path) != note.stamp
                || self
                    .editor
                    .documents
                    .iter()
                    .any(|d| d.path.as_ref() == Some(&note.path) && d.is_dirty())
            {
                return Err(format!("{} · {}", note.label(), t!("review-stale")));
            }
            note.append(text, &c.cwd);
            if text.len() > 256 * 1024 {
                return Err(t!("workspace-agent-limit").into());
            }
        }
        Ok(())
    }
}
