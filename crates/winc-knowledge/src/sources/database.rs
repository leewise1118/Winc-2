use super::*;
use rusqlite::{Connection, OpenFlags, Result};

pub(super) fn read(path: &Path) -> Result<Connection> {
    if !local(path) || !path.is_file() || fs::metadata(path).is_ok_and(|m| m.len() > 2048 * MIB) {
        return Err(rusqlite::Error::InvalidPath(path.to_owned()));
    }
    // SQLite 自行处理已提交的 WAL。拒绝指向根目录之外的旁文件。
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut child = path.as_os_str().to_os_string();
        child.push(suffix);
        if !local(Path::new(&child)) {
            return Err(rusqlite::Error::InvalidPath(path.to_owned()));
        }
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::from_millis(150))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")?;
    Ok(db)
}

// 表名和列名由程序固定，兼容部分早期版本缺少可选列。
pub(super) fn columns(db: &Connection, table: &str) -> Result<BTreeSet<String>> {
    let _: i64 = db.query_row(
        "SELECT 1 FROM sqlite_schema WHERE type='table' AND name=? AND sql NOT LIKE 'CREATE VIRTUAL%'",
        [table],
        |r| r.get(0),
    )?;
    let mut s = db.prepare("SELECT name FROM pragma_table_info(?)")?;
    s.query_map([table], |r| r.get(0))?.collect()
}

pub(super) fn optional(cols: &BTreeSet<String>, name: &str, fallback: &str) -> String {
    if cols.contains(name) {
        format!("coalesce({name},{fallback})")
    } else {
        fallback.into()
    }
}

pub(super) fn codex(c: &mut Collector, root: &Path) {
    let state = root.join("state_5.sqlite");
    let history = root.join("thread_history_1.sqlite");
    if !local(&state) || !local(&history) || !state.is_file() || !history.is_file() {
        c.warn(
            CODEX,
            "请选择同时含 state_5.sqlite、thread_history_1.sqlite 的 Codex 目录",
        );
        return;
    }
    if read_history(c, &state, &history).is_err() {
        c.warn(CODEX, NOT_READABLE);
    }
}

fn read_history(c: &mut Collector, state: &Path, history: &Path) -> Result<()> {
    let meta = read(state)?;
    let data = read(history)?;
    let cols = columns(&meta, "threads")?;
    let item_cols = columns(&data, "thread_items")?;
    let f = |name| optional(&cols, name, "''");
    let mut head = meta.prepare(&format!(
        "SELECT id, {}, {}, {}, {}, {}, {}, {} FROM threads
         WHERE length(id) BETWEEN 1 AND 1024 ORDER BY 3 DESC LIMIT 4097",
        f("cwd"),
        optional(&cols, "updated_at", "0"),
        f("source"),
        f("originator"),
        f("thread_source"),
        f("attached_thread_parent_id"),
        f("agent_role")
    ))?;
    let order = if item_cols.contains("rollout_ordinal") {
        "rollout_ordinal"
    } else {
        "rowid"
    };
    let mut items = data.prepare(&format!(
        "SELECT item FROM (
         SELECT {order} AS pos, CASE WHEN length(CAST(item_json AS BLOB))<=2097152 THEN item_json END AS item
         FROM thread_items
        WHERE thread_id=? AND item_type IN ('userMessage','agentMessage')
        AND CASE WHEN length(CAST(item_json AS BLOB))>2097152 THEN 1 WHEN json_valid(item_json) THEN
        (item_type='userMessage' OR json_extract(item_json,'$.phase')='final_answer') ELSE 1 END
        ORDER BY {order} DESC LIMIT 8193) ORDER BY pos ASC"
    ))?;
    let rows = head.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
        ))
    })?;
    for (n, row) in rows.enumerate() {
        if n == ENTRY_LIMIT || c.bytes[CODEX] > 512 * MIB {
            c.warn(CODEX, TOO_LARGE);
            break;
        }
        let Ok((sid, cwd, time, source, origin, kind, parent, role)) = row else {
            c.warn(CODEX, BAD_DATA);
            continue;
        };
        if !parent.is_empty()
            || !role.is_empty()
            || [&source, &origin, &kind]
                .iter()
                .any(|s| test_source(s) || s.to_ascii_lowercase().contains("subagent"))
        {
            continue;
        }
        let mut transcript = Transcript::default();
        let Ok(rows) = items.query_map([&sid], |row| row.get::<_, Option<String>>(0)) else {
            c.warn(CODEX, BAD_DATA);
            continue;
        };
        for (i, item) in rows.enumerate() {
            if i == 8192 {
                c.warn(CODEX, TOO_LARGE);
            }
            if c.bytes[CODEX] > 512 * MIB {
                c.warn(CODEX, TOO_LARGE);
                break;
            }
            match item {
                Ok(Some(raw)) => {
                    c.bytes[CODEX] += raw.len() as u64;
                    if let Ok(v) = serde_json::from_str(&raw) {
                        visible_item(&mut transcript, &v);
                    } else {
                        c.warn(CODEX, BAD_DATA);
                    }
                }
                Ok(None) => c.warn(CODEX, TOO_LARGE),
                Err(_) => {
                    c.warn(CODEX, BAD_DATA);
                    break;
                }
            }
        }
        // 同时保留已归档的根会话。无正文的标题、预览和草稿均不能作为工作证据。
        c.add(
            CODEX,
            &sid,
            workspace(&cwd),
            timestamp(&Value::from(time)),
            transcript,
        );
    }
    Ok(())
}

pub(super) fn visible_item(t: &mut Transcript, item: &Value) {
    if hidden(item) {
        return;
    }
    match item["type"].as_str() {
        Some("userMessage") => {
            if let Some(parts) = item["content"].as_array() {
                for p in parts {
                    if p["type"] == "text"
                        && !hidden(p)
                        && let Some(s) = p["text"].as_str()
                    {
                        t.push(true, s);
                    }
                }
            }
        }
        Some("agentMessage") if item["phase"] == "final_answer" => {
            if let Some(text) = item["text"].as_str() {
                t.push(false, text);
            }
        }
        _ => {}
    }
}
