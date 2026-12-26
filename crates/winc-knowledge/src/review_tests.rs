use crate::*;
use chrono::{Local, TimeZone};

fn time(month: u32, day: u32, h: u32, m: u32) -> i64 {
    Local
        .with_ymd_and_hms(2026, month, day, h, m, 0)
        .single()
        .unwrap()
        .timestamp()
}
fn sample() -> (State, Id, Id) {
    let mut s = State::default();
    let p = s.add_project("ZWCAD", WorkKind::Company).unwrap();
    let id = s.alloc();
    s.activities.push(Activity {
        id,
        project: p,
        kind: WorkKind::Company,
        source: Source::Session,
        day: "2026-12-25".into(),
        time: "16:30".into(),
        recorded: time(12, 25, 16, 30),
        reviewed: true,
        text: "性能测试".into(),
        task: "CAD-1842".into(),
        minutes: 30,
        confirmed: true,
        contribution: "复现缩放抖动".into(),
        result: "固定视口与样例后复测".into(),
        evidence: "复测记录".into(),
        original: "不可自动公开的会话原文".into(),
        revision: 1,
        ..Default::default()
    });
    (s, p, id)
}

#[test]
fn weekly_rebuild_groups_late_evidence_without_overwriting_manual_edits() {
    let (mut s, _, first) = sample();
    let date = time(12, 25, 17, 10);
    s.run_jobs(date, None).unwrap();
    assert_eq!(s.candidates.len(), 1);
    let id = s.candidates[0].id;
    let mut next = s.activities[0].clone();
    next.id = s.alloc();
    next.evidence = "补充复测记录".into();
    let second = next.id;
    s.activities.push(next);
    s.run_jobs(date, None).unwrap();
    let c = s.candidate(id).unwrap().clone();
    assert_eq!(c.sources, vec![first, second]);
    assert!(c.body.contains("补充复测记录"));
    s.run_jobs(date, Some(2)).unwrap();
    assert_eq!(s.candidates, vec![c]);
    s.activities[0].revision += 1;
    s.activities[0].result = "另一个结论".into();
    s.run_jobs(date, None).unwrap();
    assert_eq!(s.candidates.len(), 1);
    assert!(s.candidates[0].body.contains("另一个结论"));
    assert!(s.candidates[0].body.contains("固定视口"));
    s.candidates[0].edited = true;
    s.candidates[0].body = "人工草稿".into();
    s.activities[0].revision += 1;
    s.run_jobs(date, None).unwrap();
    assert_eq!(s.candidates.len(), 1);
    assert_eq!(s.candidates[0].body, "人工草稿");
    assert!(s.accept(id).is_err());
}

#[test]
fn report_respects_contract_scope_and_reviewed_secondary_evidence() {
    let (mut s, project, first) = sample();
    let other = s.add_project("另一个项目", WorkKind::Company).unwrap();
    let contract = s
        .save_article(
            Article {
                title: "合约".into(),
                project,
                body: "- CAD-184\n- CAD-1842".into(),
                ..Default::default()
            },
            0,
        )
        .unwrap();
    let mut row = s.activities[0].clone();
    s.activities[0].reviewed = false;
    row.id = s.alloc();
    let secondary = row.id;
    row.duplicate_of = first;
    row.evidence = "客户甲方联系人".into();
    s.activities.push(row.clone());
    row.id = s.alloc();
    row.project = other;
    row.duplicate_of = 0;
    row.result = "另一个项目的记录".into();
    s.activities.push(row);
    let (body, sources) = s
        .report_with_sources("2026-01-01", "2026-12-31", 0, contract)
        .unwrap();
    assert_eq!(sources, vec![secondary]);
    assert!(!body.contains("另一个项目"));
    assert!(!body.contains("甲方联系人"));
    assert!(!body.contains("30 分钟"));
    assert!(body.contains("## 合约 2 · CAD-1842\n\n### ZWCAD"));
}

#[test]
fn jobs_observe_local_boundaries_and_preserve_approvals() {
    let (mut s, _, id) = sample();
    assert_eq!(offset_day("2024-03-01", -1), "2024-02-29");
    assert_eq!(offset_day("2026-12-31", 1), "2027-01-01");
    assert_eq!(
        local_at(time(12, 25, 16, 44)),
        ("2026-12-25".into(), "16:44".into())
    );
    s.run_jobs(time(12, 25, 16, 44), None).unwrap();
    assert!(s.activity(id).unwrap().summary.is_empty());
    assert!(s.candidates.is_empty());
    assert!(s.jobs_due(time(12, 25, 16, 45)));
    s.run_jobs(time(12, 25, 16, 45), None).unwrap();
    assert!(s.activity(id).unwrap().summary.contains("缩放抖动"));
    assert!(!s.jobs_due(time(12, 25, 16, 59)));
    assert!(s.jobs_due(time(12, 25, 17, 0)));
    s.run_jobs(time(12, 25, 17, 0), None).unwrap();
    assert_eq!(s.candidates.len(), 1);
    assert!(s.articles.is_empty());
    let candidate = s.candidates[0].id;
    let article = s.accept(candidate).unwrap();
    assert!(s.article(article).unwrap().verified);
    s.run_jobs(time(12, 25, 17, 20), None).unwrap();
    assert_eq!(s.candidates.len(), 1);
    assert!(!s.jobs_due(time(12, 25, 17, 20)));
    assert!(s.settings.results[1].contains("待回顾"));
}

#[test]
fn paused_and_manual_jobs_respect_human_input_and_source_revisions() {
    let (mut s, _, _) = sample();
    let date = time(12, 31, 17, 20);
    s.settings.enabled = [false; 4];
    assert!(!s.jobs_due(date));
    s.run_jobs(date, None).unwrap();
    assert!(s.candidates.is_empty());
    s.activities[0].summary = "人工结论".into();
    s.run_jobs(date, Some(0)).unwrap();
    assert_eq!(s.activities[0].summary, "人工结论");
    s.run_jobs(date, Some(2)).unwrap();
    let id = s.candidates[0].id;
    s.activities[0].revision += 1;
    assert!(s.accept(id).is_err());
    s.candidates[0].decision = Decision::Rejected;
    s.run_jobs(date, Some(2)).unwrap();
    assert_eq!(s.candidates.len(), 1);
    s.activities[0].revision += 1;
    s.activities[0].evidence = "有新证据".into();
    s.run_jobs(date, Some(2)).unwrap();
    assert_eq!(s.candidates.len(), 2);
    assert!(s.run_jobs(date, Some(4)).is_err());
}

#[test]
fn missed_months_and_late_notes_survive_restart_without_duplicate_proposals() {
    let (mut s, _, id) = sample();
    let mut old = s.activities[0].clone();
    old.id = s.alloc();
    old.day = "2026-11-29".into();
    old.task = "CAD-100".into();
    s.activities.push(old);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    let date = time(12, 31, 17, 0);
    store
        .update(|state| {
            *state = s;
            state.run_jobs(date, None)
        })
        .unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    let mut s = store.load().unwrap();
    assert!(!s.jobs_due(date));
    let before = s.clone();
    s.run_jobs(date, None).unwrap();
    assert_eq!(s, before);
    let months: Vec<_> = s
        .candidates
        .iter()
        .filter(|c| c.key.starts_with("month/"))
        .collect();
    assert_eq!(months.len(), 2);
    assert!(months.iter().any(|c| c.sources == vec![id]));
    assert!(s.articles.is_empty());
    let mut late = s.activities[0].clone();
    late.id = s.alloc();
    late.day = "2026-11-30".into();
    late.task = "CAD-200".into();
    s.activities.push(late);
    assert!(s.jobs_due(date));
    s.run_jobs(date, None).unwrap();
    assert!(
        s.candidates
            .iter()
            .any(|c| c.title.starts_with("2026-11") && c.sources.len() == 2)
    );
    assert!(!s.jobs_due(date));
}

#[test]
fn reports_exclude_unconfirmed_private_and_retracted_records_and_keep_each_date() {
    let (mut s, p, id) = sample();
    let contract = s
        .save_article(
            Article {
                project: p,
                title: "绩效合约".into(),
                body: "# 绩效合约\n\n1. CAD-1842 性能测试\n2. 客户支持".into(),
                ..Default::default()
            },
            0,
        )
        .unwrap();
    let blocked = s
        .save_article(
            Article {
                project: p,
                title: "私人文章".into(),
                verified: true,
                no_ai: true,
                ..Default::default()
            },
            0,
        )
        .unwrap();
    let mut next = s.activities[0].clone();
    next.id = s.alloc();
    next.day = "2026-12-26".into();
    next.minutes = 12;
    next.registered = true;
    next.contribution = "协助同事复测".into();
    next.evidence = "https://internal.invalid/secret".into();
    s.activities.push(next);
    let mut same_day = s.activities[0].clone();
    same_day.id = s.alloc();
    same_day.duplicate_of = id;
    same_day.source = Source::Git;
    same_day.oid = "def678".into();
    s.activities.push(same_day);
    for i in 0..6 {
        let mut a = s.activities[0].clone();
        a.id = s.alloc();
        a.contribution = "不应出现".into();
        match i {
            0 => a.kind = WorkKind::Personal,
            1 => a.kind = WorkKind::Unknown,
            2 => a.reviewed = false,
            3 => a.project = 0,
            4 => a.stale = true,
            _ => a.references.push(blocked),
        }
        s.activities.push(a);
    }
    let text = s.report("2026-01-01", "2026-12-31", p, contract).unwrap();
    assert!(text.contains("合约 1 · CAD-1842 性能测试"));
    assert!(text.contains("合约 2 · 客户支持"));
    assert!(text.contains("共 1 项"));
    assert!(text.contains("42 分钟"));
    assert!(text.contains("2026-12-25 30 分钟"));
    assert!(text.contains("2026-12-26 12 分钟"));
    assert!(text.contains("提交 def678"));
    assert!(!text.contains("internal.invalid"));
    assert!(!text.contains("不应出现"));
    assert!(!text.contains("会话原文"));
    assert!(s.report("2026-01-01", "2026-12-31", p, blocked).is_err());
    assert!(s.report("2026-12-01", "2026-01-01", p, 0).is_err());
}

#[test]
fn unresolved_customer_reply_cannot_become_a_shared_rule_or_a_finished_result() {
    let (mut s, _, _) = sample();
    let mut a = s.activities[0].clone();
    a.text = "回复客户图纸问题".into();
    a.source = Source::Note;
    a.result.clear();
    a.evidence.clear();
    a.follow_up = "等待对方复测".into();
    a.confirmed = false;
    a.minutes = 15;
    s.activities[0] = a;
    s.run_jobs(time(12, 25, 17, 0), Some(2)).unwrap();
    assert!(s.candidates.is_empty());
    let draft = s.report("2026-12-25", "2026-12-25", 0, 0).unwrap();
    assert!(draft.contains("时长待确认"));
    assert!(draft.contains("结果　待补充"));
    assert!(draft.contains("验证数据　待补充"));
    assert!(draft.contains("等待对方复测"));
    assert!(draft.contains("客户支持"));
    assert!(!draft.contains("15 分钟"));
}
