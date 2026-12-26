use super::*;

#[test]
fn dated_turns_retain_evidence_across_days_and_followup() {
    let root = Path::new("test-project");
    let record = Json::parse(
        r#"{
        "time": 1700000000, "profile": "test", "sessionId": "stable",
        "messages": [
            [true, "CAD-1842 缩放卡顿"],
            [false, "private tool details", {"kind":"shell"}],
            [false, "已复现，待回归"],
            [true, "验证修复"],
            [false, "等待复测"]
        ],
        "turns": [[0, 1700000000, ["42"]], [3, 1700172800, []]]
    }"#,
    )
    .unwrap();
    let rows = session_activities(root, &record);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].day, rows[1].day);
    assert!(!rows[0].original.contains("private tool details"));
    assert!(rows[0].original.contains("已复现，待回归"));
    assert!(!rows[0].original.contains("等待复测"));
    assert_eq!(rows[1].references, vec![42]);
    assert_eq!(rows[1].minutes, 0);
    assert!(!rows[1].confirmed);
    assert_ne!(rows[0].source_key, rows[1].source_key);
    assert_ne!(
        rows[0].source_key,
        session_activities(Path::new("other"), &record)[0].source_key
    );
    let mut state = winc_knowledge::State::default();
    for row in rows.iter().chain(&rows) {
        state.ingest(row.clone()).unwrap();
    }
    assert_eq!(state.activities.len(), 2);
}

#[test]
fn old_history_does_not_invent_turn_times_or_shift_after_resume() {
    let mut record = Json::parse(
        r#"{"profile":"agent","sessionId":"a","time":1699000000,
        "messages":[[true,"one"],[false,"answer"],[true,"two"]]
    }"#,
    )
    .unwrap();
    let root = Path::new("legacy");
    let rows = session_activities(root, &record);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].evidence.contains("日期待核对"));
    assert!(rows[0].original.contains("two"));
    let mut stamps = turns(&record);
    stamps.insert(
        3,
        Turn {
            at: 1700172800,
            references: vec![u64::MAX],
        },
    );
    if let Json::Object(fields) = &mut record {
        fields.insert("time".into(), Json::Number(1700172800.));
        fields.insert("turns".into(), turns_json(&stamps));
        let Some(Json::Array(messages)) = fields.get_mut("messages") else {
            panic!()
        };
        messages.push(Json::parse(r#"[true,"new prompt"]"#).unwrap());
    }
    let resumed = session_activities(root, &record);
    assert_eq!(resumed.len(), 2);
    assert_eq!(resumed[0].source_key, rows[0].source_key);
    assert_eq!(resumed[0].day, rows[0].day);
    assert_eq!(resumed[1].references, vec![u64::MAX]);
}

#[test]
fn busy_session_menu_uses_only_completed_turns() {
    let mut c = Conversation::default();
    c.cwd = PathBuf::from("fixture");
    c.controls.profile = Some("test".into());
    c.session = Some("id".into());
    c.busy = true;
    c.messages = vec![
        (true, "first".into()),
        (false, "result".into()),
        (true, "in progress".into()),
    ];
    c.turn_start = 2;
    c.turns.insert(
        0,
        Turn {
            at: 1600000000,
            references: Vec::new(),
        },
    );
    c.turns.insert(
        2,
        Turn {
            at: 1600010000,
            references: Vec::new(),
        },
    );
    let source = c.knowledge_record();
    let archived = c.history_record();
    c.deleted = true; // Keep this synthetic transcript out of on-disk history.
    let (root, record) = source.unwrap();
    let records = session_activities(&root, &record);
    assert_eq!(records.len(), 1);
    assert!(!records[0].original.contains("in progress"));
    let from_disk = session_activities(&root, &archived.unwrap());
    assert_eq!(from_disk.len(), 1);
    assert_eq!(records[0].source_key, from_disk[0].source_key);
    assert!(!from_disk[0].original.contains("in progress"));
}
