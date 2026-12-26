use super::*;
use controls::Choice;
use std::path::{Path, PathBuf};
use winc_core::diff::line_hunks;

#[derive(Clone)]
pub(crate) struct Change {
    baseline: Option<String>,
    written: String,
    totals: std::cell::OnceCell<(usize, usize)>,
}

fn splice(
    target: &str,
    source: &str,
    range: std::ops::Range<usize>,
    from: std::ops::Range<usize>,
) -> String {
    let mut lines: Vec<_> = winc_core::diff::lines(target);
    let end = range.end.min(lines.len());
    lines.splice(
        range.start.min(end)..end,
        winc_core::diff::lines(source)
            .into_iter()
            .skip(from.start)
            .take(from.len()),
    );
    lines.concat()
}

pub(super) fn checked_path(root: &Path, path: &Path) -> Result<PathBuf, String> {
    use winc_config::files::canonicalize;
    let root = canonicalize(root).map_err(|e| e.to_string())?;
    let parent = path.parent().ok_or("Missing parent")?;
    let name = path.file_name().ok_or("Missing file name")?;
    let resolved = canonicalize(parent).map_err(|e| e.to_string())?.join(name);
    let relative = resolved
        .strip_prefix(&root)
        .map_err(|_| "Write outside workspace")?;
    if !path.is_absolute()
        || path.is_symlink()
        || resolved != path
        || relative.iter().any(|part| {
            let name = part.to_string_lossy().to_ascii_lowercase();
            name.contains(':')
                || name.ends_with(['.', ' '])
                || matches!(name.as_str(), ".git" | ".winc")
        })
    {
        return Err("Unsupported Agent write path".into());
    }
    Ok(resolved)
}

impl Change {
    fn totals(&self) -> (usize, usize) {
        *self.totals.get_or_init(|| {
            line_hunks(self.baseline.as_deref().unwrap_or_default(), &self.written)
                .iter()
                .fold((0, 0), |(a, d), h| (a + h.new.len(), d + h.old.len()))
        })
    }
    fn resolve(&mut self, index: usize, accept: bool) -> Result<(), String> {
        self.totals.take();
        let old = self.baseline.as_deref().unwrap_or_default();
        let hunks = line_hunks(old, &self.written);
        let h = hunks.get(index).ok_or("Change no longer available")?;
        if accept {
            self.baseline = Some(splice(old, &self.written, h.old.clone(), h.new.clone()))
        } else {
            self.written = splice(&self.written, old, h.new.clone(), h.old.clone())
        }
        Ok(())
    }
}
impl Conversation {
    pub(super) fn has_review(&self) -> bool {
        !self.changes.is_empty() || self.previews().next().is_some()
    }
    pub(super) fn review_title(&self) -> String {
        let mut paths = std::collections::BTreeSet::new();
        let (mut plus, mut minus) = (0, 0);
        for (path, c) in &self.changes {
            paths.insert(path.clone());
            let (added, removed) = c.totals();
            plus += added;
            minus += removed;
        }
        for (_, _, d) in self.previews() {
            let path = self.cwd.join(&d.path);
            if !self.changes.contains_key(&path) {
                paths.insert(path);
                plus += d.added;
                minus += d.removed
            }
        }
        format!(
            "{}    +{plus}  −{minus}",
            if self.previews().next().is_some() {
                winc_i18n::t!("workspace-agent-preview-files", count = paths.len())
            } else {
                winc_i18n::t!("workspace-agent-review", count = paths.len())
            }
        )
    }
    pub(crate) fn bar_height(&self, bottom_bar: bool) -> f32 {
        let steps = if self.controls.plan_open {
            self.controls.plan.len().min(6)
        } else {
            0
        };
        24. * (steps
            + usize::from(!self.controls.plan.is_empty())
            + usize::from(self.has_review())
            + usize::from(!self.comments.is_empty())
            + usize::from(bottom_bar)) as f32
    }
    pub(super) fn review_menu(&mut self) {
        let mut preview: Vec<_> = self
            .previews()
            .map(|(row, i, d)| {
                (
                    row,
                    format!(
                        "{} · {} #{}   +{} −{}",
                        winc_i18n::t!("workspace-agent-preview-only"),
                        d.path,
                        i + 1,
                        d.added,
                        d.removed
                    ),
                    Choice::Preview(row, i),
                )
            })
            .collect();
        preview.sort_by_key(|v| v.0);
        self.controls
            .menu
            .extend(preview.into_iter().map(|(_, name, choice)| (name, choice)));
        for (path, c) in &self.changes {
            let file = path
                .strip_prefix(&self.cwd)
                .unwrap_or(path)
                .to_string_lossy();
            for (title, accept) in [
                (winc_i18n::t!("workspace-agent-diff"), None),
                (winc_i18n::t!("workspace-agent-accept"), Some(true)),
                (winc_i18n::t!("workspace-agent-reject"), Some(false)),
            ] {
                self.controls.menu.push((
                    format!("{title} · {file}"),
                    Choice::Change(path.clone(), None, accept),
                ));
            }
            if let Some(old) = &c.baseline {
                for (i, h) in line_hunks(old, &c.written).iter().enumerate() {
                    for (label, accept) in [
                        (winc_i18n::t!("workspace-agent-accept"), true),
                        (winc_i18n::t!("workspace-agent-reject"), false),
                    ] {
                        self.controls.menu.push((
                            format!("{label} · {file}:{}", h.new.start + 1),
                            Choice::Change(path.clone(), Some(i), Some(accept)),
                        ));
                    }
                }
            }
        }
    }
}
impl App {
    pub(in crate::app) fn agent_write_request(&mut self, line: &str) -> bool {
        let Some(msg) = Json::parse(line) else {
            return false;
        };
        if msg.get("method").and_then(Json::as_str) != Some("fs/write_text_file") {
            return false;
        }
        let Some(id) = msg.get("id") else { return true };
        let result = (|| -> Result<(), String> {
            let p = msg.get("params").ok_or("Missing params")?;
            let c = &self.conversation;
            if !c.busy
                || c.stopping
                || c.session.is_none()
                || p.get("sessionId").and_then(Json::as_str) != c.session.as_deref()
            {
                return Err("No active session".into());
            }
            let path = Path::new(p.get("path").and_then(Json::as_str).ok_or("Missing path")?);
            let text = p
                .get("content")
                .and_then(Json::as_str)
                .ok_or("Missing text")?;
            let root = self
                .editor
                .root()
                .ok_or("Open a workspace to enable writes")?;
            checked_path(root, path)?;
            self.check_knowledge_path(path)?;
            let prior = match std::fs::read_to_string(path) {
                Ok(s) => Some(s),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.to_string()),
            };
            if let Some(change) = c.changes.get(path)
                && prior.as_ref() != Some(&change.written)
            {
                return Err(winc_i18n::t!("workspace-agent-conflict").into());
            }
            let baseline = c
                .changes
                .get(path)
                .map_or_else(|| prior.clone(), |v| v.baseline.clone());
            self.apply_agent_text(path, prior.as_deref(), Some(text))?;
            let written = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            self.conversation.observed.remove(path);
            if prior.as_ref() != Some(&written) {
                let c = &mut self.conversation;
                let row = c.messages.len();
                let name = path.to_string_lossy().into_owned();
                let tool = Tool {
                    native_write: true,
                    row,
                    kind: if prior.is_none() { "add" } else { "edit" }.into(),
                    status: "completed".into(),
                    locations: vec![(name.clone(), 1)],
                    diffs: vec![super::activity::Patch::new(
                        name,
                        prior.unwrap_or_default(),
                        written.clone(),
                    )],
                    open: true,
                    ..Default::default()
                };
                c.messages.push((false, tool.body()));
                c.tools.insert(format!("write-{row}"), tool);
                c.streaming = false;
            }
            if baseline.as_ref() == Some(&written) {
                self.conversation.changes.remove(path);
            } else {
                self.conversation.changes.insert(
                    path.into(),
                    Change {
                        baseline,
                        written,
                        totals: Default::default(),
                    },
                );
            }
            self.conversation.controls.menu.clear();
            Ok(())
        })();
        if let Err(e) = &result {
            self.conversation.status = e.clone()
        }
        if let Some(client) = &self.conversation.client {
            let _ = client.reply(
                &id.compact(),
                result.as_ref().map(|_| "{}").map_err(String::as_str),
            );
        }
        true
    }
    fn apply_agent_text(
        &mut self,
        path: &Path,
        expected: Option<&str>,
        new: Option<&str>,
    ) -> Result<(), String> {
        checked_path(self.editor.root().ok_or("Workspace closed")?, path)?;
        let canonical = winc_config::files::canonicalize(path).ok();
        let existing = self.editor.documents.iter().position(|d| {
            d.path.as_deref().is_some_and(|p| {
                p == path
                    || canonical.as_ref().is_some_and(|a| {
                        winc_config::files::canonicalize(p).ok().as_ref() == Some(a)
                    })
            })
        });
        if path.is_symlink() || existing.is_some_and(|i| self.editor.documents[i].is_dirty()) {
            return Err(winc_i18n::t!("workspace-agent-dirty").into());
        }
        if let Some(old) = expected
            && std::fs::read_to_string(path).as_deref().ok() != Some(old)
        {
            return Err(winc_i18n::t!("workspace-agent-external").into());
        }
        let Some(text) = new else {
            if existing.is_some() {
                return Err(winc_i18n::t!("workspace-agent-close-first").into());
            }
            return std::fs::remove_file(path).map_err(|e| e.to_string());
        };
        if expected.is_none() {
            if existing.is_some() {
                return Err("Existing editor buffer".into());
            }
            use std::io::Write;
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| e.to_string())?;
            return out
                .write_all(text.as_bytes())
                .and_then(|()| out.flush())
                .map_err(|e| e.to_string());
        }
        let mut local;
        let doc = if let Some(i) = existing {
            &mut self.editor.documents[i]
        } else {
            local = winc_editor::Document::open(self.editor.allocate_id(), path.to_owned())
                .map_err(|_| "Cannot load file")?;
            &mut local
        };
        let rope = doc.text().rope().ok_or("Not editable")?;
        if rope.to_string().replace("\r\n", "\n")
            != expected.unwrap_or_default().replace("\r\n", "\n")
        {
            return Err("Buffer differs from disk".into());
        }
        if !doc.replace_text_range(
            0..rope.len_chars(),
            text.replace("\r\n", "\n"),
            doc.selection,
        ) {
            return Err("Edit rejected".into());
        }
        if let Err(e) = doc.save() {
            // Keep the original disk contents available in the undo history.
            return Err(format!("Save failed, original file retained: {e}"));
        }
        Ok(())
    }
    pub(in crate::app) fn review_change(
        &mut self,
        path: PathBuf,
        hunk: Option<usize>,
        accept: Option<bool>,
    ) {
        let Some(mut change) = self.conversation.changes.get(&path).cloned() else {
            return;
        };
        let Some(accept) = accept else {
            self.agent_diff(
                &path,
                change.baseline.as_deref().unwrap_or_default(),
                &change.written,
            );
            return;
        };
        let before = change.written.clone();
        let mut keep = false;
        if let Some(index) = hunk {
            if let Err(e) = change.resolve(index, accept) {
                self.conversation.status = e;
                return;
            }
            keep = change.baseline.as_ref() != Some(&change.written);
        }
        if !accept {
            let target = if hunk.is_some() {
                Some(change.written.as_str())
            } else {
                change.baseline.as_deref()
            };
            if let Err(e) = self.apply_agent_text(&path, Some(&before), target) {
                self.conversation.status = e;
                return;
            }
        }
        if keep {
            self.conversation.changes.insert(path, change);
        } else {
            self.conversation.changes.remove(&path);
        }
    }
}

#[test]
fn agent_splice_handles_insert_delete_and_final_newline() {
    for (baseline, written) in [
        ("a\n", "a\nb\n"),
        ("a\nb\n", "a\n"),
        ("a", "a\n"),
        ("", "new"),
    ] {
        let mut c = Change {
            totals: Default::default(),
            baseline: Some(baseline.into()),
            written: written.into(),
        };
        c.resolve(0, false).unwrap();
        assert_eq!(c.written, baseline);
    }
}

#[test]
fn accepted_hunk_survives_rejecting_remaining_changes() {
    let mut change = Change {
        totals: Default::default(),
        baseline: Some("a\nb\nc\n".into()),
        written: "A\nb\nC\n".into(),
    };
    change.resolve(0, true).unwrap();
    change.resolve(0, false).unwrap();
    assert_eq!(change.written, "A\nb\nc\n");
    assert_eq!(change.baseline.as_ref(), Some(&change.written));
}
