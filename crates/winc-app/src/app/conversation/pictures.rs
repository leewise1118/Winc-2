//! Keep image payloads out of session JSON and streaming text layout.
use super::*;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(super) fn markdown(path: &Path) -> String {
    let url = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('(', "%28")
        .replace(')', "%29");
    format!("![Image]({url})")
}

impl Conversation {
    pub(super) fn store_picture(&self, mime: &str, bytes: &[u8]) -> Option<PathBuf> {
        let ext = match mime {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => return None,
        };
        let dir = self.history_path()?.parent()?.join("images");
        let path = dir.join(format!("{:x}.{ext}", Sha256::digest(bytes)));
        if !path.is_file() {
            std::fs::create_dir_all(&dir).ok()?;
            std::fs::write(&path, bytes).ok()?;
        }
        Some(path)
    }

    fn show_picture(&mut self, path: &Path) {
        let image = markdown(path);
        if self
            .messages
            .iter()
            .skip(self.turn_start)
            .any(|(user, s)| !user && s.contains(&image))
        {
            return;
        }
        let text = format!("\n\n{image}\n\n");
        if self.streaming
            && let Some((false, last)) = self.messages.last_mut()
        {
            last.push_str(&text);
        } else {
            self.active_reply = Some(self.messages.len());
            self.messages.push((false, text));
            self.streaming = true;
        }
    }

    fn receive_picture(&mut self, block: &Json) {
        if block.get("type").and_then(Json::as_str) != Some("image") {
            return;
        }
        let Some(mime) = block.get("mimeType").and_then(Json::as_str) else {
            return;
        };
        let Some(data) = block.get("data").and_then(Json::as_str) else {
            return;
        };
        if data.len() <= 28_000_000
            && matches!(
                mime,
                "image/png" | "image/jpeg" | "image/webp" | "image/gif"
            )
            && let Some((false, bytes)) =
                winc_preview::image::decode_data_url(&format!("data:{mime};base64,{data}"))
            && let Some(path) = self.store_picture(mime, &bytes)
        {
            self.show_picture(&path);
        } else {
            self.messages.push((false, format!("[Image: {mime}]")));
            self.streaming = false;
        }
    }

    pub(super) fn receive_pictures(&mut self, update: &Json) {
        let Some(content) = update.get("content") else {
            return;
        };
        match update.get("sessionUpdate").and_then(Json::as_str) {
            Some("agent_message_chunk") => self.receive_picture(content),
            Some("tool_call" | "tool_call_update") => {
                for item in content.as_array().unwrap_or_default() {
                    if let Some(block) = item.get("content") {
                        self.receive_picture(block);
                    }
                }
            }
            _ => {}
        }
    }

    // Codex ACP can report a completed tool without any image payload.
    pub(super) fn collect_generated_images(&mut self, id: &str) {
        if self.activity_time == 0
            || !self
                .tools
                .values()
                .any(|t| t.row >= self.turn_start && t.title == "Image generation")
        {
            return;
        }
        for path in Self::generated_files(id, self.activity_time) {
            let name = path.file_name().unwrap().to_string_lossy();
            if !self.messages.iter().skip(self.turn_start).any(|(user, s)| {
                !user
                    && s.contains("![")
                    && (s.contains(name.as_ref()) || s.contains("agent-history/images/"))
            }) {
                self.show_picture(&path);
            }
        }
    }

    // Older transcripts only have tool rows. Match in order when unambiguous,
    // keeping row indices stable for activity folding and scroll restoration.
    pub(super) fn restore_generated_images(&mut self) {
        let Some(id) = self.resume.as_deref() else {
            return;
        };
        let mut rows: Vec<_> = self
            .tools
            .values()
            .filter(|t| t.title == "Image generation" && t.status == "completed")
            .map(|t| t.row)
            .collect();
        if rows.is_empty() {
            return;
        }
        rows.sort_unstable();
        self.restore_picture_rows(rows, Self::generated_files(id, 0));
    }

    fn restore_picture_rows(&mut self, rows: Vec<usize>, files: Vec<PathBuf>) {
        if files.len() != rows.len() {
            return;
        }
        let mut reply = None;
        let mut skip = false;
        for (row, path) in rows.into_iter().zip(files).rev() {
            let Some(index) = (row + 1..self.messages.len())
                .find(|i| !self.tools.contains_key(&format!("recorded-{i}")))
            else {
                continue;
            };
            let (user, text) = &mut self.messages[index];
            if *user {
                continue;
            }
            if reply != Some(index) {
                reply = Some(index);
                skip = text.contains("![");
            }
            if skip {
                continue;
            }
            *text = format!("{}\n\n{text}", markdown(&path));
        }
    }

    fn generated_files(id: &str, since: u64) -> Vec<PathBuf> {
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return Vec::new();
        }
        let Some(home) = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|p| p.join(".codex")))
        else {
            return Vec::new();
        };
        let Ok(files) = std::fs::read_dir(home.join("generated_images").join(id)) else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        for file in files.flatten() {
            let path = file.path();
            if super::references::mime(&path).is_none() {
                continue;
            }
            let Ok(meta) = file.metadata() else { continue };
            if !meta.is_file() || meta.len() > 20_000_000 {
                continue;
            }
            let Some(time) = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            else {
                continue;
            };
            if time.as_micros() >= since as u128 {
                paths.push((time, path));
            }
        }
        paths.sort();
        paths.into_iter().map(|(_, path)| path).collect()
    }
}

#[test]
fn agent_picture_history_preserves_tool_rows_and_skips_duplicates() {
    let mut c = Conversation::default();
    let record = Json::parse(r#"{"messages":[[true,"question"],[false,"tool",{"title":"Image generation","status":"completed"}],[false,"reply"]]}"#).unwrap();
    c.browse(&record);
    for _ in 0..2 {
        c.restore_picture_rows(vec![1], vec![PathBuf::from("demo (1).png")]);
    }
    assert_eq!(c.messages.len(), 3);
    assert_eq!(c.messages[2].1, "![Image](demo%20%281%29.png)\n\nreply");
    assert!(Conversation::generated_files("../other", 0).is_empty());
}

#[test]
fn agent_picture_acp_routes_session_and_tool_blocks() {
    let mut c = Conversation::default();
    c.busy = true;
    c.session = Some("local".into());
    let block = r#"{"type":"image","mimeType":"image/png","data":"invalid!"}"#;
    for id in ["other", "local"] {
        c.incoming(&format!(r#"{{"method":"session/update","params":{{"sessionId":"{id}","update":{{"sessionUpdate":"agent_message_chunk","content":{block}}}}}}}"#));
    }
    assert_eq!(c.messages.len(), 1);
    c.incoming(&format!(r#"{{"method":"session/update","params":{{"sessionId":"local","update":{{"sessionUpdate":"tool_call_update","toolCallId":"pic","content":[{{"type":"content","content":{block}}}]}}}}}}"#));
    assert_eq!(
        c.messages
            .iter()
            .filter(|(_, s)| s == "[Image: image/png]")
            .count(),
        2
    );
}
