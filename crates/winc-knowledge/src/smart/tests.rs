use super::*;
use serde_json::{Value, json};
use std::path::Path;

const EMPTY: &str = r#"{"candidates":[]}"#;

fn note(s: &mut State, project: Id, text: &str) -> Id {
    s.save_activity(Activity {
        project,
        text: text.into(),
        ..Default::default()
    })
    .unwrap()
}

fn fixture() -> (State, Id, Id) {
    let mut s = State::default();
    let project = s.add_project("试验工程", WorkKind::Company).unwrap();
    let id = note(&mut s, project, "复测视口滚动");
    s.smart_config.enabled = true;
    s.smart_config.projects.push(project);
    (s, project, id)
}

fn doc(s: &mut State, project: Id, title: &str) -> Id {
    s.save_article(
        Article {
            project,
            title: title.into(),
            body: format!("{title} 的原文"),
            verified: true,
            ..Default::default()
        },
        0,
    )
    .unwrap()
}

fn batches(s: &State, scope: SmartScope) -> Vec<Batch> {
    plan(s, &s.smart_config, &scope)
}

fn one(s: &State) -> Batch {
    let mut list = batches(s, SmartScope::Incremental);
    assert_eq!(list.len(), 1);
    list.pop().unwrap()
}

fn example(id: Id) -> Value {
    json!({"article":0,"title":"视口复测","body":"先检查缓存，再复测滚动。","reason":"补充复测步骤",
        "tags":["测试"],"sources":[id],"references":[]})
}

fn answer(value: Value) -> String {
    json!({"candidates":[value]}).to_string()
}

#[test]
fn scopes_are_project_and_work_kind_isolated() {
    let (mut s, p, id) = fixture();
    let next = note(&mut s, p, "另一个事项");
    let q = s.add_project("个人", WorkKind::Personal).unwrap();
    let personal = note(&mut s, q, "个人记录");
    note(&mut s, 0, "未绑定");
    doc(&mut s, q, "个人文章");
    assert_eq!(one(&s).sources, vec![id, next]);
    assert!(batches(&s, SmartScope::Selected(vec![personal])).is_empty());
    assert!(batches(&s, SmartScope::Project(q)).is_empty());
    s.smart_config.projects.push(q);
    let list = batches(&s, SmartScope::Full);
    assert_eq!(list.len(), 2);
    assert!(!list[0].user.contains("个人"));
    assert_eq!(list[1].sources, vec![personal]);
    let list = batches(&s, SmartScope::Selected(vec![next, next]));
    assert_eq!(list[0].sources, vec![next]);
    assert!(!list[0].user.contains("滚动"));
    apply(&mut s, &list[0], EMPTY).unwrap();
    assert_eq!(batches(&s, SmartScope::Project(p))[0].sources, vec![id]);
    assert_eq!(
        batches(&s, SmartScope::Selected(vec![next]))[0].sources,
        vec![next]
    );
    assert_eq!(batches(&s, SmartScope::Full)[0].sources, vec![id, next]);
    s.activities[0].kind = WorkKind::Personal;
    assert!(batches(&s, SmartScope::Project(p)).is_empty());
    s.projects[0].kind = WorkKind::Unknown;
    assert_eq!(batches(&s, SmartScope::Full).len(), 3);
    s.smart_config.enabled = false;
    assert!(batches(&s, SmartScope::Full).is_empty());
    s.smart_config.enabled = true;
    s.smart_config.projects.clear();
    assert!(batches(&s, SmartScope::Full).is_empty());
}

#[test]
fn external_source_requires_its_own_grants() {
    let (mut s, p, id) = fixture();
    s.activities[0].source = Source::Session;
    for key in [
        "smart/",
        "smart/5/x",
        "smart/01/x",
        "smart/0/",
        "smart/-1/x",
        "smart/0/external",
    ] {
        s.activities[0].source_key = key.into();
        assert!(!origin_allowed(&s.activities[0], &s.smart_config));
    }
    s.smart_config.native = false;
    s.smart_config.sources[0] = true;
    assert!(batches(&s, SmartScope::Selected(vec![id])).is_empty());
    s.smart_config.unbound_project = p;
    let batch = one(&s);
    s.smart_config.source_paths[0] = "new".into();
    assert!(batches(&s, SmartScope::Full).is_empty());
    assert!(apply(&mut s, &batch, EMPTY).is_err());
    s.activities[0].import_scope = "new".into();
    let root = Path::new("winc-smart-fixture");
    s.activities[0].workspace = root.into();
    assert!(batches(&s, SmartScope::Full).is_empty());
    s.bind(root, p, vec![]).unwrap();
    s.smart_config.unbound_project = 0;
    let batch = one(&s);
    assert_eq!(apply(&mut s, &batch, &answer(example(id))).unwrap(), 1);
    s.smart_config.sources[0] = false;
    assert!(s.accept(s.candidates[0].id).is_err());
}

#[test]
fn only_safe_lines_leave_a_session() {
    let (mut s, _, _) = fixture();
    let a = &mut s.activities[0];
    a.profile = "private-profile".into();
    a.session = "private-session".into();
    a.evidence = "private-identifier".into();
    a.source = Source::Session;
    a.original="复测视口滚动\nD:\\data\\drawing\n138 0000 0000\n邮箱 user@example.invalid\n-----BEGIN PRIVATE KEY-----\nprivate-material\n-----END PRIVATE KEY-----\n缓存命中".into();
    let batch = one(&s);
    let value: Value = serde_json::from_str(&batch.user).unwrap();
    assert_eq!(value["activities"][0]["text"], "复测视口滚动\n缓存命中");
    assert!(!batch.user.contains("private"));
    assert!(!format!("{batch:?}").contains("滚动"));
}

#[test]
fn long_sessions_resume_at_the_unfinished_fragment() {
    let (mut s, _, id) = fixture();
    let text = "😀滚动更新".repeat(2300);
    s.activities[0].text = text.clone();
    let list = batches(&s, SmartScope::Incremental);
    assert!(list.len() > 2);
    let mut seen = String::new();
    for (i, b) in list.iter().enumerate() {
        let v: Value = serde_json::from_str(&b.user).unwrap();
        let row = &v["activities"][0];
        assert_eq!(row["part"], i + 1);
        assert_eq!(row["parts"], list.len());
        seen.push_str(row["text"].as_str().unwrap());
    }
    assert_eq!(seen, text);
    apply(&mut s, &list[0], EMPTY).unwrap();
    assert!(apply(&mut s, &list[1], "truncated").is_err());
    let retry = batches(&s, SmartScope::Incremental);
    assert_eq!(retry.len(), list.len() - 1);
    assert_eq!(retry[0].user, list[1].user);
    for b in retry {
        apply(&mut s, &b, EMPTY).unwrap();
    }
    assert!(batches(&s, SmartScope::Incremental).is_empty());
    s.activities[0].revision += 1;
    assert_eq!(batches(&s, SmartScope::Incremental).len(), list.len());
    assert_eq!(
        batches(&s, SmartScope::Selected(vec![id])).len(),
        list.len()
    );
}

#[test]
fn malformed_or_out_of_scope_answers_are_atomic() {
    let (mut s, _, id) = fixture();
    let other = s.add_project("其他项目", WorkKind::Company).unwrap();
    let foreign = doc(&mut s, other, "图形");
    let another = note(&mut s, other, "其他事项");
    let batch = one(&s);
    let before = s.clone();
    for bad in [
        r#"{"candidates":[],"publish":true}"#,
        r#"{"candidates":[],"candidates":[]}"#,
        r#"{"candidates":[[0,"标题",[],"正文","理由",[2],[]]]}"#,
        r#"[[]]"#,
        r#"{"candidates":[{}]}"#,
    ] {
        assert!(apply(&mut s, &batch, bad).is_err(), "{bad}");
        assert_eq!(s, before);
    }
    for (key, value) in [
        ("article", json!(foreign)),
        ("references", json!([foreign])),
        ("sources", json!([another])),
        ("sources", json!([])),
        ("sources", json!([id, id])),
        ("sources", json!([id.to_string()])),
        ("project", json!(other)),
        ("body", json!("   ")),
        ("title", json!("两个\n标题")),
        ("reason", json!("")),
        ("tags", json!(["user@example.invalid"])),
        ("no_ai", json!(false)),
        ("body", json!("-----BEGIN PRIVATE KEY-----")),
        ("body", json!("138-0000-0000")),
    ] {
        let mut bad = example(id);
        bad[key] = value;
        let reply = json!({"candidates":[example(id),bad]});
        assert!(apply(&mut s, &batch, &reply.to_string()).is_err(), "{key}");
        assert_eq!(s, before);
    }
}

#[test]
fn versions_permissions_and_contents_are_checked_again() {
    let (mut s, p, id) = fixture();
    let reference = doc(&mut s, p, "以前的流程");
    let batch = one(&s);
    let mut changed = batch.clone();
    changed.user.push(' ');
    assert!(validate(&s, &s.smart_config, &changed).is_err());
    s.activities[0].text.push('!');
    assert!(apply(&mut s, &batch, EMPTY).is_err());
    s.activities[0].text.pop();
    s.articles[0].version += 1;
    assert!(apply(&mut s, &batch, EMPTY).is_err());
    s.articles[0].version -= 1;
    s.articles[0].protected = true;
    assert!(apply(&mut s, &batch, EMPTY).is_err());
    s.articles[0].protected = false;
    let mut candidate = example(id);
    candidate["references"] = json!([reference]);
    assert_eq!(apply(&mut s, &batch, &answer(candidate)).unwrap(), 1);
    let c = s.candidates[0].id;
    s.articles[0].no_ai = true;
    assert!(s.accept(c).is_err());
    s.articles[0].no_ai = false;
    s.articles[0].version += 1;
    assert!(s.accept(c).is_err());
    s.articles[0].version -= 1;
    s.activities[0].revision += 1;
    assert!(s.accept(c).is_err());
    s.activities[0].revision -= 1;
    s.activities[0].stale = true;
    assert!(s.accept(c).is_err());
    s.activities[0].stale = false;
    doc(&mut s, p, "视口复测");
    assert!(s.accept(c).is_err());
    assert_eq!(s.candidates[0].decision, Decision::Pending);
    assert!(validate_candidate(&s, &Candidate::default()).is_ok());
}

#[test]
fn dependency_graph_blocks_private_protected_and_stale_records() {
    let (mut s, p, _) = fixture();
    let a = doc(&mut s, p, "上游文章");
    let b = doc(&mut s, p, "下游文章");
    s.articles[1].references.push(a);
    let root = Path::new("smart-private");
    s.bind(root, p, vec![]).unwrap();
    s.activities[0].workspace = root.into();
    s.activities[0].references.push(b);
    let batch = one(&s);
    assert_eq!(batch.versions.len(), 2);
    s.articles[0].protected = true;
    assert!(batches(&s, SmartScope::Full).is_empty());
    s.activities[0].references.clear();
    for mode in 0..7 {
        let doc = &mut s.articles[0];
        doc.protected = mode == 0;
        doc.no_ai = mode == 1;
        doc.verified = mode != 2;
        doc.archived = mode == 3;
        doc.stale = mode == 4;
        doc.module = if mode == 5 {
            "core".into()
        } else {
            String::new()
        };
        doc.branch = if mode == 6 {
            "release".into()
        } else {
            String::new()
        };
        assert!(one(&s).versions.is_empty());
    }
}

#[test]
fn pending_drafts_use_only_explicit_references_and_require_human_review() {
    let (mut s, p, id) = fixture();
    let reference = doc(&mut s, p, "依据");
    doc(&mut s, p, "其他文章");
    let batch = one(&s);
    let mut c = example(id);
    c["references"] = json!([reference]);
    let reply = json!({"candidates":[c,c]}).to_string();
    assert_eq!(apply(&mut s, &batch, &reply).unwrap(), 1);
    assert_eq!(apply(&mut s, &batch, &reply).unwrap(), 0);
    assert_eq!(s.articles.len(), 2);
    assert_eq!(s.candidates[0].decision, Decision::Pending);
    assert_eq!(
        s.candidates[0].source_versions,
        BTreeMap::from([(id, s.activities[0].revision)])
    );
    assert_eq!(
        s.candidates[0].article_versions,
        BTreeMap::from([(reference, 1)])
    );
    s.articles[1].version += 1;
    let new = s.accept(s.candidates[0].id).unwrap();
    let article = s.article(new).unwrap();
    assert_eq!(article.tags, ["测试"]);
    assert_eq!(article.references, [reference]);
    assert_eq!(article.sources, [id]);
    assert_eq!(article.version, 1);
}

#[test]
fn reject_rewording_and_preserve_user_edits() {
    let (mut s, _, id) = fixture();
    let batch = one(&s);
    assert_eq!(apply(&mut s, &batch, &answer(example(id))).unwrap(), 1);
    let c = &mut s.candidates[0];
    c.edited = true;
    c.body = "手工改写".into();
    c.decision = Decision::Deferred;
    assert_eq!(apply(&mut s, &batch, &answer(example(id))).unwrap(), 0);
    assert_eq!(s.candidates[0].body, "手工改写");
    s.candidates[0].decision = Decision::Rejected;
    let mut retry = example(id);
    retry["title"] = json!("新措辞");
    retry["body"] = json!("重新描述步骤");
    assert_eq!(apply(&mut s, &batch, &answer(retry)).unwrap(), 0);
    s.activities[0].revision += 1;
    let batch = one(&s);
    assert_eq!(apply(&mut s, &batch, &answer(example(id))).unwrap(), 1);
    assert_eq!(s.candidates[0].decision, Decision::Rejected);
}

#[test]
fn revision_requires_the_original_title_and_cannot_add_a_cycle() {
    let (mut s, p, id) = fixture();
    let target = doc(&mut s, p, "视口复测");
    let child = doc(&mut s, p, "下游");
    s.articles[1].references.push(target);
    let batch = one(&s);
    let mut c = example(id);
    assert!(apply(&mut s, &batch, &answer(c.clone())).is_err());
    c["article"] = json!(target);
    for r in [target, child] {
        c["references"] = json!([r]);
        assert!(apply(&mut s, &batch, &answer(c.clone())).is_err());
    }
    c["references"] = json!([]);
    c["title"] = json!("擅自改名");
    assert!(apply(&mut s, &batch, &answer(c.clone())).is_err());
    c["title"] = json!("视口复测");
    assert_eq!(apply(&mut s, &batch, &answer(c)).unwrap(), 1);
    assert_eq!(s.candidates[0].base_version, 1);
    assert!(s.candidates[0].article_versions.is_empty());
    s.articles[0].version += 1;
    assert!(s.accept(s.candidates[0].id).is_err());
}

#[test]
fn matching_an_old_article_beats_pinned_recent_articles() {
    let (mut s, p, _) = fixture();
    s.activities[0].text = "检查视口滚动和 TileCache".into();
    let old = doc(&mut s, p, "滚动过渡");
    let tagged = doc(&mut s, p, "缓存");
    s.articles[1].tags.push("tilecache".into());
    for i in 0..20 {
        doc(&mut s, p, &format!("无关{i}"));
        let last = s.articles.last_mut().unwrap();
        last.pinned = true;
        last.body = "无关内容".repeat(200);
    }
    let b = one(&s);
    assert!(b.versions.contains_key(&old));
    assert!(b.versions.contains_key(&tagged));
    let request: Value = serde_json::from_str(&b.user).unwrap();
    assert!(request["articles"].to_string().len() <= 8192);
    assert_eq!(one(&s).user, b.user);
}

#[test]
fn out_of_order_fragments_do_not_suppress_earlier_material() {
    let (mut s, _, _) = fixture();
    s.activities[0].text = "测试".repeat(6000);
    let list = batches(&s, SmartScope::Incremental);
    assert!(list.len() > 2);
    apply(&mut s, list.last().unwrap(), EMPTY).unwrap();
    let remaining = batches(&s, SmartScope::Incremental);
    assert_eq!(remaining.len(), list.len() - 1);
    assert_eq!(remaining[0].user, list[0].user);
    for batch in remaining {
        apply(&mut s, &batch, EMPTY).unwrap();
    }
    assert!(batches(&s, SmartScope::Incremental).is_empty());
}

#[test]
fn full_run_skips_an_already_accepted_note() {
    let (mut s, _, id) = fixture();
    let batch = one(&s);
    let answer = answer(example(id));
    assert_eq!(apply(&mut s, &batch, &answer).unwrap(), 1);
    s.accept(s.candidates[0].id).unwrap();
    let batch = batches(&s, SmartScope::Full).remove(0);
    assert_eq!(apply(&mut s, &batch, &answer).unwrap(), 0);
    assert_eq!(s.candidates.len(), 1);
    assert_eq!(s.articles.len(), 1);
}

#[test]
fn later_suggestion_warns_of_conflict_but_keeps_existing_review() {
    let (mut s, p, id) = fixture();
    let batch = one(&s);
    apply(&mut s, &batch, &answer(example(id))).unwrap();
    let next = note(&mut s, p, "另一次复测");
    let mut c = example(next);
    c["body"] = json!("采用另一组参数。");
    let original = s.candidates[0].clone();
    let batch = one(&s);
    assert_eq!(apply(&mut s, &batch, &answer(c)).unwrap(), 1);
    assert!(s.candidates[1].reason.contains("冲突"));
    assert_eq!(s.candidates[0], original);
}
