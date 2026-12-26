//! Drive the same routing as the buttons, against real, temporary SQLite files.
use super::*;

fn window() -> App {
    App::for_test(
        winc_editor::Editor::default(),
        winc_config::Config::default(),
    )
}

#[test]
fn smart_button_and_scheduled_catchup_use_the_same_worker_and_history() -> Result<(), String> {
    use SmartAction as S;
    let mut app = window();
    app.k_dispatch(Action::Page(Page::Library))?;
    let project = app.k_change(|s| s.add_project("集成演练", WorkKind::Personal))?;
    let mut config = SmartSettings {
        projects: vec![project],
        endpoint: "http://127.0.0.1:1/v1/chat/completions".into(),
        model: "unreachable".into(),
        ..Default::default()
    };
    app.save_smart(config.clone())?;
    config.enabled = true;
    app.save_smart(config.clone())?;
    // No documents and no bound repository: neither job should try to contact a model.
    app.k_dispatch(Action::Smart(S::Run))?;
    assert!(!app.knowledge.smart.running);
    assert_eq!(app.knowledge.data.smart_history.len(), 1);
    assert!(app.knowledge.data.smart_history[0].contains("没有符合条件"));
    config.minute = 0;
    config.scheduled = true;
    app.save_smart(config)?;
    assert!(curation::due(&app.knowledge.data, now()));
    app.scheduled_smart()?;
    assert_eq!(app.knowledge.data.smart_history.len(), 2);
    assert!(app.knowledge.data.smart_history[0].contains("定时增量"));
    assert!(!curation::due(&app.knowledge.data, now()));
    app.scheduled_smart()?;
    assert_eq!(app.knowledge.data.smart_history.len(), 2);
    Ok(())
}

#[test]
fn assisted_view_is_scoped_to_one_run_and_expires_without_exposing_the_journal() {
    let mut app = window();
    app.window.focused = true;
    do_it(&mut app, Action::Page(Page::Settings));
    assert!(app.k_dispatch(Action::AssistRun).is_err());
    do_it(&mut app, Action::Assist);
    assert!(app.k_dispatch(Action::Submit).is_err());
    fill(&mut app, 0, "已获授权");
    do_it(&mut app, Action::Submit);
    do_it(&mut app, Action::Quick);
    assert!(app.knowledge.form.is_none());
    do_it(&mut app, Action::Page(Page::Library));
    assert_eq!(app.knowledge.page, Some(Page::Settings));
    do_it(&mut app, Action::AssistRun);
    assert_eq!(
        app.knowledge.assist.as_ref().unwrap().state,
        AssistState::Done
    );
    let revision = app.knowledge.data.revision;
    do_it(&mut app, Action::AssistRun);
    assert_eq!(revision, app.knowledge.data.revision);
    do_it(&mut app, Action::AssistExit);
    for lose_focus in [false, true] {
        do_it(&mut app, Action::Assist);
        fill(&mut app, 0, "已获授权");
        do_it(&mut app, Action::Submit);
        if lose_focus {
            app.stop_knowledge_assist();
        } else {
            app.knowledge_tick(Instant::now() + Duration::from_secs(301));
        }
        do_it(&mut app, Action::AssistRun);
        assert_eq!(
            app.knowledge.assist.as_ref().unwrap().state,
            AssistState::Stopped
        );
        assert_eq!(revision, app.knowledge.data.revision);
        do_it(&mut app, Action::AssistExit);
    }
}

#[test]
fn verified_backup_restores_through_the_same_settings_form() {
    let mut app = window();
    note(&mut app, "第一条");
    do_it(&mut app, Action::Page(Page::Settings));
    do_it(&mut app, Action::Backup);
    let path = PathBuf::from(app.knowledge.form.as_ref().unwrap().text(0));
    assert!(path.is_file());
    do_it(&mut app, Action::Submit);
    note(&mut app, "第二条");
    do_it(&mut app, Action::Restore);
    assert!(app.k_dispatch(Action::Submit).is_err());
    fill(&mut app, 1, "恢复");
    do_it(&mut app, Action::Submit);
    assert!(!app.knowledge.can_undo());
    assert_eq!(app.knowledge.data.activities.len(), 1);
    assert_eq!(app.knowledge.data.activities[0].text, "第一条");
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        2
    );
}

fn do_it(app: &mut App, action: Action) {
    if let Err(e) = app.k_dispatch(action.clone()) {
        panic!("{action:?} failed: {e}")
    }
}

fn fill(app: &mut App, field: usize, text: &str) {
    app.knowledge.form.as_mut().unwrap().fields[field].set_text(text);
    app.k_save_draft();
}

fn company(app: &mut App) -> Id {
    do_it(app, Action::NewProject);
    fill(app, 0, "图形引擎");
    do_it(app, Action::PickKind);
    do_it(app, Action::Choose(0));
    assert_eq!(app.knowledge.form.as_ref().unwrap().text(1), "公司研发");
    do_it(app, Action::Submit);
    let id = app.knowledge.project;
    assert_ne!(id, 0);
    id
}

fn note(app: &mut App, body: &str) -> Id {
    do_it(app, Action::Quick);
    fill(app, 0, body);
    do_it(app, Action::Submit);
    app.knowledge.data.activities.last().unwrap().id
}

#[test]
fn draft_survives_window_loss_wrong_date_and_nested_editor() {
    let mut first = window();
    let store = first.knowledge_store().unwrap();
    do_it(&mut first, Action::Quick);
    fill(&mut first, 0, "CAD-1842 回复客户，约 15 分钟，等对方复测");
    do_it(&mut first, Action::Yesterday);
    let mut next = window();
    next.knowledge.runtime.store.set(store.clone()).unwrap();
    do_it(&mut next, Action::NewArticle);
    fill(&mut next, 0, "未完成的架构说明");
    do_it(&mut next, Action::Quick);
    let form = next.knowledge.form.as_ref().unwrap();
    assert!(form.text(0).contains("回复客户"));
    let actual = offset_day(&today(), -1);
    assert_eq!(form.text(1), actual);
    fill(&mut next, 1, "invalid");
    assert!(next.k_dispatch(Action::Submit).is_err());
    assert!(store.load().unwrap().activities.is_empty());
    fill(&mut next, 1, &actual);
    do_it(&mut next, Action::Submit);
    assert_eq!(
        next.knowledge.form.as_ref().unwrap().text(0),
        "未完成的架构说明"
    );
    let s = store.load().unwrap();
    assert!(s.drafts.is_empty());
    assert_eq!(s.activities.len(), 1);
    let row = &s.activities[0];
    assert_eq!(row.day, actual);
    assert_eq!(row.task, "CAD-1842");
    assert_eq!(row.minutes, 15);
    assert!(!row.confirmed);
    assert_eq!(row.original, row.text);
    assert_eq!(row.kind, WorkKind::Unknown);
    do_it(&mut next, Action::Cancel);
    do_it(&mut next, Action::Undo);
    assert!(store.load().unwrap().activities.is_empty());
}

#[test]
fn from_work_journal_to_draft_and_protected_report() {
    let mut app = window();
    let project = company(&mut app);
    let id = note(&mut app, "CAD-602 大图缩放排查，约 30 分钟");
    assert_eq!(app.knowledge.data.activity(id).unwrap().project, project);
    assert_eq!(app.knowledge.data.jira_minutes(&[id]), 0);
    do_it(&mut app, Action::Minutes(id));
    fill(&mut app, 0, "40");
    do_it(&mut app, Action::Submit);
    do_it(&mut app, Action::Reviewed(id));
    do_it(&mut app, Action::Page(Page::Draft));
    assert_eq!(app.knowledge.data.jira_minutes(&[id]), 40);
    do_it(&mut app, Action::EditDraft);
    assert!(
        app.knowledge
            .form
            .as_ref()
            .unwrap()
            .text(0)
            .contains("CAD-602")
    );
    do_it(&mut app, Action::Submit);
    do_it(&mut app, Action::Registered(id));
    assert_eq!(app.knowledge.data.jira_minutes(&[id]), 0);
    assert!(app.knowledge.draft.is_empty());
    do_it(&mut app, Action::Report);
    do_it(&mut app, Action::Submit);
    assert!(
        app.knowledge
            .form
            .as_ref()
            .unwrap()
            .text(1)
            .contains("CAD-602")
    );
    do_it(&mut app, Action::Submit);
    let doc = app.knowledge.data.article(app.knowledge.article).unwrap();
    assert!(doc.protected && doc.no_ai);
    assert_eq!(doc.sources, [id]);
    let path = app.knowledge_store().unwrap().article_path(doc.id);
    assert_eq!(std::fs::read_to_string(path).unwrap(), doc.body);
}

#[test]
fn conflict_never_overwrites_another_window() {
    let mut app = window();
    let id = note(&mut app, "客户回访");
    do_it(&mut app, Action::Edit(id));
    fill(&mut app, 0, "本窗口");
    let store = app.knowledge_store().unwrap();
    store
        .update(|s| {
            let mut copy = s.activity(id).unwrap().clone();
            copy.text = "另一窗口已保存".into();
            s.save_activity(copy)
        })
        .unwrap();
    assert!(app.k_dispatch(Action::Submit).is_err());
    assert_eq!(app.knowledge.form.as_ref().unwrap().text(0), "本窗口");
    do_it(&mut app, Action::Cancel);
    assert!(app.k_dispatch(Action::Undo).is_err());
    assert_eq!(
        store.load().unwrap().activity(id).unwrap().text,
        "另一窗口已保存"
    );
}

#[test]
fn binds_multiple_copies_and_reads_chinese_topic_with_scope() {
    let mut app = window();
    let project = company(&mut app);
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    for dir in [&root, &other] {
        do_it(&mut app, Action::Bind(dir.path().to_owned(), project));
        assert_eq!(app.knowledge.data.project_for(dir.path()), 0);
        do_it(&mut app, Action::Submit);
    }
    do_it(&mut app, Action::NewArticle);
    fill(&mut app, 0, "大图缩放基准");
    fill(&mut app, 1, "性能、回归");
    fill(&mut app, 5, "## 方法\n\n固定图纸和视口");
    do_it(&mut app, Action::Submit);
    let id = app.knowledge.article;
    do_it(&mut app, Action::Verify(id));
    for dir in [&root, &other] {
        assert!(app.knowledge.data.allowed(id, dir.path(), ""));
    }
    do_it(&mut app, Action::Tag("性能".into()));
    assert_eq!(app.knowledge.project, 0);
    do_it(&mut app, Action::Search);
    fill(&mut app, 0, "视口");
    do_it(&mut app, Action::Submit);
    let k = &app.knowledge;
    assert_eq!(k.data.search_articles(&k.query, k.project, &k.tag).len(), 1);
    do_it(&mut app, Action::Article(id));
    do_it(&mut app, Action::Page(Page::Reader));
    do_it(&mut app, Action::Close);
    assert_eq!(app.knowledge.page, Some(Page::Article));
    do_it(&mut app, Action::Bind(other.path().to_owned(), 0));
    do_it(&mut app, Action::Submit);
    assert!(!app.knowledge.data.allowed(id, other.path(), ""));
    assert!(app.knowledge.data.allowed(id, root.path(), ""));
    do_it(&mut app, Action::NoAi(id));
    assert!(!app.knowledge.data.allowed(id, root.path(), ""));
}

#[test]
fn corrections_undo_only_the_affected_rows() {
    let mut app = window();
    company(&mut app);
    let one = note(&mut app, "CAD-888 分析问题");
    let two = note(&mut app, "CAD-888 复查");
    do_it(&mut app, Action::Select(one));
    do_it(&mut app, Action::Select(two));
    do_it(&mut app, Action::Merge);
    do_it(&mut app, Action::Submit);
    let s = &app.knowledge.data;
    assert!(s.activities.iter().any(|a| a.duplicate_of != 0));
    app.knowledge_store()
        .unwrap()
        .update(|s| {
            s.save_activity(Activity {
                text: "另一个窗口".into(),
                ..Default::default()
            })
        })
        .unwrap();
    do_it(&mut app, Action::Undo);
    let s = &app.knowledge.data;
    assert_eq!(s.activities.len(), 3);
    assert!(s.activities.iter().all(|a| a.duplicate_of == 0));
}
