use super::*;
use serde::de::{Deserializer, SeqAccess, Visitor};
use std::fmt;

pub(super) fn claude(c: &mut Collector, root: &Path) {
    if root.is_file() {
        claude_file(c, root);
        return;
    }
    let projects = root.join("projects");
    let base = if local(&projects) && projects.is_dir() {
        projects
    } else {
        root.to_owned()
    };
    let grouped = base.file_name().is_some_and(|name| name == "projects");
    for p in c.list(CLAUDE, &base) {
        if p.is_file() && !grouped {
            claude_file(c, &p);
        } else if grouped && p.is_dir() {
            // 只查找 projects/<项目>/<会话>.jsonl，不进入 subagents 及工具附件。
            for child in c.list(CLAUDE, &p) {
                if child.is_file() {
                    claude_file(c, &child);
                }
            }
        }
    }
}

fn claude_file(c: &mut Collector, path: &Path) {
    const MAX: u64 = 64 * MIB;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if path.extension().is_none_or(|e| e != "jsonl")
        || name.starts_with("agent-")
        || path
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == "subagents")
    {
        return;
    }
    let Some(f) = c.open(CLAUDE, path, MAX) else {
        return;
    };
    let mut id = String::new();
    let mut cwd = Some(PathBuf::new());
    let mut updated = 0;
    let mut t = Transcript::default();
    let mut invalid = false;
    let ok = lines(f, MAX, |line| {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            invalid = true;
            return;
        };
        let user = match v["type"].as_str() {
            Some("user") => true,
            Some("assistant") => false,
            _ => return,
        };
        let m = &v["message"];
        if hidden(&v)
            || hidden(m)
            || !v["agentId"].is_null()
            || !v["parentToolUseID"].is_null()
            || v["isApiErrorMessage"] == true
            || v["isCompactSummary"] == true
            || v["isSynthetic"] == true
            || v["isTest"] == true
            || v["source"].as_str().is_some_and(test_source)
            || m["role"] != v["type"]
            || m["stop_reason"] == "tool_use"
        {
            return;
        }
        let Some(sid) = v["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 1024)
        else {
            return;
        };
        if id.is_empty() {
            id = sid.to_owned();
        } else if id != sid {
            invalid = true;
            return;
        }
        if !v["cwd"].is_null()
            && let Some(known) = cwd.as_deref()
        {
            cwd = v["cwd"].as_str().and_then(workspace).and_then(|dir| {
                if dir.as_os_str().is_empty() {
                    Some(known.to_owned())
                } else {
                    (known.as_os_str().is_empty() || same_directory(known, &dir)).then_some(dir)
                }
            });
        }
        updated = updated.max(timestamp(&v["timestamp"]));
        let value = &m["content"];
        if let Some(s) = value.as_str() {
            t.push(user, s);
        } else if let Some(parts) = value.as_array() {
            for p in parts {
                if !hidden(p)
                    && p["type"] == "text"
                    && let Some(text) = p["text"].as_str()
                {
                    t.push(user, text);
                }
            }
        }
    });
    if ok.is_err() {
        c.warn(CLAUDE, TOO_LARGE);
    }
    if invalid {
        c.warn(CLAUDE, BAD_DATA);
    }
    if updated == 0 {
        updated = file_time(path);
    }
    c.add(CLAUDE, &id, cwd, updated, t);
}

pub(super) fn chatgpt(c: &mut Collector, root: &Path) {
    let p = if root.is_dir() {
        root.join("conversations.json")
    } else {
        root.to_owned()
    };
    const MAX: u64 = 256 * MIB;
    if p.file_name().is_none_or(|n| n != "conversations.json") {
        c.warn(GPT, "仅支持解压后的 conversations.json");
        return;
    }
    let Some(f) = c.open(GPT, &p, MAX) else {
        c.warn(GPT, NOT_READABLE);
        return;
    };
    let mut reader = BufReader::new(f.take(MAX + 1));
    if reader
        .fill_buf()
        .is_ok_and(|b| b.starts_with(b"\xef\xbb\xbf"))
    {
        reader.consume(3);
    }
    let mut stream = serde_json::Deserializer::from_reader(reader);
    if stream.deserialize_seq(Conversations(c)).is_err() || stream.end().is_err() {
        c.warn(GPT, BAD_DATA);
    }
}

// 使用数组流，上一场会话处理完成后即可释放映射和分支。
struct Conversations<'a>(&'a mut Collector);

impl<'de> Visitor<'de> for Conversations<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("会话数组")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        for _ in 0..ENTRY_LIMIT {
            let Some(item) = seq.next_element::<Value>()? else {
                return Ok(());
            };
            if !conversation(self.0, &item) {
                self.0.warn(GPT, BAD_DATA);
            }
        }
        self.0.warn(GPT, TOO_LARGE);
        while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(())
    }
}

fn conversation(c: &mut Collector, v: &Value) -> bool {
    if hidden(v) || v["is_deleted"] == true || v["is_temporary"] == true {
        return true;
    }
    let Some(id) = v["conversation_id"].as_str().or_else(|| v["id"].as_str()) else {
        return false;
    };
    let Some(mapping) = v["mapping"].as_object() else {
        return false;
    };
    let Some(mut key) = v["current_node"].as_str() else {
        return false;
    };
    let mut path = Vec::new();
    let mut seen = BTreeSet::new();
    // 只沿当前分支回溯。重新生成过的答复或改写前的用户消息不会混入。
    loop {
        if !seen.insert(key) || path.len() >= 32768 {
            return false;
        }
        let Some(node) = mapping.get(key) else {
            return false;
        };
        if !hidden(node) {
            path.push(&node["message"]);
        }
        if node["parent"].is_null() {
            break;
        }
        let Some(parent) = node["parent"].as_str() else {
            return false;
        };
        key = parent;
    }
    let mut t = Transcript::default();
    let mut updated = timestamp(&v["update_time"]).max(timestamp(&v["create_time"]));
    for m in path.into_iter().rev() {
        let user = match m["author"]["role"].as_str() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        let meta = &m["metadata"];
        if hidden(m)
            || hidden(meta)
            || hidden(&m["author"])
            || m["status"]
                .as_str()
                .is_some_and(|s| s != "finished_successfully" && s != "completed")
            || m["recipient"].as_str().is_some_and(|s| s != "all")
            || m["channel"].as_str().is_some_and(|s| s != "final")
            || meta["is_user_system_message"] == true
            || meta["is_redacted"] == true
            || !matches!(
                m["content"]["content_type"].as_str(),
                Some("text" | "multimodal_text")
            )
        {
            continue;
        }
        if let Some(parts) = m["content"]["parts"].as_array() {
            for s in parts.iter().filter_map(Value::as_str) {
                t.push(user, s);
            }
            updated = updated.max(timestamp(&m["create_time"]));
        }
    }
    c.add(GPT, id, Some(PathBuf::new()), updated, t);
    true
}
