//! 编辑区窗格的测试：拆分、点击换前台、拖动分隔线、关掉窗格最后一个标签时合并、展开前台窗格，
//! 以及随现场保存和恢复。

use super::*;
use crate::keymap::Action;

#[test]
fn closing_a_document_removes_it_from_every_pane() {
    let dir = sample_folder("panes-close");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.open_path(&dir.join("src/main.rs"));
    let main = app.editor.active().unwrap().id;
    // 左边留着 short.rs 和 main.rs，右边只开 short.rs。
    app.editor.active = app.editor.index_of(app.editor.tabs()[0].id);
    app.run_action(Action::SplitRight);
    let right = app.editor.panes.focused;
    // 文件删掉了：只在左边开着的 main.rs 也关掉。
    app.close_documents(&[main]);
    assert!(app.editor.document(main).is_none());
    assert!(app.editor.panes.is_split());
    assert_eq!(app.editor.panes.focused, right);
    // 左边唯一剩下的 short.rs 也关掉：两边都去掉，只剩一个空的窗格。
    let short = app.editor.active().unwrap().id;
    app.close_documents(&[short]);
    assert!(app.editor.documents.is_empty());
    assert!(!app.editor.panes.is_split());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 前台窗格中第 `index` 个标签的中点。
fn tab_point(app: &App, index: usize) -> (f32, f32) {
    let rect = app.hits.tabs.iter().find(|h| h.index == index).unwrap().tab;
    (rect.x + 20.0, rect.y + rect.h / 2.0)
}

#[test]
fn a_stale_selection_stays_within_its_pane() {
    let dir = sample_folder("panes-tab-selection");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.open_path(&dir.join("src/main.rs"));
    let short = app.editor.tabs()[0].id;
    let main = app.editor.tabs()[1].id;
    // 右侧窗格同样打开 short.rs；在左侧窗格选中两个标签后，关闭其中的 short.rs。
    app.activate_tab(0);
    app.run_action(Action::SplitRight);
    paint(&mut app);
    let left = app.panes.rects[0];
    click(&mut app, (left.editor.x + 120.0, left.editor.y + 60.0));
    app.activate_tab(0);
    app.select_tab_range(1);
    app.close_tab(0);
    paint(&mut app);
    assert_eq!(app.tabs.marked, [short, main]);
    assert_eq!(app.tab_selection(), [main]);

    let at = tab_point(&app, 0);
    right_click(&mut app, at);
    assert!(menu_commands(&app).contains(&(MenuCommand::CloseRight, false)));
    app.run_menu_command(MenuCommand::CloseRight);
    assert_eq!(app.editor.tabs()[0].id, main);
    assert!(app.editor.document(short).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agent_panel_ime_survives_split_and_docking() {
    use winit::event::Ime;

    let dir = sample_folder("agent-ime");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::AttachAgentContext);
    app.conversation.expanded = false;
    app.conversation.failed = false;
    app.conversation.status = "LocalMock".into();
    app.conversation.messages.extend([
        (true, "解释这段代码".into()),
        (
            false,
            "程序会打印 **hello**。\n\n```rust\nfn main() { println!(\"hello\"); }\n```".into(),
        ),
    ]);
    paint(&mut app);
    let (_, input, _) = app.agent_parts(false);
    click(&mut app, (input.x + 12., input.y + 12.));
    app.on_ime(Ime::Preedit("nihao".into(), Some((5, 5))));
    assert!(app.conversation.input.text().is_empty());
    assert_eq!(app.ime.field_preedit, "nihao");
    app.on_ime(Ime::Commit("你好".into()));
    assert_eq!(app.conversation.input.text(), "你好");
    shoot_if_asked(&mut app, "agent-sidebar");
    app.run_action(Action::AgentToEditor);
    paint(&mut app);
    app.on_ime(Ime::Commit("，世界".into()));
    assert_eq!(app.conversation.input.text(), "你好，世界");
    app.run_action(Action::SplitAgent);
    shoot_if_asked(&mut app, "agent-split");
    assert!(app.editor.panes.is_split());
    assert!(app.agent_focused());
    assert_eq!(app.conversation.transcript.copies.len(), 1);
    app.run_action(Action::DockAgent);
    shoot_if_asked(&mut app, "agent-redocked");
    assert_eq!(app.conversation.input.text(), "你好，世界");
    assert_eq!(app.conversation.chips.len(), 1);
    assert_eq!(app.conversation.messages.len(), 2);
    assert!(!app.editor.active().unwrap().is_dirty());
}

#[test]
fn agent_panel_preserves_draft_and_renders_code_after_moving() {
    let dir = sample_folder("agent-conversation");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::AttachAgentContext);
    assert_eq!(app.conversation.chips.len(), 1);
    app.conversation.input.set_text("draft");
    app.conversation.expanded = false;
    app.conversation
        .messages
        .push((false, "```rust\nfn main() {}\n```".into()));
    paint(&mut app);
    assert_eq!(app.conversation.transcript.copies[0].1, "fn main() {}");
    app.run_action(Action::AgentToEditor);
    paint(&mut app);
    assert_eq!(app.conversation.input.text(), "draft");
    assert_eq!(app.conversation.chips.len(), 1);
}

#[test]
fn agent_panel_moves_one_document_between_sidebar_tab_and_split() {
    let dir = sample_folder("agent-panes");
    let mut app = app_with(&dir.join("short.rs"), false);
    let code = app.editor.active().unwrap().id;
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    let agent = app.editor.active().unwrap().id;
    assert_ne!(agent, code);
    for _ in 0..2 {
        app.run_action(Action::AgentToEditor);
        assert_eq!(app.editor.tab_count(), 2);
        assert!(!app.sidebar_view_shown(SidebarView::Agent));
        assert_eq!(app.editor.active().unwrap().id, agent);
        app.run_action(Action::SplitAgent);
        assert!(app.editor.panes.is_split());
        assert_eq!(app.editor.tab_count(), 1);
        assert!(!app.editor.panes.elsewhere(agent));
        app.run_action(Action::DockAgent);
        assert_eq!(app.focus, Focus::Agent);
        assert!(app.sidebar_view_shown(SidebarView::Agent));
        assert!(!app.editor.panes.is_split());
        assert_eq!(app.editor.active().unwrap().id, code);
        assert_eq!(app.editor.documents.len(), 1);
    }
}

#[test]
fn agent_panel_header_moves_and_docks_on_the_selected_side() {
    let dir = sample_folder("agent-header");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    paint(&mut app);
    let (tab, _) = app
        .sidebar_tabs()
        .into_iter()
        .find(|(_, v)| *v == SidebarView::Agent)
        .unwrap();
    app.pointer.modifiers = winit::keyboard::ModifiersState::SHIFT;
    click(&mut app, (tab.x + tab.w / 2.0, tab.y + tab.h / 2.0));
    app.pointer.modifiers = winit::keyboard::ModifiersState::empty();
    paint(&mut app);
    assert_eq!(app.sidebar_active_view(false), Some(SidebarView::Agent));
    let side = app.layout.sidebar;
    click(
        &mut app,
        (side.right() - 48.0, crate::theme::TOP_BAR_END + 16.0),
    );
    paint(&mut app);
    assert_eq!(app.editor.tab_count(), 2);
    let editor = app.layout.editor;
    click(&mut app, (editor.right() - 16.0, editor.y + 16.0));
    paint(&mut app);
    assert_eq!(app.editor.tab_count(), 1);
    assert_eq!(app.sidebar_active_view(false), Some(SidebarView::Agent));
    assert_eq!(app.focus, Focus::Agent);
}

#[test]
fn collapsing_agent_panel_tab_keeps_the_explorer_visible() {
    let dir = sample_folder("agent-collapse");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.toggle_sidebar_view_side(SidebarView::Agent);
    app.run_action(Action::AgentToEditor);
    let agent = app.editor.active().unwrap().id;
    assert!(app.sidebar_view_shown(SidebarView::Files));
    app.run_action(Action::ToggleAgent);
    assert!(app.sidebar_view_shown(SidebarView::Files));
    assert!(!app.sidebar_view_shown(SidebarView::Agent));
    app.run_action(Action::ToggleAgent);
    assert_eq!(app.editor.active().unwrap().id, agent);
}

#[test]
fn agent_writes_preserve_accepted_hunks_and_detect_conflicts() {
    let dir = sample_folder("agent-write");
    let path = dir.join("short.rs");
    std::fs::write(&path, "a\nb\nc\n").unwrap();
    let mut app = app_with(&path, false);
    app.conversation.session = Some("test".into());
    app.conversation.busy = true;
    let write = |app: &mut App, path: &std::path::Path, text: &str| {
        let path = winc_config::Json::String(path.display().to_string()).compact();
        let text = winc_config::Json::String(text.into()).compact();
        assert!(app.agent_write_request(&format!(r#"{{"method":"fs/write_text_file","id":1,"params":{{"sessionId":"test","path":{path},"content":{text}}}}}"#)));
    };
    write(&mut app, &path, "A\nb\nc\n");
    write(&mut app, &path, "A\nb\nC\n");
    let other = dir.join("new.txt");
    write(&mut app, &other, "new");
    assert_eq!(
        app.conversation.changes.len(),
        2,
        "{}",
        app.conversation.status
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "A\nb\nC\n");
    app.review_change(path.clone(), Some(0), Some(true));
    app.review_change(path.clone(), None, Some(false));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "A\nb\nc\n");
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        "A\nb\nc\n"
    );
    assert_eq!(app.conversation.changes.len(), 1);
    std::fs::write(&other, "external").unwrap();
    app.review_change(other.clone(), None, Some(false));
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "external");
    assert!(app.conversation.changes.contains_key(&other));
    write(&mut app, &path, "latest\n");
    app.editor
        .active_mut()
        .unwrap()
        .execute(winc_editor::Command::Undo, 10, 4);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        "A\nb\nc\n"
    );
    write(&mut app, &path, "overwrite\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "latest\n");
    assert_eq!(
        app.conversation.status,
        winc_i18n::t!("workspace-agent-dirty")
    );
    app.review_change(path.clone(), None, Some(false));
    assert!(app.conversation.changes.contains_key(&path));
}

#[test]
fn agent_selectors_use_workspace_menus() {
    let dir = sample_folder("agent-options");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    let c = &mut app.conversation;
    c.failed = false;
    c.expanded = false;
    c.status = winc_i18n::t!("workspace-agent-connected").into();
    c.session = Some("test".into());
    c.controls.profile = Some("codex-acp".into());
    c.controls.profiles = vec!["agy-acp".into(), "codex-acp".into()];
    c.controls.metadata(r#"{"configOptions":[
        {"type":"select","category":"model","id":"model","name":"Model","currentValue":"a","options":[{"group":"OpenAI","options":[{"value":"a","name":"GPT-5.4"},{"value":"b","name":"GPT-5.3 Codex"}]}]},
        {"type":"select","category":"thought_level","id":"reasoning_effort","name":"Reasoning effort","currentValue":"high","options":[{"value":"low","name":"Low"},{"value":"high","name":"High"}]},
        {"type":"select","category":"mode","id":"mode","name":"Mode","currentValue":"read-only","options":[{"value":"read-only","name":"Read-only"},{"value":"workspace-write","name":"Workspace access"},{"value":"full","name":"Full access"}]},
        {"type":"select","category":"collaboration_mode","id":"collaboration_mode","name":"Collaboration mode","currentValue":"default","options":[{"value":"default","name":"Default"},{"value":"plan","name":"Plan"}]}
    ]}"#);
    shoot_if_asked(&mut app, "agent-ready");
    let (row, _, _) = app.agent_header(false);
    click(&mut app, (row.x + 42., row.y + 20.));
    shoot_if_asked(&mut app, "agent-profiles");
    assert!(app.popup().is_some());
    app.dismiss_popup();
    for (slot, rect) in app
        .agent_selectors(app.agent_parts(false).1)
        .into_iter()
        .enumerate()
    {
        click(&mut app, (rect.x + 10., rect.y + 20.));
        shoot_if_asked(
            &mut app,
            ["agent-model", "agent-effort", "agent-access"][slot],
        );
        assert!(app.popup().is_some());
        let commands = menu_commands(&app);
        assert_eq!(commands.len(), [2, 2, 3][slot]);
        assert_eq!(
            commands
                .iter()
                .position(|(cmd, _)| app.menu_check(*cmd) == Some(true)),
            Some([0, 1, 0][slot])
        );
        if slot == 2 {
            app.conversation.controls.metadata(r#"{"configOptions":[{"id":"mode","type":"select","currentValue":"default","options":[{"value":"default","name":"Default"}]}]}"#);
            app.poll_agent();
            assert_eq!(menu_commands(&app).len(), 1);
        }
        app.dismiss_popup();
    }
}
