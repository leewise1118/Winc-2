use super::*;
use crate::{Activity, Decision, WorkKind};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;

fn sample() -> (tempfile::TempDir, Store, SmartSettings) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path().join("test")).unwrap();
    let p = store
        .update(|s| s.add_project("绘图", WorkKind::Company))
        .unwrap();
    let cfg = SmartSettings {
        native: true,
        enabled: true,
        model: "fixture".into(),
        endpoint: "http://127.0.0.1:9999/v1/chat/completions".into(),
        projects: vec![p],
        ..Default::default()
    };
    (tmp, store, cfg)
}

fn server(
    reply: impl FnOnce(Value) -> (u16, String) + Send + 'static,
) -> (String, thread::JoinHandle<()>) {
    let listen = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!(
        "http://{}/v1/chat/completions",
        listen.local_addr().unwrap()
    );
    let thread = thread::spawn(move || {
        let (mut connection, _) = listen.accept().unwrap();
        let mut input = BufReader::new(&connection);
        let mut n = 0;
        for line in input.by_ref().lines() {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            if let Some(len) = line.to_lowercase().strip_prefix("content-length: ") {
                n = len.parse().unwrap();
            }
        }
        assert!(n > 0 && n < 200_000);
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes).unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["model"], "fixture");
        assert_eq!(v["stream"], false);
        let req = serde_json::from_str(v["messages"][1]["content"].as_str().unwrap()).unwrap();
        let (status, body) = reply(req);
        let data=json!({"choices":[{"message":{"role":"assistant","content":body},"finish_reason":"stop"}]}).to_string();
        write!(connection,"HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
    });
    (url, thread)
}

fn run(store: &Store, c: &SmartSettings, auto: bool, stop: &AtomicBool) -> Result<String, String> {
    execute(
        store,
        c,
        SmartScope::Incremental,
        auto,
        stop,
        |_| {},
        || Ok((0, 0)),
    )
}

fn note(s: &mut State) -> Result<u64, String> {
    s.save_activity(Activity {
        project: s.projects[0].id,
        text: "固定视口后缩放".into(),
        ..Default::default()
    })
}

#[test]
fn calendar_and_restart_use_the_last_elapsed_boundary() {
    use chrono::TimeZone;
    let at = |day, hour| {
        chrono::Local
            .with_ymd_and_hms(2026, 12, day, hour, 0, 0)
            .unwrap()
            .timestamp()
    };
    let mut s = State::default();
    s.smart_config.enabled = true;
    s.smart_config.scheduled = true;
    s.checkpoints.insert(THROUGH.into(), "2026-12-24".into());
    s.smart_config.cadence = crate::SmartCadence::Friday;
    assert!(!due(&s, at(25, 17)));
    assert!(due(&s, at(25, 18)));
    assert!(due(&s, at(28, 9)));
    s.checkpoints.insert(THROUGH.into(), "2026-12-25".into());
    assert!(!due(&s, at(28, 9)));
    s.smart_config.cadence = crate::SmartCadence::MonthEnd;
    assert!(!due(&s, at(31, 17)));
    assert!(due(&s, at(31, 18)));
}

#[test]
fn overlapping_windows_cannot_start_a_second_job() {
    let (_tmp, store, c) = sample();
    store
        .update(|s| {
            s.smart_config = c.clone();
            Ok(())
        })
        .unwrap();
    let lock = std::fs::File::create(store.root().join(".curation.lock")).unwrap();
    lock.try_lock().unwrap();
    assert_eq!(
        run(&store, &c, false, &AtomicBool::default()),
        Err(BUSY.into())
    );
    drop(lock);
    run(&store, &c, false, &AtomicBool::default()).unwrap();
}

#[test]
fn revoking_the_model_during_a_batch_discards_its_reply() {
    let (_tmp, store, mut c) = sample();
    let other = store.clone();
    let (url, handle) = server(move |_| {
        other
            .update(|s| {
                s.smart_config.enabled = false;
                Ok(())
            })
            .unwrap();
        (200, json!({"candidates":[]}).to_string())
    });
    c.endpoint = url;
    store
        .update(|s| {
            s.smart_config = c.clone();
            note(s)
        })
        .unwrap();
    assert_eq!(
        run(&store, &c, false, &AtomicBool::default()),
        Err(CHANGED.into())
    );
    handle.join().unwrap();
    let s = store.load().unwrap();
    assert!(!s.smart_config.enabled && s.candidates.is_empty() && s.checkpoints.is_empty());
}

#[test]
fn schedule_coalesces_missed_windows_and_restore_requires_new_consent() {
    let (_tmp, store, mut c) = sample();
    let t = chrono::Local::now()
        .date_naive()
        .and_hms_opt(9, 0, 0)
        .unwrap()
        .and_local_timezone(chrono::Local)
        .unwrap()
        .timestamp();
    store
        .update(|s| {
            assert!(configure(s, c.clone(), t).is_err());
            c.enabled = false;
            configure(s, c.clone(), t)?;
            c.enabled = true;
            c.scheduled = true;
            configure(s, c.clone(), t)?;
            assert!(!due(s, t));
            assert!(due(s, t + 10 * 3600));
            assert!(due(s, t + 4 * 86400));
            Ok(())
        })
        .unwrap();
    let backup = store.backup().unwrap();
    store.restore(&backup).unwrap();
    let state = store.load().unwrap();
    assert!(!state.smart_config.enabled && !state.smart_config.scheduled);
    assert!(!due(&state, t + 86400 * 10));
}

#[test]
fn endpoints_are_deliberate_and_do_not_use_inline_keys() {
    let (_tmp, store, mut c) = sample();
    for src in [
        "file:///data",
        "http://host.invalid/v1",
        "https://me@example.invalid/chat",
        "https://example.invalid/path?key=k",
        "http://localhost.attacker.invalid/path",
    ] {
        c.endpoint = src.into();
        assert!(c.check(&store.load().unwrap()).is_err());
    }
    c.endpoint = "https://model.invalid/v1/chat/completions".into();
    assert!(c.check(&store.load().unwrap()).is_ok());
    c.key_env = "sk-never-paste-one".into();
    assert!(c.check(&store.load().unwrap()).is_err());
}

#[test]
fn delayed_model_reply_cannot_overwrite_a_source_change() {
    let (_tmp, store, mut c) = sample();
    let source = store.update(note).unwrap();
    let other = store.clone();
    let (url, handle) = server(move |_| {
        other
            .update(|s| {
                let mut a = s.activity(source).unwrap().clone();
                a.text = "补充人工证据".into();
                s.save_activity(a)
            })
            .unwrap();
        (200, json!({"candidates":[]}).to_string())
    });
    c.endpoint = url;
    store
        .update(|s| {
            s.smart_config = c.clone();
            Ok(())
        })
        .unwrap();
    assert!(run(&store, &c, false, &AtomicBool::default()).is_err());
    handle.join().unwrap();
    let s = store.load().unwrap();
    assert!(!s.checkpoints.keys().any(|x| x.starts_with("smart/")));
    assert_eq!(s.activity(source).unwrap().text, "补充人工证据");
}

#[test]
fn cancelled_network_response_has_no_side_effects_on_review_or_checkpoint() {
    let (_tmp, store, mut c) = sample();
    let stop = Arc::new(AtomicBool::default());
    let signal = stop.clone();
    let (url, handle) = server(move |_| {
        signal.store(true, Ordering::Release);
        (200, json!({"candidates":[]}).to_string())
    });
    c.endpoint = url;
    store
        .update(|s| {
            s.smart_config = c.clone();
            note(s)
        })
        .unwrap();
    let message = run(&store, &c, false, &stop).unwrap_err();
    assert!(message.contains("已停止"));
    handle.join().unwrap();
    let s = store.load().unwrap();
    assert!(s.candidates.is_empty() && s.checkpoints.is_empty());
}

#[test]
fn failed_daily_request_keeps_pending_work_and_sanitizes_history() {
    let (_tmp, store, mut c) = sample();
    let (url, handle) = server(|_| (503, "private provider diagnostic".to_owned()));
    c.endpoint = url;
    c.scheduled = true;
    store
        .update(|s| {
            s.smart_config = c.clone();
            note(s)
        })
        .unwrap();
    let err = run(&store, &c, true, &AtomicBool::default()).unwrap_err();
    handle.join().unwrap();
    assert!(err.contains("503"));
    let s = store.load().unwrap();
    assert!(!s.smart_history[0].contains("private"));
    assert!(!due(&s, now()));
    assert!(due(&s, now() + 1900));
    assert_eq!(smart::plan(&s, &c, &SmartScope::Incremental).len(), 1);
}

#[test]
fn export_to_review_and_continuation_runs_only_once() {
    let (tmp, store, mut c) = sample();
    let (url, handle) = server(move |q| {
        let src = q["activities"][0]["id"].as_u64().unwrap();
        assert!(
            q["activities"][0]["text"]
                .as_str()
                .unwrap()
                .contains("固定视口")
        );
        (200,json!({"candidates":[{"article":0,"title":"缩放验收","body":"使用同一视口对照测试。","tags":["性能"],"reason":"对比测试条件。","sources":[src]}]}).to_string())
    });
    let export = tmp.path().join("conversations.json");
    let save = |lines: Vec<&str>| {
        let body = json!([{"id":"example","current_node":"a","mapping":{"a":{"parent":null,
            "message":{"author":{"role":"user"},"content":{"content_type":"text","parts":lines}}}}}]);
        std::fs::write(&export, body.to_string()).unwrap();
    };
    save(vec!["固定视口"]);
    c.native = false;
    c.sources[4] = true;
    c.source_paths[4] = export.to_str().unwrap().to_owned();
    c.unbound_project = c.projects[0];
    c.endpoint = url;
    store
        .update(|s| {
            s.smart_config = c.clone();
            Ok(())
        })
        .unwrap();
    let stop = AtomicBool::default();
    run(&store, &c, false, &stop).unwrap();
    handle.join().unwrap();
    run(&store, &c, false, &stop).unwrap(); // Server gone: any extra request would fail.
    store
        .update(|s| {
            assert_eq!(
                (s.activities.len(), s.candidates.len(), s.articles.len()),
                (1, 1, 0)
            );
            assert_eq!(s.candidates[0].decision, Decision::Pending);
            let id = s.accept(s.candidates[0].id)?;
            assert_eq!(s.article(id).unwrap().tags, ["性能"]);
            Ok(())
        })
        .unwrap();
    save(vec!["固定视口", "仅增加续聊"]);
    let (url, handle) = server(|q| {
        assert_eq!(q["activities"].as_array().unwrap().len(), 1);
        let text = q["activities"][0]["text"].as_str().unwrap();
        assert!(text.contains("仅增加续聊") && !text.contains("固定视口"));
        (200, json!({"candidates":[]}).to_string())
    });
    c.endpoint = url;
    store
        .update(|s| {
            s.smart_config = c.clone();
            Ok(())
        })
        .unwrap();
    run(&store, &c, false, &stop).unwrap();
    handle.join().unwrap();
    assert_eq!(store.load().unwrap().activities.len(), 2);
}
