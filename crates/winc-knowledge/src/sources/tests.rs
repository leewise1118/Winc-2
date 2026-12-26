use super::*;
use rusqlite::Connection;
use serde_json::json;
use tempfile::tempdir;

fn setup(roots: &[(usize, &Path)]) -> crate::SmartSettings {
    let mut s = crate::SmartSettings::default();
    for &(i, path) in roots {
        s.sources[i] = true;
        s.source_paths[i] = path.display().to_string();
    }
    s
}

fn jsonl(file: &Path, lines: &[Value]) {
    let content = lines
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(file, content).unwrap();
}

#[test]
fn vscode_replays_only_visible_committed_requests() {
    let temp = tempdir().unwrap();
    let user = temp.path().join("User");
    let d = user.join("workspaceStorage/abc");
    let folder = d.join("chatSessions");
    fs::create_dir_all(&folder).unwrap();
    let wd = temp.path().join("sample folder");
    let path = wd
        .display()
        .to_string()
        .replace('\\', "/")
        .replace(' ', "%20");
    let uri = if cfg!(windows) {
        format!("file:///{path}")
    } else {
        format!("file://{path}")
    };
    fs::write(d.join("workspace.json"), json!({"folder":uri}).to_string()).unwrap();
    let sid = "8ba00000-0000-4000-8888-123456789ab0";
    jsonl(
        &folder.join("saved.jsonl"),
        &[
            json!({"kind":0,"v":{"sessionId":sid,"creationDate":1700101111234_i64,
             "inputState":{"inputText":"draft"},"pendingRequests":[{"message":{"text":"queued"}}],
             "requests":[{"message":{"text":"before edit"}},{"message":{"text":"replaced"}}]}}),
            json!({"kind":1,"k":["requests",0,"message","text"],"v":"已发送"}),
            json!({"kind":2,"k":["requests"],"i":1,"v":[
            {"message":{"text":"invisible"},"requestHiddenFromTranscript":true},
            {"message":{"text":"done"},"response":[{"kind":"thinking","value":"thought"},
                {"value":"answer"},{"kind":"toolInvocationSerialized","value":"tool"}]},
            {"message":{"text":"removed"}},
            {"message":{"text":"<!-- vscode-hidden-from-transcript -->\nhidden"},"response":[{"value":"hidden too"}]},
            {"message":{"text":"reverted"},"shouldBeRemovedOnSend":{"requestId":"old"}}]}),
            json!({"kind":3,"k":["requests",3,"message"]}),
        ],
    );
    let bad = folder.join("bad.jsonl");
    fs::write(
        &bad,
        "{\"kind\":0,\"v\":{\"requests\":[{\"message\":\"do not recover\"}]}}\n{\"kind\":",
    )
    .unwrap();
    let empty = user.join("globalStorage/emptyWindowChatSessions");
    fs::create_dir_all(&empty).unwrap();
    fs::write(
        empty.join("empty.json"),
        json!({"requests":[],"inputState":{"inputText":"draft"}}).to_string(),
    )
    .unwrap();
    let s = scan(&setup(&[(VSCODE, &user)]));
    assert_eq!(s.records.len(), 1);
    let r = &s.records[0];
    assert_eq!(r.workspace, wd);
    assert_eq!(r.updated, 1700101111);
    assert_eq!(r.key, session_key(&format!("codex://host/session/{sid}")));
    assert_eq!(r.text, "用户：已发送\n用户：done\n助手：answer");
    assert!(s.warnings.iter().any(|w| w.contains(BAD_DATA)));
}

#[test]
fn codex_and_zed_link_archived_sessions_by_id_only() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let state = Connection::open(root.join("state_5.sqlite")).unwrap();
    state.execute_batch("CREATE TABLE threads(id TEXT,cwd TEXT,updated_at INTEGER,originator TEXT,thread_source TEXT,archived INTEGER);
       INSERT INTO threads VALUES('ok','',1234,'zed',NULL,1),('child','',1234,'zed','subagent',0),
       ('only-index','',1234,'Codex Desktop',NULL,0), ('desktop','',5678,'Codex Desktop',NULL,0);").unwrap();
    state
        .execute(
            "UPDATE threads SET cwd=? WHERE id='ok'",
            [root.to_str().unwrap()],
        )
        .unwrap();
    let history = Connection::open(root.join("thread_history_1.sqlite")).unwrap();
    history.execute_batch("CREATE TABLE thread_items(thread_id TEXT,item_type TEXT,item_json TEXT,rollout_ordinal INTEGER);").unwrap();
    for sid in ["ok", "child", "desktop"] {
        let item = json!({"type":"userMessage","content":[{"type":"text","text":"问题"},{"type":"inputImage","text":"not text"}]});
        history
            .execute(
                "INSERT INTO thread_items VALUES (?1,'userMessage',?2,0)",
                [sid, &item.to_string()],
            )
            .unwrap();
        for phase in ["analysis", "commentary", "final_answer"] {
            let item = json!({"type":"agentMessage","phase":phase,"text":phase});
            history
                .execute(
                    "INSERT INTO thread_items VALUES (?1,'agentMessage',?2,1)",
                    [sid, &item.to_string()],
                )
                .unwrap();
        }
    }
    let side = root.join("db/0-stable");
    fs::create_dir_all(&side).unwrap();
    let db = Connection::open(side.join("db.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE sidebar_threads(session_id TEXT,agent_id TEXT,folder_paths TEXT,archived INTEGER);").unwrap();
    db.execute(
        "INSERT INTO sidebar_threads VALUES ('ok','codex-acp',?,1)",
        [root.to_str().unwrap()],
    )
    .unwrap();
    db.execute_batch("INSERT INTO sidebar_threads VALUES('missing','claude-acp','',0);")
        .unwrap();
    drop((state, history, db));
    let s = scan(&setup(&[(ZED, root)]));
    assert!(s.records.is_empty(), "没有开启 Codex 时不能读取共享历史");
    let s = scan(&setup(&[(ZED, root), (CODEX, root)]));
    assert_eq!(s.records.len(), 2);
    assert!(
        s.records
            .iter()
            .all(|r| r.text == "用户：问题\n助手：final_answer")
    );
    let zed = s
        .records
        .iter()
        .find(|r| r.origin == "Zed · Codex")
        .unwrap();
    assert_eq!(zed.index, CODEX, "权限随正文来源撤销");
    assert_eq!(zed.workspace, root);
    assert_eq!(zed.key, session_key("ok"));
    assert_eq!(s.records.iter().filter(|r| r.key == zed.key).count(), 1);
    let state = Connection::open(root.join("state_5.sqlite")).unwrap();
    state
        .execute("UPDATE threads SET cwd='' WHERE id='ok'", [])
        .unwrap();
    drop(state);
    let s = scan(&setup(&[(ZED, root), (CODEX, root)]));
    assert_eq!(s.records.len(), 1, "不能用侧栏目录提升空工作区正文的授权");
    assert_eq!(s.records[0].key, session_key("desktop"));
    assert!(s.warnings.iter().any(|w| w.contains(AMBIGUOUS)));
}

#[test]
fn zed_json_zstd_and_acp_exclude_thoughts_drafts_and_children() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let dir = root.join("data/threads");
    fs::create_dir_all(&dir).unwrap();
    let threads = Connection::open(dir.join("threads.db")).unwrap();
    threads
        .execute_batch("CREATE TABLE threads(id TEXT,data_type TEXT,data BLOB,parent_id TEXT);")
        .unwrap();
    let plain=json!({"messages":[{"User":{"content":[{"Text":"Zed question"},{"Mention":{"content":"private"}}]}},
         {"Agent":{"content":[{"Thinking":{"text":"hidden"}},{"Text":"Zed answer"}]}},
         {"role":"user","is_hidden":true,"segments":[{"type":"text","text":"hidden"}]}],
         "draft_prompt":[{"text":"draft"}]}).to_string();
    for sid in ["plain", "child"] {
        let parent = if sid == "child" { "plain" } else { "" };
        threads
            .execute(
                "INSERT INTO threads VALUES(?1,'json',?2,?3)",
                [sid, plain.as_str(), parent],
            )
            .unwrap();
    }
    // 一个单段、原始块的 Zstandard 帧，测试不依赖外部压缩程序。
    assert!(plain.len() < 1024);
    let mut zstd = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x00];
    zstd.extend_from_slice(&(plain.len() as u32 * 8 + 1).to_le_bytes()[..3]);
    zstd.extend_from_slice(plain.as_bytes());
    threads
        .execute(
            "INSERT INTO threads VALUES('compressed','zstd',?1,NULL)",
            [zstd],
        )
        .unwrap();
    drop(threads);
    let side = root.join("data/db/0-stable");
    fs::create_dir_all(&side).unwrap();
    let db = Connection::open(side.join("db.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE sidebar_threads(session_id TEXT,agent_id TEXT,archived INTEGER);
        INSERT INTO sidebar_threads VALUES('match','codex-acp',1);",
    )
    .unwrap();
    drop(db);
    let log = root.join("state/acp/codex");
    fs::create_dir_all(&log).unwrap();
    jsonl(
        &log.join("app-server.log"),
        &[
            json!({"method":"item/completed","params":{"threadId":"not-indexed","item":{"type":"userMessage","content":[{"type":"text","text":"probe"}]}}}),
            json!({"method":"item/completed","params":{"threadId":"match","item":{"type":"userMessage","content":[{"type":"text","text":"linked"}]}}}),
        ],
    );
    let s = scan(&setup(&[(ZED, root)]));
    assert_eq!(s.records.len(), 3, "{:?}", s.warnings);
    assert_eq!(
        s.records
            .iter()
            .filter(|r| r.text == "用户：Zed question\n助手：Zed answer")
            .count(),
        2
    );
    assert!(s.records.iter().any(|r| r.text == "用户：linked"));
}

#[test]
fn claude_skips_synthetic_messages_and_nested_agents() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("projects/example");
    fs::create_dir_all(dir.join("subagents")).unwrap();
    let data = [
        json!({"type":"user","message":{"role":"user","content":"local request"},"cwd":root,"sessionId":"claude","timestamp":"2026-07-05T12:34:00Z"}),
        json!({"type":"user","isSidechain":true,"message":{"role":"user","content":"other"},"sessionId":"claude"}),
        json!({"type":"assistant","message":{"role":"assistant","content":[
             {"type":"thinking","text":"ignore"},{"type":"tool_use","text":"ignore"},{"type":"text","text":"done"}]},"sessionId":"claude"}),
        json!({"type":"user","message":{"role":"user","content":"password=example"},"sessionId":"claude"}),
    ];
    jsonl(&dir.join("example.jsonl"), &data);
    jsonl(
        &dir.join("subagents/agent-other.jsonl"),
        &[json!({"type":"user","message":{"role":"user","content":"child"},"sessionId":"other"})],
    );
    let result = scan(&setup(&[(CLAUDE, root)]));
    assert_eq!(result.records.len(), 1);
    assert_eq!(result.records[0].text, "用户：local request\n助手：done");
    assert_eq!(result.records[0].workspace, root);
}

#[test]
fn chatgpt_uses_current_visible_branch_and_rejects_cycles() {
    let tmp = tempdir().unwrap();
    let file = tmp.path().join("conversations.json");
    let msg = |role: &str, text: &str| json!({"author":{"role":role},"content":{"content_type":"text","parts":[text]}});
    let mut secret = msg("assistant", "hidden");
    secret["metadata"] = json!({"is_visually_hidden_from_conversation":true});
    let all = json!([
      {"id":"bad","current_node":"cycle","mapping":{"cycle":{"parent":"cycle"}}},
      {"conversation_id":"cg","is_archived":true,"update_time":1700000000.2,
       "current_node":"ok","mapping":{
          "system":{"parent":null,"message":msg("system","system rules")},
          "q":{"parent":"system","message":msg("user","question")},
          "unused":{"parent":"q","message":msg("assistant","old answer")},
          "private":{"parent":"q","message":secret},
          "ok":{"parent":"private","message":msg("assistant","visible")}
       }}
    ]);
    fs::write(&file, all.to_string()).unwrap();
    let result = scan(&setup(&[(GPT, &file)]));
    assert_eq!(result.records.len(), 1);
    assert_eq!(result.records[0].text, "用户：question\n助手：visible");
    assert_eq!(result.records[0].updated, 1700000000);
    assert!(result.records[0].workspace.as_os_str().is_empty());
    assert!(result.warnings.iter().any(|s| s.contains(BAD_DATA)));
    assert!(scan(&crate::SmartSettings::default()).records.is_empty());
}

#[test]
fn bounded_transcript_keeps_latest_turn_and_first_question() {
    let mut t = Transcript::default();
    t.push(true, "第一个问题");
    t.push(false, &"多".repeat(100_000));
    t.push(true, "最新一次提问");
    assert!(t.clipped && t.text.len() <= 192 * 1024);
    assert!(t.text.starts_with("用户：第一个问题"));
    assert!(t.text.ends_with("用户：最新一次提问"));
}

#[test]
fn secret_and_reasoning_blocks_across_fragments_do_not_reach_evidence() {
    let mut t = Transcript::default();
    t.push(
        true,
        "复现路径\n-----BEGIN OPENSSH PRIVATE KEY-----\nprivate material",
    );
    t.push(true, &"伪数据".repeat(100_000));
    t.push(
        true,
        "private tail\n-----END OPENSSH PRIVATE KEY-----\n继续验证",
    );
    t.push(false, "前缀 <think>\n内部草稿");
    t.push(false, "后半段\n</think>\n验证完成");
    t.push(false, "测试号码 138-0000-0000");
    assert_eq!(t.text, "用户：复现路径\n用户：继续验证\n助手：验证完成");
    assert!(!t.clipped);
}

#[test]
fn conflicting_locations_cannot_fall_back_to_unbound_permission() {
    let temp = tempdir().unwrap();
    let wd = temp.path();
    let mut c = Collector::default();
    let text = || {
        let mut t = Transcript::default();
        t.push(true, "同一条会话");
        t
    };
    c.add(CODEX, "known", Some(wd.to_owned()), 1, text());
    c.add(ZED, "known", Some(PathBuf::new()), 2, text());
    c.add(CODEX, "conflict", Some(wd.to_owned()), 1, text());
    c.add(ZED, "conflict", Some(wd.join("other")), 2, text());
    c.add(
        VSCODE,
        "remote",
        workspace("vscode-remote://remote/path"),
        1,
        text(),
    );
    c.add(GPT, "remote", Some(PathBuf::new()), 2, text());
    let result = c.finish();
    assert_eq!(result.records.len(), 1);
    assert_eq!(result.records[0].workspace, wd);
    assert_eq!(result.records[0].key, session_key("known"));
    assert!(result.warnings.iter().any(|s| s.contains(AMBIGUOUS)));
    assert!(!format!("{result:?}").contains("同一条会话"));
}

#[cfg(unix)]
#[test]
fn symlinked_history_does_not_escape_selected_directory() {
    let t = tempdir().unwrap();
    let selected = t.path().join("chatSessions");
    fs::create_dir_all(&selected).unwrap();
    let outside = t.path().join("outside.json");
    fs::write(
        &outside,
        r#"{"requests":[{"message":{"text":"not allowed"}}]}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(outside, selected.join("linked.json")).unwrap();
    assert!(scan(&setup(&[(VSCODE, &selected)])).records.is_empty());
}
