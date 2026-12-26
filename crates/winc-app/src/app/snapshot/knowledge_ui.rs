//! Only fixture data is rendered. No workspace, Agent or database is opened.
use super::*;
use crate::app::knowledge::{Action as Act, Form, Page};
use winc_knowledge::{Activity, Article, Candidate, Project, Source, WorkKind};

fn scene(dark: bool) -> App {
    let mut app = blank_app(dark);
    let ui = &mut app.knowledge;
    ui.day = "2026-12-25".into();
    ui.activity = 3;
    ui.article = 10;
    ui.candidate = 11;
    ui.data.projects.push(Project {
        id: 1,
        name: "ZWCAD".into(),
        kind: WorkKind::Company,
        ..Default::default()
    });
    for (i, (name, time, source, minutes)) in [
        ("排查大图缩放卡顿", "09:00", Source::Session, 60),
        ("回复客户图纸问题", "10:10", Source::Note, 15),
        ("在 2027 分支验证缩放修复", "14:00", Source::Session, 75),
        ("参加图形模块评审", "15:30", Source::Note, 30),
        ("提交缩放缓存修复", "16:20", Source::Git, 0),
    ]
    .into_iter()
    .enumerate()
    {
        ui.data.activities.push(Activity {
            id: i as u64 + 2,
            project: 1,
            day: ui.day.clone(),
            time: time.into(),
            source,
            task: if i == 3 {
                String::new()
            } else {
                "CAD-1842".into()
            },
            text: name.into(),
            original: if i == 1 {
                "回复客户图纸问题，约 15 分钟，等对方复测。".into()
            } else {
                name.into()
            },
            follow_up: if i == 1 {
                "等对方复测".into()
            } else {
                String::new()
            },
            confirmed: source == Source::Session,
            minutes,
            kind: WorkKind::Company,
            ..Default::default()
        });
    }
    let body = "# 大图缩放回归指南\n\n比较两个构建的缩放性能时，先统一测试条件。\n\n## 复现步骤\n\n1. 在两个构建中打开同一份基准图纸。\n2. 使用默认视口。\n3. 重复同一组缩放操作，记录每帧耗时。\n\n## 需要保留的证据\n\n| 项目 | 记录内容 |\n| --- | --- |\n| 运行环境 | 分支、构建号、显卡驱动 |\n| 测试输入 | 图纸版本、操作序列 |\n| 回归结果 | 帧耗时分布、异常帧日志 |\n\n> 本地构建目录和调试参数留在各自工作区。";
    ui.data.articles.push(Article {
        id: 10,
        project: 1,
        title: "大图缩放回归指南".into(),
        body: body.into(),
        sources: vec![2, 4],
        version: 1,
        verified: true,
        ..Default::default()
    });
    ui.data.candidates.push(Candidate {
        id: 11,
        project: 1,
        article: 10,
        title: "大图缩放回归指南".into(),
        body: body.replace("使用默认视口。", "锁定起始视口和缩放中心。"),
        base_version: 1,
        sources: vec![2, 4],
        reason: "统一起始视口，避免不同工作区的显示设置干扰对比。".into(),
        ..Default::default()
    });
    app
}

fn assert_actions(app: &App, actions: &[Act]) {
    for target in actions {
        let hits = &app.knowledge.hits;
        let r = hits
            .iter()
            .find(|(_, a)| a == target)
            .unwrap_or_else(|| panic!("missing {target:?}"))
            .0;
        assert!(r.w > 4. && r.h > 4.);
        let centre = (r.x + r.w / 2., r.y + r.h / 2.);
        let actual = hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(centre.0, centre.1))
            .unwrap();
        assert_eq!(&actual.1, target, "covered action at {r:?}");
    }
}

#[test]
fn knowledge_smart_menu_settings_and_compact_controls() {
    use crate::app::knowledge::SmartAction as Smart;

    fn press(app: &mut App, target: Act) {
        assert_actions(app, std::slice::from_ref(&target));
        let r = app
            .knowledge
            .hits
            .iter()
            .find(|(_, action)| *action == target)
            .unwrap()
            .0;
        click(app, (r.x + r.w / 2., r.y + r.h / 2.));
        app.on_mouse_move(0., 0.);
    }

    let mut app = scene(true);
    // Initialise the test store before clicking, then restore the in-memory
    // fixtures. Do not configure a provider or start an actual background job.
    let data = std::mem::take(&mut app.knowledge.data);
    app.knowledge_action(Act::Page(Page::Library));
    app.knowledge.data = data;
    app.knowledge.project = 1;
    app.knowledge.selected = vec![2, 4];
    shoot_if_asked(&mut app, "knowledge-smart-home");
    assert_actions(
        &app,
        &[Act::NewArticle, Act::Search, Act::Smart(Smart::Run)],
    );
    press(&mut app, Act::Smart(Smart::Menu));
    shoot_if_asked(&mut app, "knowledge-smart-menu");
    assert_actions(&app, &(0..6).map(Act::Choose).collect::<Vec<_>>());
    assert!(
        !app.knowledge
            .hits
            .iter()
            .any(|(_, a)| matches!(a, Act::Smart(_) | Act::NewArticle))
    );
    press(&mut app, Act::Choose(5));
    assert_eq!(app.knowledge.page, Some(Page::Settings));
    assert!(app.knowledge.smart.settings_open);
    shoot_if_asked(&mut app, "knowledge-smart-settings");
    assert_actions(
        &app,
        &[
            Act::Smart(Smart::General),
            Act::Smart(Smart::Model),
            Act::Smart(Smart::Prompt),
            Act::Smart(Smart::Native),
            Act::Smart(Smart::Source(0)),
            Act::Smart(Smart::Path(0)),
        ],
    );
    app.knowledge.scroll[1] = app.knowledge.max_scroll[1];
    shoot_if_asked(&mut app, "knowledge-smart-permissions");
    assert_actions(
        &app,
        &[
            Act::Smart(Smart::ProjectAccess(1)),
            Act::Smart(Smart::Unbound),
            Act::Smart(Smart::Authorize),
            Act::Smart(Smart::Schedule),
            Act::Smart(Smart::Clock),
        ],
    );
    press(&mut app, Act::Smart(Smart::History));
    app.knowledge.data.smart_history = vec![
        "2026-12-25 17:30　增量整理完成，生成 1 条待审核建议".into(),
        "2026-12-24 17:30　没有新增内容".into(),
    ];
    shoot_if_asked(&mut app, "knowledge-smart-history");
    assert_actions(
        &app,
        &[Act::Smart(Smart::Audit), Act::Smart(Smart::Settings)],
    );
    press(&mut app, Act::Browse(0));
    app.knowledge.hide_nav = true;
    app.knowledge.hide_inspector = true;
    app.frame.renderer = Some(offscreen(&app, (390., 540.), 1.));
    app.knowledge.smart.running = true;
    app.knowledge.smart.progress = "正在整理 · 2 / 5 批".into();
    shoot_if_asked(&mut app, "knowledge-smart-compact");
    assert_actions(
        &app,
        &[
            Act::NewArticle,
            Act::Search,
            Act::Smart(Smart::Stop),
            Act::Smart(Smart::Menu),
            Act::Smart(Smart::History),
        ],
    );
    app.knowledge.smart.running = false;
    app.knowledge.smart.progress = "生成 1 条待审核建议".into();
    paint(&mut app);
    press(&mut app, Act::Smart(Smart::Audit));
    assert_eq!(app.knowledge.page, Some(Page::Audit));
    app.knowledge_action(Act::Page(Page::Log));
    paint(&mut app);
    assert_actions(
        &app,
        &[
            Act::Duplicate,
            Act::Merge,
            Act::Summarize,
            Act::Smart(Smart::Selected),
        ],
    );
}

#[test]
fn knowledge_sidebars_use_both_grips_with_resize_cursors() {
    use winit::event::MouseButton;
    use winit::window::CursorIcon;
    let mut app = scene(true);
    app.knowledge.page = Some(Page::Log);
    paint(&mut app);
    for side in 0..2 {
        let before = app.knowledge.pane_sizes;
        let grip = app.knowledge.pane_dividers[side];
        assert!(grip.w > 0.);
        assert!(app.caption_controls().contains(&grip));
        let x = grip.x + grip.w * 0.5;
        let y = grip.y + grip.h * 0.44;
        let delta = if side == 0 { 72. } else { -72. };
        app.on_mouse_move(x, y);
        assert_eq!(app.pointer.cursor_icon, CursorIcon::ColResize);
        app.on_mouse_down(MouseButton::Left);
        assert_eq!(app.knowledge.pane_drag, Some(side));
        app.on_mouse_move(x + delta, y);
        app.update_cursor_icon();
        assert_eq!(app.pointer.cursor_icon, CursorIcon::ColResize);
        paint(&mut app);
        let sizes = app.knowledge.pane_sizes;
        assert_eq!(sizes[side], before[side] + delta.abs());
        assert_eq!(sizes[1 - side], before[1 - side]);
        app.on_mouse_up(MouseButton::Left);
        assert_eq!(app.knowledge.pane_drag, None);
        app.on_mouse_move(x + delta * 2., y);
        assert_ne!(app.pointer.cursor_icon, CursorIcon::ColResize);
        assert_eq!(app.knowledge.pane_widths, sizes);
        app.knowledge.page = Some(Page::Library);
        paint(&mut app);
        assert_eq!(app.knowledge.pane_sizes, sizes);
    }
    // A lost release on a focus switch cannot keep dragging the sidebar.
    let grip = app.knowledge.pane_dividers[1];
    let x = grip.x + grip.w * 0.5;
    let y = grip.y + 200.;
    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(-2000., y);
    assert_eq!(app.knowledge.pane_widths[1], app.knowledge.pane_limits[1].1);
    app.drop_drags();
    let frozen = app.knowledge.pane_widths;
    app.on_mouse_move(x + 28., y);
    assert_eq!(app.knowledge.pane_widths, frozen);
    app.knowledge.form = Some(Form::new(Act::Search, "搜索", &[("搜索", "")], None));
    paint(&mut app);
    app.on_mouse_move(x, y);
    assert_ne!(app.pointer.cursor_icon, CursorIcon::ColResize);
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(app.knowledge.pane_drag, None);
}

#[test]
fn knowledge_native_pages_and_compact_form() {
    let mut app = scene(true);
    for page in [
        Page::Log,
        Page::Review,
        Page::Draft,
        Page::Projects,
        Page::Library,
        Page::Article,
        Page::Audit,
        Page::Settings,
        Page::Reader,
    ] {
        app.knowledge.page = Some(page);
        shoot_if_asked(&mut app, &format!("knowledge-{page:?}"));
        let key = match page {
            Page::Log => Act::Minutes(3),
            Page::Review => Act::Reviewed(2),
            Page::Draft => Act::CopyDraft,
            Page::Projects => Act::NewProject,
            Page::Library => Act::NewArticle,
            Page::Article => Act::Protect(10),
            Page::Audit => Act::EditCandidate(11),
            Page::Settings => Act::ToggleJob(0),
            Page::Reader => Act::ReaderPage(1),
        };
        assert_actions(&app, &[key]);
        if page != Page::Reader {
            assert_actions(&app, &[Act::Quick]);
        }
    }
    app.knowledge.reader_journal = true;
    shoot_if_asked(&mut app, "knowledge-journal-reader");
    assert_actions(
        &app,
        &[
            Act::Step(-1),
            Act::Period(1),
            Act::ReaderPage(1),
            Act::Page(Page::Log),
        ],
    );
    app.knowledge.reader_journal = false;
    app.knowledge.page = Some(Page::Log);
    app.knowledge.form = Some(Form::new(
        Act::Quick,
        "随手记",
        &[
            ("手记", "回复客户图纸问题，约 15 分钟，等复测"),
            ("日期", "2026-12-25"),
            ("时间", "10:10"),
        ],
        None,
    ));
    shoot_if_asked(&mut app, "knowledge-quick");
    assert_actions(
        &app,
        &[
            Act::Focus(0),
            Act::Focus(1),
            Act::Focus(2),
            Act::Submit,
            Act::Yesterday,
        ],
    );
    assert!(
        !app.knowledge
            .hits
            .iter()
            .any(|(_, act)| matches!(act, Act::Page(_)))
    );
    let mut light = scene(false);
    light.frame.renderer = Some(offscreen(&light, (560., 610.), 1.));
    light.knowledge.page = Some(Page::Log);
    light.knowledge.hide_nav = true;
    light.knowledge.hide_inspector = true;
    shoot_if_asked(&mut light, "knowledge-compact");
    assert_actions(
        &light,
        &[
            Act::Activity(2),
            Act::Page(Page::Draft),
            Act::Navigation,
            Act::Inspector,
        ],
    );
    light.knowledge.form = app.knowledge.form.take();
    light.frame.renderer = Some(offscreen(&light, (410., 530.), 1.));
    shoot_if_asked(&mut light, "knowledge-compact-note");
    assert_actions(
        &light,
        &[
            Act::Focus(0),
            Act::NoteProject,
            Act::Focus(2),
            Act::Submit,
            Act::Yesterday,
        ],
    );
    light.knowledge.message = "请检查日期和时间，日期格式为 YYYY-MM-DD。".into();
    shoot_if_asked(&mut light, "knowledge-compact-error");
    assert_actions(
        &light,
        &[Act::Focus(0), Act::NoteDay, Act::Focus(2), Act::Submit],
    );
}

#[test]
fn knowledge_project_choices_keep_the_note_intact() {
    let mut app = blank_app(true);
    app.knowledge_action(Act::NewProject);
    app.knowledge.form.as_mut().unwrap().fields[0].set_text("图形引擎");
    app.knowledge_action(Act::PickKind);
    shoot_if_asked(&mut app, "knowledge-attributes");
    assert_actions(&app, &[Act::Choose(0), Act::Choose(2)]);
    app.knowledge_action(Act::Choose(0));
    app.knowledge_action(Act::Submit);
    let id = app.knowledge.project;
    assert_ne!(id, 0);
    app.knowledge_action(Act::Quick);
    app.knowledge.form.as_mut().unwrap().fields[0].set_text("大图缩放回归");
    app.knowledge_action(Act::NoteProject);
    shoot_if_asked(&mut app, "knowledge-choose-project");
    assert_actions(&app, &[Act::Choose(0), Act::Choose(1)]);
    assert!(
        !app.knowledge
            .hits
            .iter()
            .any(|(_, action)| *action == Act::Submit)
    );
    app.knowledge_action(Act::Choose(0));
    assert_eq!(app.knowledge.form.as_ref().unwrap().project, 0);
    app.knowledge_action(Act::Submit);
    assert_eq!(app.knowledge.data.activities[0].text, "大图缩放回归");
    assert_eq!(app.knowledge.data.activities[0].kind, WorkKind::Unknown);
}

#[test]
fn knowledge_first_run_has_actionable_empty_views() {
    let mut app = blank_app(false);
    app.knowledge.day = "2026-12-25".into();
    app.knowledge.page = Some(Page::Log);
    shoot_if_asked(&mut app, "knowledge-first-log");
    assert_actions(
        &app,
        &[Act::Import(true), Act::Quick, Act::Page(Page::Projects)],
    );
    app.knowledge.page = Some(Page::Projects);
    shoot_if_asked(&mut app, "knowledge-first-project");
    assert_actions(&app, &[Act::NewProject, Act::Quick, Act::Page(Page::Log)]);
    app.frame.renderer = Some(offscreen(&app, (385., 475.), 1.));
    app.knowledge.form = Some(Form::new(
        Act::Report,
        "按合约生成汇报",
        &[
            ("项目", ""),
            ("起始日", ""),
            ("截止日", ""),
            ("目标", ""),
            ("附加说明", ""),
            ("合约", ""),
        ],
        Some(4),
    ));
    app.knowledge.form.as_mut().unwrap().focus = 5;
    app.knowledge.message = "日期无效，请重新输入。".into();
    shoot_if_asked(&mut app, "knowledge-compact-report");
    assert_actions(&app, &[Act::Focus(5), Act::ReportAgent, Act::Submit]);
}

#[test]
fn knowledge_zoomed_forms_keep_submit_and_focus_visible() {
    let mut app = scene(true);
    app.knowledge.page = Some(Page::Log);
    app.knowledge.hide_nav = true;
    app.knowledge.hide_inspector = true;
    app.frame.renderer = Some(offscreen(&app, (420., 300.), 1.));
    paint(&mut app);
    assert_actions(
        &app,
        &[Act::Activity(2), Act::Quick, Act::Page(Page::Draft)],
    );
    app.knowledge.form = Some(Form::new(
        Act::Edit(2),
        "编辑工作记录",
        &[("日期", ""), ("任务号", ""), ("手记", "")],
        Some(2),
    ));
    app.knowledge.form.as_mut().unwrap().focus = 2;
    app.knowledge.message = "请输入有效的日期、时间和工作内容。".repeat(4);
    for size in [(420., 300.), (320., 220.), (260., 160.), (385., 475.)] {
        app.frame.renderer = Some(offscreen(&app, size, 1.));
        paint(&mut app);
        assert_actions(&app, &[Act::Submit, Act::Focus(2), Act::NoteProject]);
    }
}

#[test]
fn knowledge_assist_hides_private_data_and_cannot_run_twice() {
    use crate::app::knowledge::{Assist, AssistState};
    let mut app = scene(true);
    app.knowledge.page = Some(Page::Settings);
    app.knowledge.data.settings.enabled = [true, true, false, true];
    paint(&mut app);
    app.knowledge.scroll[1] = app.knowledge.max_scroll[1];
    paint(&mut app);
    assert_actions(&app, &[Act::Assist]);
    app.knowledge.assist = Some(Assist {
        state: AssistState::Ready,
        previous: [true, false, false, true],
    });
    shoot_if_asked(&mut app, "knowledge-assist");
    assert_actions(&app, &[Act::AssistRun, Act::AssistExit]);
    assert_eq!(app.knowledge.hits.len(), 2);
    let before = app
        .frame
        .renderer
        .as_ref()
        .unwrap()
        .snapshot()
        .unwrap()
        .pixels
        .clone();

    // Changing private content behind the authorization surface must not
    // change a single output pixel, including a stale message or modal.
    app.knowledge
        .data
        .settings
        .results
        .fill("私有任务结果和内部路径".into());
    app.knowledge.message = "不可显示的故障详情".into();
    app.knowledge.form = Some(Form::new(
        Act::Edit(2),
        "未保存的私有文档",
        &[("原文", "仅本机可见")],
        None,
    ));
    app.knowledge.page = Some(Page::Article);
    paint(&mut app);
    let after = app.frame.renderer.as_ref().unwrap().snapshot().unwrap();
    assert!(
        before == after.pixels,
        "private data changed the collaboration page"
    );
    app.frame.renderer = Some(offscreen(&app, (420., 300.), 1.));
    for state in [
        AssistState::Running,
        AssistState::Stopped,
        AssistState::Failed,
        AssistState::Done,
    ] {
        app.knowledge.assist.as_mut().unwrap().state = state;
        paint(&mut app);
        assert_actions(&app, &[Act::AssistExit]);
        assert_eq!(app.knowledge.hits.len(), 1);
    }
    shoot_if_asked(&mut app, "knowledge-assist-done");
}
