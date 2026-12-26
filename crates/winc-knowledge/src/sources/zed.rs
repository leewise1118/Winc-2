use super::*;
use database::{columns, optional, read};

pub(super) struct Index {
    pub(super) agent: usize,
    pub(super) workspace: PathBuf,
    updated: i64,
}

pub(super) fn collect(c: &mut Collector, root: &Path) {
    if root.is_file() {
        if root.file_name().is_some_and(|s| s == "threads.db") {
            if native(c, root).is_err() {
                c.warn(ZED, NOT_READABLE);
            }
        } else {
            c.warn(ZED, "请选择 Zed 数据目录或 threads.db");
        }
        return;
    }
    let data = root.join("data");
    let data = if local(&data) && data.is_dir() {
        data
    } else {
        root.to_path_buf()
    };
    let mut found = false;
    for native_db in [data.join("threads/threads.db"), data.join("threads.db")] {
        if local(&native_db) && native_db.is_file() {
            found = true;
            if native(c, &native_db).is_err() {
                c.warn(ZED, NOT_READABLE);
            }
        }
    }
    for name in ["0-stable", "0-preview", "0-nightly", "0-dev"] {
        let side = data.join("db").join(name).join("db.sqlite");
        if local(&side) && side.is_file() {
            found = true;
            if sidebar(c, &side).is_err() {
                c.warn(ZED, BAD_DATA);
            }
        }
    }
    // 只读 Zed 专属日志，并严格按本侧栏中出现的会话 ID 关联。不读取共享代理日志。
    if found {
        let log = root.join("state/acp/codex/app-server.log");
        if let Some(file) = c.open(ZED, &log, 96 * MIB) {
            acp(c, file);
        }
    } else {
        c.warn(ZED, "未找到 threads.db 或工作区侧栏索引");
    }
}

fn sidebar(c: &mut Collector, path: &Path) -> rusqlite::Result<()> {
    let db = read(path)?;
    let cols = columns(&db, "sidebar_threads")?;
    let mut stmt = db.prepare(&format!(
        "SELECT session_id,agent_id,{},{} FROM sidebar_threads WHERE session_id IS NOT NULL
         AND length(session_id) BETWEEN 1 AND 1024 ORDER BY 4 DESC LIMIT 4097",
        optional(&cols, "folder_paths", "''"),
        optional(&cols, "updated_at", "''")
    ))?;
    // sidebar_threads.archived 不作过滤，归档会话同样可作为资料。
    for (n, row) in stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .enumerate()
    {
        if n == ENTRY_LIMIT {
            c.warn(ZED, TOO_LARGE);
            break;
        }
        let Ok((id, agent, folders, updated)) = row else {
            c.warn(ZED, BAD_DATA);
            continue;
        };
        let agent = match agent.as_str() {
            "codex-acp" | "codex" => CODEX,
            "claude-acp" | "claude-agent" | "claude" => CLAUDE,
            _ => continue,
        };
        let Some(workspace) = c.location(ZED, &id, folder(&folders)) else {
            continue;
        };
        let entry = Index {
            agent,
            workspace,
            updated: timestamp(&Value::String(updated)),
        };
        let key = session_key(&id);
        if c.sidebar
            .get(&key)
            .is_none_or(|prev| prev.updated < entry.updated)
        {
            c.sidebar.insert(key, entry);
        }
    }
    Ok(())
}

fn folder(s: &str) -> Option<PathBuf> {
    // 多根工作区无法仅凭目录排序判断归属。
    if s.starts_with('[') {
        let paths = serde_json::from_str::<Vec<String>>(s).ok()?;
        match paths.as_slice() {
            [] => Some(PathBuf::new()),
            [only] => workspace(only),
            _ => None,
        }
    } else {
        workspace(s)
    }
}

fn acp(c: &mut Collector, f: fs::File) {
    let mut messages: BTreeMap<String, Transcript> = BTreeMap::new();
    let result = lines(f, 96 * MIB, |line| {
        let Some(i) = line.iter().position(|b| *b == b'{') else {
            return;
        };
        if !line[i..]
            .windows(b"item/completed".len())
            .any(|s| s == b"item/completed")
        {
            return;
        }
        let Ok(value) = serde_json::from_slice::<Value>(&line[i..]) else {
            return;
        };
        if value["method"] != "item/completed" {
            return;
        }
        let params = &value["params"];
        let Some(id) = params["threadId"].as_str() else {
            return;
        };
        if id.len() > 1024
            || !c
                .sidebar
                .get(&session_key(id))
                .is_some_and(|i| i.agent == CODEX)
        {
            return;
        }
        database::visible_item(messages.entry(id.into()).or_default(), &params["item"]);
    });
    if result.is_err() {
        c.warn(ZED, TOO_LARGE);
    }
    for (id, t) in messages {
        if let Some(data) = c.sidebar.get(&session_key(&id)) {
            c.add(ZED, &id, Some(data.workspace.clone()), data.updated, t);
        }
    }
}

fn native(c: &mut Collector, path: &Path) -> rusqlite::Result<()> {
    let db = read(path)?;
    let cols = columns(&db, "threads")?;
    let parent = optional(&cols, "parent_id", "''");
    // 只对元数据排序，避免 SQLite 临时表在内存中保存整座会话库的压缩正文。
    let mut stmt = db.prepare(&format!(
        "SELECT id, {}, {}, {} FROM threads WHERE {parent}='' AND length(id) BETWEEN 1 AND 1024
         ORDER BY 2 DESC LIMIT 4097",
        optional(&cols, "updated_at", "''"),
        optional(&cols, "folder_paths", "''"),
        optional(&cols, "data_type", "'json'")
    ))?;
    let mut body = db.prepare(
        "SELECT CASE WHEN length(CAST(data AS BLOB))<=16777216 THEN CAST(data AS BLOB) END
         FROM threads WHERE id=?",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for (i, row) in rows.enumerate() {
        if i == ENTRY_LIMIT || c.bytes[ZED] > 512 * MIB {
            c.warn(ZED, TOO_LARGE);
            break;
        }
        let Ok((sid, updated, folders, kind)) = row else {
            c.warn(ZED, BAD_DATA);
            continue;
        };
        let Some(data) = body.query_row([&sid], |r| r.get::<_, Option<Vec<u8>>>(0))? else {
            c.warn(ZED, TOO_LARGE);
            continue;
        };
        let raw = match kind.as_str() {
            "json" | "plain" => data,
            "zstd" => match decompress(&data) {
                Some(b) => b,
                None => {
                    c.warn(ZED, "部分压缩会话损坏或超过容量限制");
                    continue;
                }
            },
            _ => {
                c.warn(ZED, BAD_DATA);
                continue;
            }
        };
        c.bytes[ZED] += raw.len() as u64;
        let Ok(v) = serde_json::from_slice::<Value>(&raw) else {
            c.warn(ZED, BAD_DATA);
            continue;
        };
        if hidden(&v) || !v["subagent_context"].is_null() {
            continue;
        }
        let Some(messages) = v["messages"].as_array() else {
            c.warn(ZED, BAD_DATA);
            continue;
        };
        let mut t = Transcript::default();
        for m in messages {
            if hidden(m) {
                continue;
            }
            if let Some(parts) = m["User"]["content"].as_array() {
                if !hidden(&m["User"]) {
                    texts(&mut t, true, parts);
                }
            } else if let Some(parts) = m["Agent"]["content"].as_array() {
                if !hidden(&m["Agent"]) {
                    texts(&mut t, false, parts);
                }
            } else {
                let user = match m["role"].as_str() {
                    Some("user" | "User") => true,
                    Some("assistant" | "Assistant") => false,
                    _ => continue,
                };
                if let Some(parts) = m["segments"].as_array().or_else(|| m["content"].as_array()) {
                    texts(&mut t, user, parts);
                } else if let Some(s) = m["content"].as_str() {
                    t.push(user, s);
                }
            }
        }
        c.add(
            ZED,
            &sid,
            folder(&folders),
            timestamp(&Value::String(updated)),
            t,
        );
    }
    Ok(())
}

fn texts(t: &mut Transcript, user: bool, parts: &[Value]) {
    for part in parts {
        if hidden(part) {
            continue;
        }
        let text = if part["type"] == "text" {
            part["text"].as_str()
        } else {
            part["Text"].as_str()
        };
        if let Some(s) = text {
            t.push(user, s);
        }
    }
}

fn decompress(bytes: &[u8]) -> Option<Vec<u8>> {
    // 先限制 Zstandard 帧声明的窗口，避免极小的输入诱发过大的解码缓冲区。
    if !bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return None;
    }
    let descriptor = *bytes.get(4)?;
    if descriptor & 0x20 != 0 {
        let start = 5 + [0, 1, 2, 4][(descriptor & 3) as usize];
        let len = [1, 2, 4, 8][(descriptor >> 6) as usize];
        let mut size = [0; 8];
        size[..len].copy_from_slice(bytes.get(start..start + len)?);
        if u64::from_le_bytes(size) > 16 * MIB {
            return None;
        }
    } else if *bytes.get(5)? > 112 {
        return None;
    }
    let mut decoded = Vec::new();
    ruzstd::decoding::StreamingDecoder::new(bytes)
        .ok()?
        .take(16 * MIB + 1)
        .read_to_end(&mut decoded)
        .ok()?;
    (decoded.len() as u64 <= 16 * MIB).then_some(decoded)
}
