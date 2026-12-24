//! 编辑区窗格的测试：拆分、点击换前台、拖动分隔线、关掉窗格最后一个标签时合并、展开前台窗格，
//! 以及随现场保存和恢复。

use super::*;
use winc_keymap::Action;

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
fn agent_paste_and_drop_images_without_text() {
    let dir = sample_folder("agent-images");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    paint(&mut app);
    let input = app.agent_parts(false).1;
    click(&mut app, (input.x + 12., input.y + 12.));
    app.clipboard.copied_image = Some(vec![1, 2, 3]);
    app.paste();
    let path = dir.join("picture.jpg");
    std::fs::write(&path, [4, 5]).unwrap();
    app.drop_file_at(&path, input.x + 15., input.y + 12.);
    assert_eq!(app.conversation.chips.len(), 2);
    assert!(app.conversation.has_prompt());
    let c = &mut app.conversation;
    c.failed = false;
    c.session = Some("local".into());
    c.busy = true;
    c.images_supported = false;
    app.agent_submit();
    assert!(app.conversation.queue.is_empty());
    assert_eq!(app.conversation.chips.len(), 2);
    app.conversation.images_supported = true;
    app.agent_submit();
    assert_eq!(app.conversation.queue.len(), 1);
    assert!(app.conversation.chips.is_empty());
}

#[test]
fn agent_reply_select_copy_and_session_context() {
    use crate::app::conversation::Choice;
    use winit::event::MouseButton;
    let dir = sample_folder("agent-select");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.conversation.expanded = false;
    app.conversation
        .messages
        .push((false, "**hello** world".into()));
    for editor in [false, true] {
        if editor {
            app.run_action(Action::AgentToEditor);
        }
        paint(&mut app);
        let t = &app.conversation.transcript;
        let a = t.hits[0].0;
        let b = t.hits[4].0;
        app.on_mouse_move(a.x + 0.1, a.y + a.h / 2.);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_move(b.right() - 0.1, b.y + b.h / 2.);
        app.on_mouse_up(MouseButton::Left);
        assert_eq!(
            app.conversation.transcript.selected().as_deref(),
            Some("hello")
        );
        app.run_action(Action::Copy);
        assert_eq!(app.clipboard_text().as_deref(), Some("hello"));
        app.on_mouse_down(MouseButton::Right);
        assert!(
            matches!(app.conversation.controls.popup.first(),Some((_,Choice::CopyText(s))) if s=="hello")
        );
        app.on_mouse_up(MouseButton::Right);
        app.dismiss_popup();
    }
    app.new_parallel();
    app.show_sessions(false);
    paint(&mut app);
    let list = App::session_controls(app.session_panel(true).unwrap().0).1;
    app.on_mouse_move(list.x + 15., list.y + 50.);
    app.on_mouse_down(MouseButton::Right);
    assert!(matches!(
        app.conversation.controls.popup.first(),
        Some((_, Choice::OpenSession(1)))
    ));
}

#[test]
fn agent_panel_workspace_round_trip() {
    let path = sample_folder("agent-panel-restore").join("short.rs");
    let mut app = app_with(&path, false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::SplitAgent);
    app.show_sessions(false);
    app.conversation.input.insert("one\ntwo");
    app.conversation.controls.profile = Some("mock".into());
    app.conversation.transcript.scroll = Some(47.);
    app.conversation.controls.follow = true;
    let mut saved = app.agent_panel_state();
    assert!(saved.get("list").is_none());
    if let winc_config::Json::Object(fields) = &mut saved {
        fields.insert("list".into(), winc_config::Json::Bool(true));
    }
    let mut next = app_with(&path, false);
    next.apply_agent_panel(&saved);
    assert!(next.agent_in_editor() && next.editor.panes.is_split());
    assert!(!next.agent_sidebar.open);
    assert!(next.sidebar_view_shown(SidebarView::Workspaces));
    assert_eq!(next.conversation.input.text(), "one\ntwo");
    assert_eq!(next.conversation.controls.profile.as_deref(), Some("mock"));
    assert_eq!(next.conversation.transcript.scroll, Some(47.));
    assert!(next.conversation.controls.follow);
    next.run_action(Action::DockAgent);
    let docked = next.agent_panel_state();
    let mut third = app_with(&path, false);
    third.apply_agent_panel(&docked);
    assert!(third.agent_docked());
    assert!(third.sidebar_view_shown(SidebarView::Agent));
}

#[test]
fn agent_markdown_zoom_tracks_preview_and_ime_without_changing_ui() {
    use winit::event::{MouseScrollDelta, TouchPhase};
    let path = sample_folder("agent-markdown-zoom").join("short.rs");
    let mut app = app_with(&path, false);
    app.run_action(Action::ToggleAgent);
    app.conversation.expanded = false;
    app.conversation
        .messages
        .push((false, "Hello\n\n~~~rust\nfn main() {}\n~~~".into()));
    app.conversation.input.insert("Hello");
    app.config.markdown_size = Some(20.);
    let ui = app.fonts.ui;
    for editor in [false, true] {
        if editor {
            app.run_action(Action::AgentToEditor);
        }
        paint(&mut app);
        let (_, input, _) = app.agent_parts(editor);
        click(&mut app, (input.x + 15., input.y + 12.));
        paint(&mut app);
        for over_input in [false, true] {
            let (log, input, _) = app.agent_parts(editor);
            let at = if over_input { input } else { log };
            app.on_mouse_move(at.x + 10., at.y + 10.);
            app.pointer.modifiers = command_modifiers();
            let prev = app.config.markdown_size.unwrap();
            app.on_wheel_event(MouseScrollDelta::LineDelta(0., 1.), TouchPhase::Moved);
            app.pointer.modifiers = Default::default();
            paint(&mut app);
            let size = prev + 1.;
            assert_eq!(app.conversation.transcript.key.unwrap().base, size);
            assert_eq!(app.fonts.ui, ui);
            let line = (size * 1.5).round();
            assert_eq!(app.conversation.input.view.line_height, line);
            assert_eq!(app.ime.cursor.unwrap().h, line - 4.);
            let code = &app.conversation.transcript.blocks[0][1].1;
            assert!(code.items.iter().any(
                |item| matches!(item,winc_typeset::Item::Text{font,..} if font.size==size*0.85)
            ));
        }
    }
}

#[test]
fn agent_panel_live_markdown_keeps_source_and_maps_clicks() {
    let dir = sample_folder("agent-draft-markdown");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::AttachAgentContext);
    let source = "# Hello\n\n**world**";
    app.conversation.input.set_text(source);
    app.conversation.input.set_caret(source.len(), false);
    paint(&mut app);
    let input = app.agent_parts(false).1;
    assert!(input.h > 60.);
    let preview = &app.conversation.draft_preview;
    let (x, y) = (0..(input.h - 60.) as i32)
        .find_map(|dy| {
            let (x, y) = (input.x + 13., input.y + 9. + dy as f32);
            preview.at(x, y, source).map(|_| (x, y))
        })
        .expect("heading hit");
    click(&mut app, (x, y));
    assert_eq!(app.conversation.input.caret(), 2);
    paint(&mut app);
    assert!(app.conversation.draft_preview.at(x, y, source).is_none());
    assert!(app.ime.cursor.is_some_and(|r| input.contains(r.x, r.y)));
    assert_eq!(app.conversation.input.text(), source);
    app.conversation.input.set_text("plain");
    paint(&mut app);
    assert_eq!(app.agent_parts(false).1.h, 60.);
}

#[test]
fn agent_panel_scrollbar_drags_and_resumes_following() {
    use winit::event::MouseButton;
    let dir = sample_folder("agent-scrollbar");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::AttachAgentContext);
    app.conversation.expanded = false;
    paint(&mut app);
    assert!(app.agent_scrollbar(app.agent_parts(false).0).is_none());
    app.conversation.messages = (0..80).map(|i| (false, format!("row {i}"))).collect();
    for editor in [false, true] {
        if editor {
            app.run_action(Action::AgentToEditor);
        }
        paint(&mut app);
        let (track, thumb) = app.agent_scrollbar(app.agent_parts(editor).0).unwrap();
        let x = thumb.x + thumb.w / 2.;
        app.on_mouse_move(x, thumb.y + thumb.h / 2.);
        app.on_mouse_down(MouseButton::Left);
        let near_end = thumb.y + thumb.h / 2. - 8.;
        for step in 0..6 {
            app.on_mouse_move(x + (step % 2) as f32, near_end);
            paint(&mut app);
            assert_eq!(app.agent_parts(editor).0.h, track.h);
            assert!(app.conversation.transcript.scroll.is_some());
        }
        app.on_mouse_move(x, track.y);
        paint(&mut app);
        assert_eq!(app.conversation.transcript.scroll, Some(0.));
        app.on_mouse_move(x, track.bottom());
        app.on_mouse_up(MouseButton::Left);
        paint(&mut app);
        assert_eq!(app.conversation.transcript.scroll, None);
        click(&mut app, (x, track.y + track.h / 2.));
        paint(&mut app);
        let t = &app.conversation.transcript;
        assert!(t.top > 0. && t.top < t.max);
        t.scroll.unwrap();
        app.conversation.transcript.scroll = None;
    }
}

#[test]
fn agent_picture_renders_in_sidebar_and_editor() {
    use crate::app::preview::markdown::ImageSlot;
    let dir = sample_folder("agent-picture-render");
    let path = dir.join("sample image.png");
    let url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    std::fs::write(&path, winc_preview::image::decode_data_url(url).unwrap().1).unwrap();
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    paint(&mut app);
    app.conversation.cwd = dir.clone();
    app.conversation.expanded = false;
    app.conversation
        .messages
        .push((false, "![sample](sample%20image.png)".into()));
    for editor in [false, true] {
        if editor {
            app.run_action(Action::AgentToEditor);
        }
        let start = std::time::Instant::now();
        loop {
            app.poll_images();
            paint(&mut app);
            let md = app.agent_sidebar.pictures.as_ref().unwrap();
            if let Some(ImageSlot::Ready { pixels, .. }) = md.images.get(&path)
                && let Some((rect, _)) = app.conversation.transcript.links.first()
                && pixels.iter().any(|px| {
                    px.width
                        == (rect.w * app.frame.renderer.as_ref().unwrap().scale()).round() as u32
                })
            {
                assert!(rect.w <= app.agent_parts(editor).0.w);
                if editor {
                    let r = *rect;
                    click(&mut app, (r.x + r.w / 2., r.y + r.h / 2.));
                    assert_eq!(
                        app.editor.active().and_then(|d| d.path.as_ref()),
                        Some(&path)
                    );
                }
                break;
            }
            assert!(
                start.elapsed().as_secs() < 10,
                "{:?} {:?}",
                md.images.keys(),
                app.conversation.transcript.links
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[test]
fn agent_panel_history_and_stream_share_markdown_layout() {
    let dir = sample_folder("agent-markdown-history");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::AttachAgentContext);
    app.conversation.expanded = false;
    app.conversation.messages = (0..200)
        .map(|i| (i % 2 == 0, format!("**row {i}**")))
        .collect();
    app.conversation
        .messages
        .push((false, "~~~rust\nfn main()".into()));
    paint(&mut app);
    let t = &mut app.conversation.transcript;
    assert_eq!(t.blocks[0][0].1.text.trim(), "row 0");
    assert_eq!(t.blocks[1][0].1.text.trim(), "row 1");
    assert_eq!(t.ends.len(), 201);
    assert!(t.hits.first().unwrap().1 > t.ends[100].chars);
    let top = t.ends[49].y;
    t.scroll = Some(top);
    app.conversation
        .messages
        .last_mut()
        .unwrap()
        .1
        .push_str(" {}\n~~~");
    paint(&mut app);
    let t = &app.conversation.transcript;
    assert_eq!(t.top, top);
    assert_eq!(t.hits.first().unwrap().1, t.ends[49].chars);
    assert!(t.all.trim_end().ends_with("fn main() {}"));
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
    paint(&mut app);
    let caret = app.ime.cursor.unwrap();
    assert!(input.contains(caret.x, caret.y));
    app.on_ime(Ime::Commit("你好".into()));
    assert_eq!(app.conversation.input.text(), "你好");
    shoot_if_asked(&mut app, "agent-sidebar");
    app.run_action(Action::AgentToEditor);
    paint(&mut app);
    app.on_ime(Ime::Commit("，世界".into()));
    assert_eq!(app.conversation.input.text(), "你好，世界");
    app.set_clipboard("第一行\n第二行".into(), false);
    app.paste();
    assert_eq!(app.conversation.input.text(), "你好，世界第一行\n第二行");
    app.edit_field(TextField::undo);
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

fn agent_cursor(app: &mut App, r: cpui_render::Rect, expected: winit::window::CursorIcon) {
    app.on_mouse_move(r.x + r.w / 2., r.y + r.h / 2.);
    assert_eq!(
        app.pointer.cursor_icon, expected,
        "{r:?} {:?}",
        app.pointer.hover
    );
}

#[test]
fn agent_palette_shortcut_preserves_draft() {
    let dir = sample_folder("agent-palette");
    let mut app = app_with(&dir.join("short.rs"), false);
    winc_keymap::install(winc_keymap::Preset::VsCode, &Default::default());
    let key = if cfg!(target_os = "macos") {
        "shift+cmd+p"
    } else {
        "ctrl+shift+p"
    };
    for action in [
        Action::ToggleAgent,
        Action::AgentToEditor,
        Action::SplitAgent,
    ] {
        app.run_action(action);
        paint(&mut app);
        assert!(app.agent_focused());
        app.conversation.input.set_text("draft");
        assert!(!app.agent_palette_shortcut(winc_keymap::parse_spec("ctrl+c").unwrap().0));
        assert!(app.agent_palette_shortcut(winc_keymap::parse_spec(key).unwrap().0));
        assert!(app.overlays.picker.open && app.picker_lists_commands());
        app.close_picker();
        assert_eq!(app.conversation.input.text(), "draft");
    }
}

#[test]
fn agent_tab_after_markdown_preview_receives_clicks() {
    let dir = sample_folder("agent-preview-return");
    let path = dir.join("notes.md");
    std::fs::write(&path, "# Notes\n").unwrap();
    let mut app = app_with(&path, false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    paint(&mut app);
    let file = tab_point(&app, 0);
    click(&mut app, file);
    app.set_preview_mode(winc_editor::PreviewMode::Preview);
    for _ in 0..4 {
        app.wait_for_markdown();
        paint(&mut app);
    }
    let preview = app.preview.markdown.area;
    assert!(preview.h > 0.);
    let agent = tab_point(&app, 1);
    click(&mut app, agent);
    paint(&mut app);
    assert!(app.agent_in_editor());
    let (profile, _) = app.agent_header_actions(app.agent_header(true).0);
    agent_cursor(&mut app, profile, winit::window::CursorIcon::Pointer);
    let input = app.agent_parts(true).1;
    click(&mut app, (input.x + 12., input.y + 12.));
    assert!(app.agent_focused());
    assert_eq!(app.preview.markdown.area.h, 0.);
}

#[test]
fn agent_cursor_tracks_controls_and_background_panes() {
    use winit::window::CursorIcon::*;
    let dir = sample_folder("agent-cursor");
    let mut app = app_with(&dir.join("short.rs"), false);
    for action in [
        Action::ToggleAgent,
        Action::AgentToEditor,
        Action::SplitAgent,
    ] {
        app.run_action(action);
        paint(&mut app);
        let editor = app.agent_in_editor();
        let (row, dock, split) = app.agent_header(editor);
        let (profile, new) = app.agent_header_actions(row);
        let (log, input, send) = app.agent_parts(editor);
        let follow = app.agent_follow_rect(input, send);
        app.conversation.failed = false;
        app.conversation.approval = None;
        app.conversation.session = Some("test".into());
        app.conversation.input.set_text("");
        let phone = App::agent_phone(row);
        if phone.w > 0. {
            let (_, git) = App::agent_navigation(row);
            assert!(git.right() <= phone.x && phone.right() <= new.x);
            agent_cursor(&mut app, phone, Pointer);
        }
        for r in [profile, new, dock, split, follow] {
            agent_cursor(&mut app, r, Pointer);
        }
        agent_cursor(&mut app, input, Text);
        agent_cursor(&mut app, log, Default);
        agent_cursor(&mut app, send, Default);
        app.conversation.input.set_text("draft");
        agent_cursor(&mut app, send, Pointer);
        app.conversation.controls.readonly = true;
        agent_cursor(&mut app, send, Default);
        app.conversation.controls.readonly = false;
        if !editor {
            let splitter = app.layout.right_sidebar_splitter;
            agent_cursor(&mut app, splitter, ColResize);
        }
        if app.editor.panes.is_split() {
            let other = app.editor.panes.others[0].id;
            app.focus_pane(other);
            paint(&mut app);
            agent_cursor(&mut app, input, Text);
            agent_cursor(&mut app, profile, Pointer);
            assert_eq!(app.editor.panes.focused, other);
        }
    }
}

#[test]
fn agent_cursor_distinguishes_links_text_and_drag() {
    use winit::event::MouseButton;
    use winit::window::CursorIcon::*;
    let dir = sample_folder("agent-cursor-links");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    let c = &mut app.conversation;
    c.cwd = dir.clone();
    c.failed = false;
    c.expanded = false;
    c.approval = None;
    c.messages.push((
        false,
        "正文 short.rs [入口](src/main.rs#L2)\n\n```rust\nfn test() {}\n```".into(),
    ));
    paint(&mut app);
    let t = &app.conversation.transcript;
    let link = t.links[0].0;
    let copy = t.copies[0].0;
    let text = t.hits[0].0;
    let path = t.hits.iter().find(|(_, a, _)| *a == 3).unwrap().0;
    agent_cursor(&mut app, text, Text);
    app.on_mouse_down(MouseButton::Left);
    agent_cursor(&mut app, copy, Text);
    app.drop_drags();
    assert!(app.conversation.transcript.pressed.is_none());
    agent_cursor(&mut app, copy, Pointer);
    agent_cursor(&mut app, text, Text);
    app.on_mouse_down(MouseButton::Left);
    // No release: the next press must still open the sessions drawer.
    let sessions = App::agent_navigation(app.agent_header(false).0).0;
    click(&mut app, (sessions.x + 10., sessions.y + 10.));
    assert!(app.agent_sidebar.open);
    assert!(app.conversation.transcript.pressed.is_none());
    app.agent_sidebar.open = false;
    for r in [path, copy, link] {
        agent_cursor(&mut app, r, Pointer);
    }
    app.on_mouse_down(MouseButton::Left);
    agent_cursor(&mut app, copy, Text);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(app.pointer.cursor_icon, Pointer);
    assert_eq!(
        app.editor.active().unwrap().path.as_ref(),
        Some(&dir.join("short.rs"))
    );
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
    let input = app.agent_parts(false).1;
    agent_cursor(&mut app, input, winit::window::CursorIcon::Text);
    let side = app.layout.sidebar;
    click(
        &mut app,
        (side.right() - 48.0, winc_theme::TOP_BAR_END + 16.0),
    );
    paint(&mut app);
    assert_eq!(app.editor.tab_count(), 2);
    let (_, dock, _) = app.agent_header(true);
    click(&mut app, (dock.x + dock.w * 0.5, dock.y + dock.h * 0.5));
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
fn agent_stream_preserves_history_and_flushes_on_finish() {
    let dir = sample_folder("agent-stream");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.config.ui_animations = Some(true);
    let c = &mut app.conversation;
    c.messages = vec![(true, "question".into()), (false, "answer ".repeat(80))];
    c.busy = true;
    c.streaming = true;
    c.transcript.delta_at = Some(std::time::Instant::now());
    paint_once(&mut app);
    let c = &mut app.conversation;
    assert!(c.transcript.all.starts_with("question"));
    c.messages[1].1.push_str("最终结果");
    c.busy = false;
    paint_once(&mut app);
    let t = &app.conversation.transcript;
    assert_eq!(t.all.matches("question").count(), 1);
    assert!(t.all.contains("最终结果"));
    assert_eq!(t.top, t.max);
    assert!(!t.animating);
}

#[test]
fn agent_session_order_tracks_execution_not_selection() {
    let path = sample_folder("agent-order").join("short.rs");
    let mut app = app_with(&path, false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    app.conversation.input.insert("older");
    app.conversation.activity_time = 100;
    app.new_parallel();
    app.conversation.input.insert("newer");
    app.conversation.activity_time = 200;
    app.show_sessions(false);
    paint(&mut app);
    let list = App::session_controls(app.session_panel(true).unwrap().0).1;
    click(&mut app, (list.x + 20., list.y + 50.));
    paint(&mut app);
    assert_eq!(app.conversation.input.text(), "older");
    assert_eq!(app.session_order(), [1, 0]);
    click(&mut app, (list.x + 20., list.y + 50.));
    assert_eq!(app.conversation.input.text(), "older");
    app.conversation.activity_time = 300;
    assert_eq!(app.session_order(), [0, 1]);
}

#[test]
fn agent_session_actions_target_the_clicked_conversation() {
    use crate::app::conversation::Choice;
    let dir = sample_folder("agent-context-actions");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.conversation.messages.push((true, "background".into()));
    app.conversation.session = Some("mock".into());
    app.conversation.controls.follow = false;
    app.new_parallel();
    app.show_sessions(false);
    paint(&mut app);
    let list = App::session_controls(app.session_panel(false).unwrap().0).1;
    app.context_click(list.x + 15., list.y + 50.);
    let items = app.conversation.controls.popup.clone();
    assert!(items.iter().any(|(_, c)| matches!(c, Choice::Usage(1))));
    assert!(
        !items
            .iter()
            .any(|(_, c)| matches!(c, Choice::Archive | Choice::Resume))
    );
    app.dismiss_popup();
    for (_, action) in items {
        if matches!(action, Choice::FollowBackground(..) | Choice::Export(_)) {
            app.agent_choice(action);
        }
    }
    assert_eq!(
        app.clipboard_text().as_deref(),
        Some("## You\n\nbackground")
    );
    assert!(app.agent_sessions[0].controls.follow);
    assert!(!app.conversation.controls.follow);
    app.session_menu();
    assert!(
        !app.conversation
            .controls
            .menu
            .iter()
            .any(|(_, c)| matches!(c, Choice::Archive))
    );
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
    assert_eq!(menu_commands(&app).len(), 2);
    assert!(
        app.conversation
            .controls
            .popup
            .iter()
            .all(|(_, choice)| matches!(choice, crate::app::conversation::Choice::Profile(_)))
    );
    assert!(app.popup().is_some());
    app.dismiss_popup();
    let selectors = app.conversation.selectors.map(Option::unwrap);
    assert!(
        selectors
            .windows(2)
            .all(|r| r[0].right() <= r[1].x && r[0].y == r[1].y)
    );
    assert!(selectors[2].right() <= app.agent_parts(false).1.right() + 0.01);
    app.conversation.controls.readonly = true;
    agent_cursor(&mut app, selectors[0], winit::window::CursorIcon::Default);
    app.conversation.controls.readonly = false;
    for (slot, rect) in selectors.into_iter().enumerate() {
        agent_cursor(&mut app, rect, winit::window::CursorIcon::Pointer);
        assert_eq!(
            app.hover_at(rect.x + 10., rect.y + 20.),
            Hover::Agent(crate::app::workspace::AgentHit::Selector(slot))
        );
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
            assert_eq!(menu_commands(&app).len(), 2);
        }
        app.dismiss_popup();
    }
}

#[test]
fn agent_activity_modes_keep_answers_visible() {
    use crate::app::conversation::{Choice, Detail};
    let dir = sample_folder("agent-display");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    let c = &mut app.conversation;
    c.failed = false;
    c.expanded = false;
    c.approval = None;
    c.messages.push((true, "question".into()));
    for update in [
        r#"{"sessionUpdate":"tool_call","toolCallId":"first","kind":"read","title":"read one","status":"completed"}"#,
        r#"{"sessionUpdate":"tool_call","toolCallId":"second","kind":"execute","title":"run check","status":"failed","content":[{"type":"content","content":{"type":"text","text":"diagnostic detail"}}]}"#,
    ] {
        c.incoming(&format!(
            r#"{{"method":"session/update","params":{{"update":{update}}}}}"#
        ));
    }
    c.messages.push((false, "**Final answer**".into()));
    paint(&mut app);
    let t = &app.conversation.transcript;
    assert_eq!(t.ends[1].y, t.ends[2].y);
    assert!(!t.activity[&1].failed);
    assert!(t.activity[&2].failed);
    let summary = t.activity[&1].group.as_deref().unwrap();
    assert!(summary.contains(winc_i18n::t!("workspace-agent-done")));
    assert!(!summary.contains(winc_i18n::t!("workspace-agent-failed")));
    assert!(t.all.contains("Final answer") && !t.all.contains("diagnostic detail"));
    let press = |app: &mut App, action: &str, index: usize| {
        let r = app
            .conversation
            .buttons
            .iter()
            .find(|(_, id, i)| *i == index && id == action)
            .unwrap()
            .0;
        click(app, (r.x + 5., r.y + 10.));
        paint(app);
    };
    press(&mut app, "group", 1);
    assert!(app.conversation.transcript.activity[&2].title.is_some());
    press(&mut app, "", 2);
    assert!(
        app.conversation
            .transcript
            .all
            .contains("diagnostic detail")
    );
    press(&mut app, "group", 1);
    assert!(
        !app.conversation
            .transcript
            .all
            .contains("diagnostic detail")
    );
    for mode in [Detail::Standard, Detail::Full, Detail::Compact] {
        app.agent_choice(Choice::Detail(mode));
        paint(&mut app);
        let t = &app.conversation.transcript;
        assert_eq!(t.activity[&1].group.is_some(), mode == Detail::Compact);
        assert_eq!(t.all.contains("diagnostic detail"), mode == Detail::Full);
        assert!(t.all.contains("Final answer"));
    }
}

#[test]
fn agent_activity_link_follow_and_review() {
    let dir = sample_folder("agent-link");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    let c = &mut app.conversation;
    c.failed = false;
    c.expanded = false;
    c.cwd = dir.clone();
    c.controls.follow = true;
    c.incoming(r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"edit","kind":"edit","title":"Editing files","locations":[{"path":"demo.md"}]}}}"#);
    app.poll_agent();
    std::fs::write(dir.join("demo.md"), "one\ntwo\n").unwrap();
    app.conversation.incoming(r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update","toolCallId":"edit","status":"completed","content":[{"type":"diff","path":"demo.md","oldText":"one\nold","newText":"one\ntwo"}]}}}"#);
    app.poll_agent();
    assert_eq!(
        app.editor.active().unwrap().path.as_ref(),
        Some(&dir.join("demo.md"))
    );
    assert!(!app.editor.active().unwrap().selection.is_empty());
    std::fs::write(dir.join("demo.md"), "one\ntwo\nthree\n").unwrap();
    app.conversation.incoming(r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"terminal","title":"Add-Content demo.md","kind":"execute","status":"in_progress","content":[{"type":"terminal","terminalId":"t"}]}}}"#);
    app.conversation.incoming(r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update","toolCallId":"terminal","status":"completed","_meta":{"terminal_output":{"data":"done\n","terminal_id":"t"},"terminal_exit":{"exit_code":0,"terminal_id":"t"}}}}}"#);
    app.poll_agent();
    assert!(
        app.conversation
            .messages
            .iter()
            .any(|(_, s)| s.contains("+ three"))
    );
    app.conversation.status = winc_i18n::t!("workspace-agent-done").into();
    app.conversation.controls.profile = Some("codex-acp".into());
    app.conversation
        .messages
        .push((false, "已更新 [入口](src/main.rs#L2)。".into()));
    shoot_if_asked(&mut app, "agent-activity");
    let (r, url) = app.conversation.transcript.links.first().unwrap().clone();
    assert_eq!(&*url, "src/main.rs#L2");
    click(&mut app, (r.x + r.w / 2., r.y + r.h / 2.));
    assert_eq!(
        app.editor.active().unwrap().path.as_ref(),
        Some(&dir.join("src/main.rs"))
    );
    assert!(app.conversation.messages[0].1.contains("- old"));
}
#[test]
fn agent_pulse_only_ticks_during_active_work() {
    let dir = sample_folder("agent-pulse");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    app.config.ui_animations = Some(true);
    let c = &mut app.conversation;
    c.failed = false;
    c.approval = None;
    c.busy = true;
    c.session = Some("local".into());
    paint(&mut app);
    assert!(app.conversation.transcript.pulse_due.is_some());
    app.conversation.incoming(r#"{"id":1,"method":"session/request_permission","params":{"options":[{"optionId":"ok","name":"Once"}]}}"#);
    paint(&mut app);
    assert!(app.conversation.transcript.pulse_due.is_none());
    app.conversation.choose("1", 0);
    paint(&mut app);
    assert!(app.conversation.transcript.pulse_due.is_some());
    app.config.ui_animations = Some(false);
    paint(&mut app);
    assert!(app.conversation.transcript.pulse_due.is_none());
    app.config.ui_animations = Some(true);
    app.conversation.busy = false;
    paint(&mut app);
    assert!(app.conversation.transcript.pulse_due.is_none());
}
#[test]
fn agent_tray_permissions_and_queue_actions() {
    use crate::app::conversation::tray::Action as Tray;
    let dir = sample_folder("agent-tray");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    let c = &mut app.conversation;
    c.failed = false;
    c.approval = None;
    c.busy = true;
    c.session = Some("local".into());
    for text in ["one", "two", "three"] {
        app.conversation.input.insert(text);
        app.agent_submit();
    }
    for id in [9, 2] {
        app.conversation.incoming(&format!(r#"{{"id":{id},"method":"session/request_permission","params":{{"toolCall":{{"title":"Run","rawInput":{{"command":"cargo test"}},"content":[{{"type":"diff","path":"a.rs","oldText":"a","newText":"b"}}]}},"options":[{{"optionId":"once","name":"Once"}},{{"optionId":"no","name":"Reject"}}]}}}}"#));
    }
    let hit = |app: &mut App, a: Tray| {
        paint(app);
        let r = app
            .conversation
            .tray
            .hits
            .iter()
            .find(|(_, action)| *action == a)
            .unwrap_or_else(|| panic!("missing {a:?} {:?}", app.conversation.tray.hits))
            .0;
        assert!(r.y >= app.agent_parts(true).0.bottom() && r.bottom() <= app.agent_parts(true).1.y);
        (r.x + r.w / 2., r.y + r.h / 2.)
    };
    let press = |app: &mut App, a: Tray| {
        let point = hit(app, a);
        click(app, point);
    };
    assert_eq!(app.conversation.request().unwrap().0.command, "cargo test");
    hit(&mut app, Tray::Diff(0, 0));
    press(&mut app, Tray::Request(1));
    press(&mut app, Tray::Decide(1, 1));
    assert!(app.conversation.messages[1].1.ends_with("Reject"));
    press(&mut app, Tray::Decide(0, 0));
    assert!(!app.conversation.waiting_permission());
    app.conversation.steering_supported = true;
    hit(&mut app, Tray::Steer(1));
    let (x, y) = hit(&mut app, Tray::Move(2));
    app.drag_prompt(0, x, y);
    assert_eq!(
        app.conversation
            .queue
            .iter()
            .map(|q| q.id)
            .collect::<Vec<_>>(),
        [1, 2, 0]
    );
    press(&mut app, Tray::Fold);
    assert!(app.conversation.tray.folded);
    press(&mut app, Tray::Fold);
    press(&mut app, Tray::Remove(1));
    press(&mut app, Tray::Edit(2));
    assert_eq!(app.conversation.input.text(), "three");
    assert_eq!(app.conversation.queue.len(), 1);
}
#[test]
fn agent_parallel_drafts_and_queued_edits_are_independent() {
    let dir = sample_folder("agent-queue");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    let c = &mut app.conversation;
    c.failed = false;
    c.expanded = false;
    c.busy = true;
    c.session = Some("local".into());
    c.input.insert("queued");
    app.agent_submit();
    assert_eq!(app.conversation.queue.len(), 1);
    app.conversation.input.insert("second");
    app.agent_submit();
    assert_eq!(app.conversation.queue.len(), 2);
    app.new_parallel();
    assert!(app.conversation.queue.is_empty());
    app.conversation.input.insert("separate draft");
    app.agent_choice(crate::app::conversation::Choice::Switch(0));
    app.agent_choice(crate::app::conversation::Choice::Queued(0, true));
    assert_eq!(app.conversation.input.text(), "queued");
    assert_eq!(app.agent_sessions[0].input.text(), "separate draft");
}

#[test]
fn agent_skills_are_visible_and_inserted_without_submitting() {
    use winit::keyboard::NamedKey;
    let mut app = app_with(&sample_folder("agent-skills"), false);
    app.run_action(Action::ToggleAgent);
    paint(&mut app);
    let c = &mut app.conversation;
    c.input.set_text("/");
    c.controls.commands = (0..15).map(|n| format!("/cmd{n}")).collect();
    c.controls.commands.extend(["$code-review".into(), "$drawio".into()]);
    app.agent_suggestions();
    assert!(app.conversation.controls.menu.iter().take(9).any(|(label,_)| label.contains("drawio")));
    for prefix in ["/dr", "/$dr", "$dr"] {
        app.conversation.input.set_text(prefix);
        app.agent_suggestions();
        assert_eq!(app.conversation.controls.menu.len(), 1);
        assert!(app.command_suggestion_key(NamedKey::Tab));
        assert_eq!(app.conversation.input.text(), "$drawio ");
    }
    app.conversation.input.set_text("$");
    assert!(app.command_suggestion_key(NamedKey::ArrowDown));
    assert!(app.command_suggestion_key(NamedKey::ArrowDown));
    assert!(app.command_suggestion_key(NamedKey::Enter));
    assert_eq!(app.conversation.input.text(), "$drawio ");
    app.conversation.input.set_text("/history");
    assert!(!app.command_suggestion_key(NamedKey::Enter));
}

#[test]
fn agent_symbol_context_and_session_menu() {
    let dir = sample_folder("agent-symbol-refs");
    let mut app = app_with(&dir.join("src/main.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.conversation.input.insert("check @symbol:main");
    app.agent_suggestions();
    let choice = app
        .conversation
        .controls
        .menu
        .iter()
        .find(|(s, _)| s.contains("main"))
        .unwrap()
        .1
        .clone();
    app.agent_choice(choice);
    assert_eq!(app.conversation.chips[0].path, dir.join("src/main.rs"));
    assert_eq!(app.conversation.input.text(), "check ");
    app.new_parallel();
    app.agent_choice(crate::app::conversation::Choice::Sessions);
    assert!(app.agent_sidebar.open);
    assert!(app.session_count() >= 2);
    shoot_if_asked(&mut app, "agent-session-drawer");
    let (side, overlay) = app.session_panel(false).unwrap();
    let (_, list, history, _) = App::session_controls(side);
    click(&mut app, (history.x + 10., history.y + 10.));
    assert!(app.agent_sidebar.archived);
    click(&mut app, (history.x + 10., history.y + 10.));
    assert!(!app.agent_sidebar.archived);
    click(&mut app, (list.x + 24., list.y + 52.));
    assert_eq!(app.conversation.input.text(), "check ");
    assert_eq!(app.agent_sidebar.open, !overlay);
    if overlay {
        app.show_sessions(false);
        let (_, input, send) = app.agent_parts(false);
        let original = app.conversation.input.text().to_owned();
        click(&mut app, (input.x + 15., input.y + 8.));
#[test]
fn agent_diff_comments_gutter_and_stale_file() {
    use winc_editor::diff_view::{DiffSide, DiffView};
    let dir = sample_folder("agent-review-gutter");
    let mut app = app_with(&dir, false);
    let path = dir.join("changed.txt");
    std::fs::write(&path, "new").unwrap();
    let lang = winc_syntax::detect("changed.txt");
    let mut view = DiffView::new(
        DiffSide::new("old", "old", None, lang),
        DiffSide::new("new", "new", Some(path.clone()), lang),
    );
    view.repo_path = Some(path.clone());
    app.show_compare("changed", view);
    paint(&mut app);
    let button = app.hits.diff.iter()
        .find(|(_, t)| *t == crate::app::DiffTarget::Comment(1, 0))
        .unwrap().0;
    click(&mut app, (button.x + button.w / 2., button.y + button.h / 2.));
    assert!(app.bars.goto_input.is_some());
    app.bars.goto_input.as_mut().unwrap().insert("feedback");
    app.submit_prompt();
    assert_eq!(app.conversation.comments.len(), 1);
    app.conversation.session = Some("local".into());
    app.conversation.failed = false;
    app.conversation.busy = true;
    std::fs::write(path, "different").unwrap();
    app.agent_submit();
    assert!(app.conversation.queue.is_empty());
    assert_eq!(app.conversation.comments.len(), 1);
    assert!(app.conversation.status.contains(winc_i18n::t!("review-stale")));
}

#[test]
fn agent_diff_comments_batch_and_guard_drafts() {
    use crate::app::conversation::Choice;
    use winc_editor::diff_view::{DiffSide, DiffView, ReadSelection};
    let dir = sample_folder("agent-review-comments");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    let c = &mut app.conversation;
    c.failed = false;
    c.busy = true;
    c.session = Some("local".into());
    c.input.insert("check tests");
    let lang = winc_syntax::detect("demo.rs");
    let path = dir.join("demo.rs");
    std::fs::write(&path, "one\ntwo\n").unwrap();
    let mut view = DiffView::new(
        DiffSide::new("old", "old", None, lang),
        DiffSide::new("new", "one\ntwo\n", Some(path.clone()), lang),
    );
    view.repo_path = Some(path.clone());
    view.read_selection = Some(ReadSelection { side: 1, range: (0, 8) });
    app.show_compare("demo", view);
    app.begin_comment(None);
    app.bars.goto_input.as_mut().unwrap().insert("keep both");
    app.submit_prompt();
    assert_eq!(app.conversation.comments.len(), 1);
    assert_eq!(app.conversation.input.text(), "check tests");
    app.agent_choice(Choice::EditComment(0));
    app.bars.goto_input.as_mut().unwrap().set_text("keep both lines");
    app.submit_prompt();
    app.conversation.incoming(r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"edit","kind":"edit","content":[{"type":"diff","path":"other.rs","oldText":"old","newText":"new"}]}}}"#);
    app.agent_choice(Choice::Preview(0, 0));
    app.begin_comment(Some((0, 0)));
    app.bars.goto_input.as_mut().unwrap().insert("restore");
    app.submit_prompt();
    assert_eq!(app.conversation.comments.len(), 2);
    app.agent_submit();
    let body = &app.conversation.queue.front().unwrap().blocks[0];
    assert!(body.contains("check tests") && body.contains("keep both lines"));
    assert!(body.contains("demo.rs (new, snapshot lines 1-2)") && body.contains("> two"));
    assert!(body.contains("other.rs (old, preview-relative lines 1-1)") && body.contains("restore"));
    assert!(app.conversation.comments.is_empty());
    app.new_parallel();
    app.begin_comment(Some((0, 0)));
    assert!(app.bars.goto_input.is_none());
    app.agent_choice(Choice::Switch(0));
    app.agent_choice(Choice::Preview(0, 0));
    app.begin_comment(Some((1, 0)));
    app.bars.goto_input.as_mut().unwrap().insert("revisit");
    app.submit_prompt();
    let log = app.agent_parts(false).0;
    app.agent_choice(Choice::Comments);
    app.show_agent_menu(log);
    app.run_agent_menu(0);
    let snapshot = app.editor.active().unwrap().diff.as_deref().unwrap();
    assert_eq!(app.comment_at(snapshot, 1, 0), Some(0));
    app.run_agent_menu(1);
    assert!(app.conversation.comments.is_empty());
}

        assert!(app.agent_sidebar.open);
        app.on_mouse_move(send.right() - 1., send.y + 5.);
        assert_eq!(app.pointer.cursor_icon, winit::window::CursorIcon::Pointer);
        click(&mut app, (send.right() - 1., send.y + 5.));
        assert!(!app.agent_sidebar.open);
        assert_eq!(app.conversation.input.text(), original);
    }
}

#[test]
fn agent_sidebar_and_git_attachment_have_independent_targets() {
    use crate::app::conversation::Choice;
    let dir = sample_folder("agent-sidebar-wide");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    paint(&mut app);
    let row = app.agent_header(true).0;
    let (button, _) = App::agent_navigation(row);
    click(&mut app, (button.x + 10., button.y + 10.));
    shoot_if_asked(&mut app, "agent-session-sidebar");
    let (side, overlay) = app.session_panel(true).unwrap();
    assert!(!overlay);
    let (log, input, _) = app.agent_parts(true);
    assert!(side.right() <= log.x && side.right() <= input.x);
    app.agent_choice(Choice::Snapshot("@git".into(), "+ added".into()));
    paint(&mut app);
    let log = app.agent_parts(true).0;
    let y = log.y + log.h + 10.;
    click(&mut app, (log.x + 15., y));
    assert!(!app.agent_in_editor());
    assert_eq!(app.conversation.extra, ["@git"]);
    assert!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string()
            .contains("+ added")
    );
    app.run_action(Action::AgentToEditor);
    paint(&mut app);
    click(&mut app, (log.right() - 12., y));
    assert!(app.conversation.extra.is_empty());
}

#[test]
fn agent_editor_centers_the_conversation_without_narrowing_split_panes() {
    let path = sample_folder("agent-centered-column").join("short.rs");
    let mut app = app_with(&path, false);
    app.run_action(Action::ToggleAgent);
    let side = app.sidebar_view_rect(SidebarView::Agent);
    assert_eq!(app.agent_area(false), side);
    app.run_action(Action::AgentToEditor);
    for width in [1600., 1051., 856., 490.] {
        app.layout.editor.x = 125.;
        app.layout.editor.w = width;
        let (log, input, send) = app.agent_parts(true);
        let header = app.agent_header(true).0;
        assert_eq!(log.w, (width - 16.).min(840.));
        assert_eq!((input.x, input.w), (log.x, log.w));
        assert_eq!(header.x + 8., input.x);
        assert!((input.x + input.w * 0.5 - 125. - width * 0.5).abs() <= 0.5);
        assert!(send.right() <= input.right());
    }
    app.layout.editor.w = 1600.;
    let setting = winc_layout::Setting::AgentEditorWidth;
    app.settings_adjust(setting, false);
    assert_eq!(app.agent_parts(true).1.w, 820.);
    let (saved, problems) = winc_config::Config::parse(&app.config.to_json());
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(saved.ui_agent_editor_width, Some(820));
    app.settings_adjust(setting, true);
    assert_eq!(app.config.ui_agent_editor_width, None);
    app.config.ui_agent_editor_width = Some(1015);
    let (log, input, _) = app.agent_parts(true);
    assert_eq!((log.w, input.w), (1015., 1015.));
    app.layout.editor.w = 500.;
    assert_eq!(app.agent_parts(true).1.w, 484.);
}

#[test]
fn agent_session_divider_resizes_and_resets() {
    use winit::{event::MouseButton, window::CursorIcon};
    let dir = sample_folder("agent-session-width");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.run_action(Action::ToggleAgent);
    app.run_action(Action::AgentToEditor);
    app.show_sessions(false);
    app.conversation.messages = (0..200)
        .map(|i| {
            (
                i % 2 == 0,
                format!("**message {i}** {}", "word ".repeat(20)),
            )
        })
        .collect();
    paint(&mut app);
    let (side, overlay) = app.session_panel(true).unwrap();
    assert!(!overlay);
    let y = side.y + 80.;
    let original = app.conversation.transcript.key.unwrap();
    let (log, input, _) = app.agent_parts(true);
    app.on_mouse_move(side.right() - 2., y);
    assert_eq!(app.pointer.cursor_icon, CursorIcon::ColResize);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(side.right() + 78., y);
    assert_eq!(app.pointer.cursor_icon, CursorIcon::ColResize);
    let resized = app.agent_parts(true);
    assert_eq!(resized.0.x, log.x + 80.);
    assert_eq!(resized.1.w, input.w - 80.);
    paint(&mut app);
    assert_eq!(app.conversation.transcript.key, Some(original));
    app.conversation
        .messages
        .last_mut()
        .unwrap()
        .1
        .push_str(" streamed");
    app.on_mouse_move(side.x, y);
    paint(&mut app);
    assert_eq!(app.conversation.transcript.key, Some(original));
    assert!(
        app.conversation
            .transcript
            .all
            .trim_end()
            .ends_with("streamed")
    );
    assert_eq!(app.session_panel(true).unwrap().0.w, 200.);
    app.on_mouse_move(app.layout.editor.right(), y);
    assert!(app.agent_parts(true).1.w >= 324.);
    app.on_mouse_move(side.right() + 78., y);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert_eq!(
        app.conversation.transcript.key.unwrap().width,
        resized.0.w - 8.
    );
    app.show_sessions(true);
    app.show_sessions(false);
    paint(&mut app);
    let wider = app.session_panel(true).unwrap().0;
    assert_eq!(wider.w, side.w + 80.);
    double_click(&mut app, (wider.right(), y));
    assert_eq!(app.session_panel(true).unwrap().0.w, side.w);
}
