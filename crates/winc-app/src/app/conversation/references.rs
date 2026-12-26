use super::*;
use std::path::Path;
use winc_i18n::t;
pub(super) fn mime(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}
impl Conversation {
    pub(crate) fn has_prompt(&self) -> bool {
        !self.comments.is_empty() || !self.input.text().trim().is_empty()
            || self.chips.iter().any(|chip| mime(&chip.path).is_some())
    }

    pub(super) fn images(&self) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut out = Vec::new();
        let mut budget = 8 * 1024 * 1024;
        for chip in &self.chips {
            let Some(mime) = mime(&chip.path) else {
                continue;
            };
            if !self.images_supported {
                return Err(t!("workspace-agent-image-unsupported").into());
            }
            if let Some(png) = &chip.png {
                if png.len() as u64 > budget {
                    return Err(t!("workspace-agent-limit").into());
                }
                budget -= png.len() as u64;
                out.push((mime.into(), png.to_vec()));
                continue;
            }
            use std::io::Read;
            let mut data = Vec::new();
            std::fs::File::open(&chip.path)
                .and_then(|f| f.take(budget + 1).read_to_end(&mut data))
                .map_err(|e| e.to_string())?;
            if data.len() as u64 > budget {
                return Err(t!("workspace-agent-limit").into());
            }
            budget -= data.len() as u64;
            out.push((mime.into(), data));
        }
        Ok(out)
    }
    pub(super) fn thread_refs(&mut self, filter: &str) {
        for (i, r) in self.records().iter().enumerate() {
            let title = r.get("title").and_then(Json::as_str).unwrap_or_default();
            if !title.to_lowercase().contains(&filter.to_lowercase()) {
                continue;
            }
            let label = format!("@thread:{} {title}", i + 1);
            if let Some(body) = r.get("messages") {
                let sources: Vec<_> = knowledge::turns(r).into_values().flat_map(|turn| turn.references).collect();
                let choice = if sources.is_empty() {
                    Choice::Snapshot(label.clone(), body.compact())
                } else {
                    Choice::ReferencedSession(label.clone(), body.compact(), sources)
                };
                self.controls.menu.push((label, choice));
            }
        }
    }
}
impl App {
    pub(in crate::app) fn attach_agent_image(&mut self, path: &Path) -> bool {
        if mime(path).is_none() || !path.is_file() {
            return false;
        }
        self.conversation.chips.push(Chip {
            path: path.to_owned(),
            range: None,
            lines: None,
            snippet: None,
            png: None,
        });
        self.request_redraw();
        true
    }

    pub(in crate::app) fn paste_agent_images(&mut self) -> bool {
        let mut attached = false;
        for path in self.clipboard.files() {
            attached |= self.attach_agent_image(&path);
        }
        if attached {
            return true;
        }
        let Some(png) = self.clipboard.png() else {
            return false;
        };
        let chips = &mut self.conversation.chips;
        let bytes: usize = chips
            .iter()
            .filter_map(|c| c.png.as_ref())
            .map(|p| p.len())
            .sum();
        if bytes + png.len() > 8 * 1024 * 1024 {
            self.flash(t!("workspace-agent-limit"));
            return true;
        }
        let index = (1..)
            .find(|i| {
                !chips
                    .iter()
                    .any(|c| c.path == Path::new(&format!("clipboard-{i}.png")))
            })
            .unwrap();
        chips.push(Chip {
            path: format!("clipboard-{index}.png").into(),
            range: None,
            lines: None,
            snippet: None,
            png: Some(png.into()),
        });
        true
    }

    pub(super) fn symbol_refs(&mut self, filter: &str) {
        let filter = filter.to_lowercase();
        for doc in &self.editor.documents {
            let (Some(path), Some(rope)) = (&doc.path, doc.text().rope()) else {
                continue;
            };
            if rope.len_bytes() > 2 * 1024 * 1024 {
                continue;
            }
            let symbols = winc_editor::symbols::symbols(rope, doc.highlighter.language());
            for (i, s) in symbols.iter().enumerate() {
                if !s.name.to_lowercase().contains(&filter) || s.line >= rope.len_lines() {
                    continue;
                }
                let start = rope.line_to_char(s.line);
                let end = symbols[i + 1..]
                    .iter()
                    .find(|n| n.depth <= s.depth && n.line > s.line && n.line < rope.len_lines())
                    .map_or(rope.len_chars(), |n| rope.line_to_char(n.line));
                if end <= start {
                    continue;
                }
                self.conversation.controls.menu.push((
                    format!("{} · {}:{}", s.name, doc.name(), s.line + 1),
                    Choice::Symbol(Chip {
                        png: None,
                        path: path.clone(),
                        range: Some(start..end),
                        lines: Some((
                            rope.char_to_line(start) + 1,
                            rope.char_to_line(end - 1) + 1,
                        )),
                        snippet: None,
                    }),
                ));
                if self.conversation.controls.menu.len() >= 80 {
                    return;
                }
            }
        }
    }
    pub(super) fn attach_patch(&mut self) {
        let Some(root) = self.git.root.clone() else {
            self.flash(t!("workspace-agent-no-diff"));
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.conversation.git_result = Some(rx);
        self.conversation.status = t!("workspace-agent-loading-diff").into();
        self.spawn_git(UserEvent::Agent, move |git| {
            let result = git
                .map_err(|_| "Git unavailable".to_string())
                .and_then(|git| {
                    let patch = git.pending_patch(
                        &root,
                        false,
                        &[std::path::PathBuf::from(".")],
                        winc_editor::git::PatchLimits {
                            stat_files: 80,
                            keep: 16384,
                            max_files: 32,
                        },
                        &Default::default(),
                    )?;
                    let mut body = patch.stat;
                    for file in patch.files {
                        body.push_str(&file.text);
                        if file.size > file.text.len() {
                            body.push_str("\n…\n")
                        }
                    }
                    if patch.partial {
                        body.push_str("\n…\n")
                    }
                    Ok(body)
                });
            let _ = tx.send(result);
        })
    }
    pub(super) fn poll_patch(&mut self) {
        let c = &mut self.conversation;
        let Some(rx) = &c.git_result else { return };
        match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Ok(Ok(body)) if !body.is_empty() => {
                c.refs.insert("@git".into(), body);
                if !c.extra.iter().any(|e| e == "@git") {
                    c.extra.push("@git".into())
                }
                c.status = t!("workspace-agent-connected").into()
            }
            Ok(Err(e)) => c.status = e,
            _ => c.status = t!("workspace-agent-no-diff").into(),
        }
        c.git_result = None;
    }
}
