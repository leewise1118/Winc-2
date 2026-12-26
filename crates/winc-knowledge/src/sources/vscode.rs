use super::*;

pub(super) fn collect(c: &mut Collector, root: &Path) {
    if root.is_file() {
        file(c, root, Some(Path::new("")));
        return;
    }
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if matches!(
        name,
        "chatSessions" | "emptyWindowChatSessions" | "transferredChatSessions"
    ) {
        sessions(c, root, Some(Path::new("")));
    } else if name == "workspaceStorage" {
        storage(c, root);
    } else if name == "globalStorage" {
        global(c, root);
    } else {
        let mut found = false;
        for sub in ["", "User", "data/profile/User", "profile/User"] {
            let dir = root.join(sub);
            if !local(&dir) || !dir.is_dir() {
                continue;
            }
            let storage_root = dir.join("workspaceStorage");
            let global_root = dir.join("globalStorage");
            let chats = dir.join("chatSessions");
            if local(&storage_root) && storage_root.is_dir() {
                storage(c, &storage_root);
                found = true;
            }
            if local(&global_root) && global_root.is_dir() {
                global(c, &global_root);
                found = true;
            }
            if local(&chats) && chats.is_dir() {
                let folder = folder(c, &dir);
                sessions(c, &chats, folder.as_deref());
                found = true;
            }
            for profile in c.list(VSCODE, &dir.join("profiles")) {
                if profile.is_dir() {
                    storage(c, &profile.join("workspaceStorage"));
                    global(c, &profile.join("globalStorage"));
                    found = true;
                }
            }
        }
        if !found {
            c.warn(VSCODE, "未找到工作区会话，请核对 User 或 chatSessions 目录");
        }
    }
}

fn global(c: &mut Collector, path: &Path) {
    for name in ["emptyWindowChatSessions", "transferredChatSessions"] {
        sessions(c, &path.join(name), Some(Path::new("")));
    }
}

fn folder(c: &mut Collector, dir: &Path) -> Option<PathBuf> {
    let path = dir.join("workspace.json");
    if !local(&path) {
        return None;
    }
    if !path.exists() {
        return Some(PathBuf::new());
    }
    let v = c.json(VSCODE, &path, MIB)?;
    uri(v["folder"].as_str()?)
}

fn storage(c: &mut Collector, path: &Path) {
    for dir in c.list(VSCODE, path) {
        let chats = dir.join("chatSessions");
        if local(&chats) && chats.is_dir() {
            let folder = folder(c, &dir);
            sessions(c, &chats, folder.as_deref());
        }
    }
}

fn sessions(c: &mut Collector, path: &Path, cwd: Option<&Path>) {
    for p in c.list(VSCODE, path) {
        file(c, &p, cwd);
    }
}

fn uri(value: &str) -> Option<PathBuf> {
    let Some(path) = value.strip_prefix("file://") else {
        return workspace(value);
    };
    if !path.starts_with('/') || path.starts_with("//") {
        return None;
    }
    let mut bytes = Vec::new();
    let mut it = path.bytes();
    while let Some(ch) = it.next() {
        if ch == b'%' {
            let a = it.next()?;
            let b = it.next()?;
            let x = (a as char).to_digit(16).zip((b as char).to_digit(16))?;
            bytes.push((16 * x.0 + x.1) as u8);
        } else {
            bytes.push(ch);
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    if cfg!(windows) && text.as_bytes().get(2) == Some(&b':') {
        workspace(&text[1..])
    } else {
        workspace(&text)
    }
}

fn file(c: &mut Collector, path: &Path, cwd: Option<&Path>) {
    const MAX: u64 = 24 * MIB;
    let ext = path.extension().and_then(|s| s.to_str());
    if !matches!(ext, Some("json" | "jsonl")) {
        return;
    }
    let v = if ext == Some("json") {
        let Some(v) = c.json(VSCODE, path, MAX) else {
            return;
        };
        v
    } else {
        let Some(f) = c.open(VSCODE, path, MAX) else {
            return;
        };
        let mut state = Value::Null;
        let mut invalid = false;
        let result = lines(f, MAX, |line| {
            if invalid {
                return;
            }
            if serde_json::from_slice::<Value>(line)
                .ok()
                .and_then(|v| patch(&mut state, v))
                .is_none()
            {
                invalid = true;
            }
        });
        // 无法完整重放增量时，不用旧快照代替已删除或已隐藏的消息。
        if invalid || result.is_err() {
            c.warn(VSCODE, BAD_DATA);
            return;
        }
        state
    };
    if hidden(&v) || !v["parentSessionId"].is_null() {
        return;
    }
    let Some(requests) = v["requests"].as_array() else {
        return;
    };
    let Some(sid) = v["sessionId"]
        .as_str()
        .or_else(|| path.file_stem()?.to_str())
    else {
        return;
    };
    let mut updated = timestamp(&v["creationDate"]);
    let mut t = Transcript::default();
    for request in requests {
        let m = &request["message"];
        if hidden(request)
            || hidden(m)
            || request["isCanceled"] == true
            || request["isCanceledByUser"] == true
            || (!request["shouldBeRemovedOnSend"].is_null()
                && request["shouldBeRemovedOnSend"] != false)
            || request["requestSource"].as_str().is_some_and(test_source)
        {
            continue;
        }
        let Some(s) = m.as_str().or_else(|| m["text"].as_str()) else {
            continue;
        };
        if s.trim_start()
            .starts_with("<!-- vscode-hidden-from-transcript -->")
            || s.trim_start()
                .starts_with("<!-- vscode-request-hidden-from-transcript -->")
        {
            continue;
        }
        t.push(true, s);
        updated = updated
            .max(timestamp(&request["timestamp"]))
            .max(timestamp(&request["responseTimestamp"]));
        if let Some(response) = request["response"].as_array() {
            for item in response {
                if hidden(item) {
                    continue;
                }
                let text = match item["kind"].as_str() {
                    None if item["type"].is_null() => {
                        item.as_str().or_else(|| item["value"].as_str())
                    }
                    Some("markdownContent") if !hidden(&item["content"]) => item["content"]
                        .as_str()
                        .or_else(|| item["content"]["value"].as_str()),
                    _ => None,
                };
                if let Some(s) = text {
                    t.push(false, s);
                }
            }
        }
    }
    let target = &v["workingDirectory"];
    let dir = cwd.and_then(|base| {
        if target.is_null() || target == "" {
            return Some(base.to_owned());
        }
        let dir = if target["scheme"] == "file"
            && target["authority"].as_str().unwrap_or_default().is_empty()
        {
            uri(&format!("file://{}", target["path"].as_str()?))?
        } else {
            uri(target.as_str()?)?
        };
        (base.as_os_str().is_empty() || same_directory(&dir, base)).then_some(dir)
    });
    if updated == 0 {
        updated = file_time(path);
    }
    c.add(VSCODE, sid, dir, updated, t);
}

// VS Code 对象修改日志。0 为完整快照，1 为设值，2 为数组截断和追加，3 为删除。
// 根对象只重放已发出的 requests 和相关标记，不处理 inputState 或 pendingRequests。
fn patch(state: &mut Value, mut change: Value) -> Option<()> {
    let kind = change["kind"].as_u64().unwrap_or(0);
    if kind == 0 {
        *state = if change.get("v").is_some() {
            change["v"].take()
        } else {
            change
        };
        return state.is_object().then_some(());
    }
    if !state.is_object() {
        return None;
    }
    let value = change["v"].take();
    let path = change["k"].as_array()?;
    if path.len() > 24 {
        return None;
    }
    let (last, prefix) = path.split_last()?;
    if matches!(path[0].as_str(), Some("inputState" | "pendingRequests")) {
        return Some(());
    }
    let mut node = state;
    for key in prefix {
        node = if let Some(name) = key.as_str() {
            node.get_mut(name)?
        } else {
            node.get_mut(usize::try_from(key.as_u64()?).ok()?)?
        };
    }
    let target = if let Some(name) = last.as_str() {
        let obj = node.as_object_mut()?;
        if kind == 3 {
            obj.remove(name);
            return Some(());
        }
        obj.entry(name).or_insert(Value::Null)
    } else {
        node.as_array_mut()?
            .get_mut(usize::try_from(last.as_u64()?).ok()?)?
    };
    match kind {
        1 => *target = value,
        2 => {
            if target.is_null() {
                *target = Value::Array(Vec::new());
            }
            let array = target.as_array_mut()?;
            if let Some(n) = change.get("i") {
                let n = usize::try_from(n.as_u64()?).ok()?;
                if n > array.len() {
                    return None;
                }
                array.truncate(n);
            }
            if !value.is_null() {
                let Value::Array(xs) = value else {
                    return None;
                };
                array.extend(xs);
            }
        }
        3 => *target = Value::Null,
        _ => return None,
    }
    Some(())
}
