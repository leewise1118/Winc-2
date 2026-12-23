//! 编辑区的测试：编辑、多光标、折叠、格式化、导航、粘贴、滚动与缩略图、十六进制视图、
//! 需要整形的文字。

use super::*;

mod compare;

#[test]
fn debug_breakpoint_gutter_and_wrapped_frame() {
    let dir = sample_folder("debug-breakpoint");
    let path = dir.join("source.txt");
    std::fs::write(&path, format!("first\n{}\nlast\n", "word ".repeat(70))).unwrap();
    let mut app = app_with(&path, false);
    app.config.word_wrap = Some(true);
    paint(&mut app);
    let doc = app.editor.active().unwrap();
    let path = doc.path.clone().unwrap();
    assert!(doc.rows_of(1) >= 2);
    let h = app.fonts.line_height;
    let x = app.layout.gutter.x + winc_theme::GUTTER_PADDING / 2.0;
    let y = app.layout.text.y + 1.5 * h;
    assert_eq!(app.breakpoint_at(x, y), Some(1));
    assert_eq!(app.breakpoint_at(x, y + h), None);
    assert_eq!(app.breakpoint_at(app.layout.gutter.right() - 2.0, y), None);
    assert_eq!(app.breakpoint_at(x + winc_theme::GUTTER_PADDING, y), None);
    click(&mut app, (x, y));
    assert!(app.editor.active().unwrap().breakpoints().get(1).is_some());
    paint(&mut app);
    let pixel = |app: &App, y: f32| {
        let image = app.frame.renderer.as_ref().unwrap().snapshot().unwrap();
        let col = ((app.layout.text.x + 1.) * SCALE) as usize;
        image.pixels[(y * SCALE) as usize * image.width as usize + col]
    };
    let before = [pixel(&app, y), pixel(&app, y + h)];
    app.native_debug.execution = Some((path.clone(), 1, true));
    paint(&mut app);
    let primary = [pixel(&app, y), pixel(&app, y + h)];
    assert_ne!(before[0], primary[0]);
    assert_ne!(before[1], primary[1]);
    app.native_debug.execution = Some((path, 1, false));
    paint(&mut app);
    assert_ne!(primary[0], pixel(&app, y));
    click(&mut app, (x, y));
    assert!(app.editor.active().unwrap().breakpoints().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

pub(super) mod cursors;
pub(super) mod editing;
mod hex;
mod snippet;
mod text_drag;
// 格式化的测试用 sh 脚本冒充格式化工具。
#[cfg(unix)]
pub(super) mod format;
pub(super) mod navigation;
pub(super) mod paste;
mod vim;

/// 当前编辑文档的全文。
fn text(app: &App) -> String {
    let doc = app.editor.active().unwrap();
    doc.text_range(0, doc.text().end_pos()).unwrap()
}
