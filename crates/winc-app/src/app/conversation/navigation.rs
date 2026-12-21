use super::*;
use std::path::PathBuf;
use winc_editor::goto::{self, TargetPos};

fn destination(root: &std::path::Path, url: &str) -> Option<(PathBuf, Option<TargetPos>)> {
    let raw = url.trim().strip_prefix("file://").unwrap_or(url.trim());
    let decoded = crate::app::preview::markdown::percent_decode(raw);
    let mut path = decoded.as_str();
    if path.contains("://")
        || path.starts_with("//")
        || path.starts_with(r"\\")
        || path.contains('\0')
    {
        return None;
    }
    if cfg!(windows) && path.starts_with('/') && path.as_bytes().get(2) == Some(&b':') {
        path = &path[1..]
    }
    let (name, pos) = goto::split_position(path);
    if name.is_empty() {
        return None;
    }
    Some((root.join(name), pos))
}
pub(crate) struct TextPath {
    chars: std::ops::Range<usize>,
    bytes: std::ops::Range<usize>,
    exists: std::cell::OnceCell<bool>,
}

impl Transcript {
    // Index only the rebuilt suffix. Probe a candidate once, when first hovered.
    pub(crate) fn index_paths(&mut self, i: usize, j: usize, offset: usize) {
        let text = &self.blocks[i][j].1.text;
        let delim = |c: char| c.is_whitespace() || "()[]{}\x60,\"，。；：‘’“”".contains(c);
        let mut start = 0;
        let mut first = offset;
        for (n, (end, ch)) in text.char_indices().chain([(text.len(), ' ')]).enumerate() {
            if !delim(ch) {
                continue;
            }
            let token = &text[start..end];
            let path = token.trim_end_matches('.');
            if path.contains(['.', '/', '\\', ':']) {
                let byte = self.all.len() + start;
                self.paths.push(TextPath {
                    chars: first..offset + n - (token.len() - path.len()),
                    bytes: byte..byte + path.len(),
                    exists: Default::default(),
                });
            }
            start = end + ch.len_utf8();
            first = offset + n + 1;
        }
    }

    pub(in crate::app) fn path_at(&self, at: usize, cwd: &std::path::Path) -> Option<&str> {
        let i = self.paths.partition_point(|p| p.chars.end <= at);
        let p = self.paths.get(i).filter(|p| p.chars.contains(&at))?;
        let file = self.all.get(p.bytes.clone())?;
        p.exists
            .get_or_init(|| destination(cwd, file).is_some_and(|(p, _)| p.is_file()))
            .then_some(file)
    }
}

impl App {
    pub(in crate::app) fn agent_open_url(&mut self, url: &str) {
        if let Some((path, pos)) = destination(&self.conversation.cwd, url)
            && path.is_file()
        {
            self.open_file_tab(&path, false, false, None, None);
            if let Some(pos) = pos {
                self.go_to_target(pos)
            }
        } else {
            self.flash(format!(
                "{} · {url}",
                winc_i18n::t!("workspace-agent-missing-link")
            ))
        }
    }
    pub(super) fn agent_jump(&mut self, path: &str, line: usize) {
        let target = self.conversation.cwd.join(path);
        if target.is_file() {
            self.open_file_tab(&target, false, false, None, None);
            self.goto_line(&line.max(1).to_string());
        }
    }
    pub(super) fn follow_activity(&mut self) {
        let c = &mut self.conversation;
        let Some((path, line)) = c.destination.take() else {
            return;
        };
        if !c.controls.follow || c.followed.as_ref() == Some(&(path.clone(), line)) {
            return;
        }
        let Ok(file) = c.cwd.join(&path).canonicalize() else {
            if c.busy {
                c.destination = Some((path, line))
            }
            return;
        };
        if !file.is_file()
            || !c
                .cwd
                .canonicalize()
                .is_ok_and(|root| file.starts_with(root))
        {
            return;
        }
        c.followed = Some((path.clone(), line));
        let focus = self.focus;
        self.agent_jump(&path, line);
        if let Some(rope) = self.editor.active().and_then(|doc| doc.text().rope()) {
            let row = line
                .saturating_sub(1)
                .min(rope.len_lines().saturating_sub(1));
            let width = rope.line(row).to_string().trim_end().chars().count();
            self.go_to(row, 0, width);
        }
        if focus == Focus::Agent {
            self.set_focus(focus)
        }
    }
}

#[test]
fn agent_file_targets() {
    let root = std::path::Path::new("project");
    let (p, pos) = destination(root, ".scratch/hello%20world.md#L3").unwrap();
    assert_eq!(p, root.join(".scratch/hello world.md"));
    assert_eq!(pos.unwrap().line, 3);
    let (_, pos) = destination(root, "src/a.rs:4:7").unwrap();
    assert_eq!(pos.unwrap().col, Some(7));
    assert!(destination(root, "https://example.org").is_none());
    assert!(destination(root, "file:///C:/test.md").is_some());
}
