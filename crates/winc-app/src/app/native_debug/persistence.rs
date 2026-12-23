//! 工作区调试现场仅包含用户设置，不恢复进程、断点验证状态或上次调试的数据。
use super::layout::{DebugLayout, DebugPaneGroup, DebugView, VIEWS};
use super::{App, Json, PathBuf};
use winc_config::Session;
use winc_editor::{Breakpoint, Breakpoints};

type Points = Vec<(PathBuf, Vec<Json>)>;

fn save_point(bp: &Breakpoint) -> Json {
    let mut fields = vec![
        ("line", Json::Number(bp.line as f64)),
        ("enabled", Json::Bool(bp.enabled)),
    ];
    for (key, value) in [
        ("condition", &bp.condition),
        ("hitCondition", &bp.hit_condition),
        ("logMessage", &bp.log_message),
    ] {
        if let Some(expr) = value {
            fields.push((key, Json::String(expr.clone())));
        }
    }
    Json::object(fields)
}

fn read_point(value: &Json) -> Option<Breakpoint> {
    let line = value.get("line")?.as_number()?;
    if !(0.0..f64::from(i32::MAX)).contains(&line) || line.fract() != 0.0 {
        return None;
    }
    let string = |key| value.get(key)?.as_str().map(str::to_owned);
    Some(Breakpoint {
        line: line as usize,
        enabled: value.get("enabled").map_or(Some(true), Json::as_bool)?,
        verified: false,
        condition: string("condition"),
        hit_condition: string("hitCondition"),
        log_message: string("logMessage"),
    })
}

fn name(view: DebugView) -> &'static str {
    match view {
        DebugView::Frames => "frames",
        DebugView::Breakpoints => "breakpoints",
        DebugView::Variables => "variables",
        DebugView::Memory => "memory",
        DebugView::Modules => "modules",
        DebugView::Console => "console",
        DebugView::Terminal => "terminal",
    }
}

fn save_layout(layout: &DebugLayout) -> Json {
    let tabs = |items: &[DebugView]| {
        Json::Array(
            items
                .iter()
                .map(|&v| Json::String(name(v).into()))
                .collect(),
        )
    };
    let dock = |groups: &[DebugPaneGroup]| {
        Json::Array(
            groups
                .iter()
                .map(|g| {
                    Json::object([
                        ("tabs", tabs(&g.tabs)),
                        ("active", Json::String(name(g.current()).into())),
                        ("ratio", Json::Number(f64::from(g.ratio))),
                    ])
                })
                .collect(),
        )
    };
    Json::object([
        ("left", dock(&layout.left)),
        ("right", dock(&layout.right)),
        ("bottom", dock(&layout.bottom)),
        ("hidden", tabs(&layout.hidden)),
    ])
}

/// 每个子视图只出现一次。丢失、重复、空组或损坏的比例一律回退到默认布局。
fn read_layout(value: &Json) -> Option<DebugLayout> {
    let mut remaining = VIEWS.to_vec();
    let mut tabs = |items: &Json| -> Option<Vec<DebugView>> {
        items
            .as_array()?
            .iter()
            .map(|item| {
                let key = item.as_str()?;
                let at = remaining.iter().position(|&v| name(v) == key)?;
                Some(remaining.swap_remove(at))
            })
            .collect()
    };
    let hidden = tabs(value.get("hidden")?)?;
    let mut dock = |key| -> Option<Vec<DebugPaneGroup>> {
        value
            .get(key)?
            .as_array()?
            .iter()
            .map(|group| {
                let tabs = tabs(group.get("tabs")?)?;
                let selected = group.get("active")?.as_str()?;
                let active = tabs.iter().position(|&v| name(v) == selected)?;
                let ratio = group.get("ratio")?.as_number()? as f32;
                if !ratio.is_finite() || ratio <= 0.0 || ratio > 1000.0 {
                    return None;
                }
                Some(DebugPaneGroup {
                    tabs,
                    active,
                    ratio,
                })
            })
            .collect()
    };
    let layout = DebugLayout {
        left: dock("left")?,
        right: dock("right")?,
        bottom: dock("bottom")?,
        hidden,
    };
    remaining.is_empty().then_some(layout)
}

impl App {
    pub(in crate::app) fn native_debug_session(&self) -> (Points, Option<Json>) {
        let points = self
            .editor
            .all_breakpoints()
            .into_iter()
            .map(|(path, bp)| (path, bp.iter().map(save_point).collect()))
            .collect();
        let layout = (self.native_debug.layout != DebugLayout::default())
            .then(|| save_layout(&self.native_debug.layout));
        (points, layout)
    }

    /// 调试设置变更通过与其他窗口共享的后台写入队列保存。
    pub(crate) fn remember_debug(&mut self) {
        let Some(folder) = self.session_key() else {
            return;
        };
        if self.restoring_tabs() {
            return;
        }
        let (breakpoints, debug_layout) = self.native_debug_session();
        if self
            .state
            .session_for(&folder)
            .is_some_and(|s| s.native_breakpoints == breakpoints && s.debug_layout == debug_layout)
        {
            return;
        }
        self.update_state(move |state| {
            if let Some(session) = state.sessions.iter_mut().find(|s| s.folder == folder) {
                session.native_breakpoints = breakpoints;
                session.debug_layout = debug_layout;
            } else {
                state.set_session(Session {
                    folder,
                    native_breakpoints: breakpoints,
                    debug_layout,
                    ..Session::default()
                });
            }
        });
    }

    pub(in crate::app) fn restore_debug(&mut self, session: Option<&Session>) {
        self.native_debug.layout = session
            .and_then(|s| s.debug_layout.as_ref())
            .and_then(read_layout)
            .unwrap_or_default();
        if let Some(session) = session {
            for (path, values) in &session.native_breakpoints {
                let mut points = Breakpoints::default();
                for point in values.iter().filter_map(read_point) {
                    points.insert(point);
                }
                self.editor.set_breakpoints(path.clone(), points);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::{DebugDock, Placement};
    use super::*;
    #[test]
    fn debug_layout_roundtrip_and_invalid_input() {
        let mut layout = DebugLayout::default();
        layout.place(DebugView::Frames, Placement::Split(DebugDock::RightSidebar));
        layout.place(DebugView::Memory, Placement::Merge(DebugView::Terminal));
        layout.place(DebugView::Breakpoints, Placement::Hide);
        layout.resize(DebugDock::BottomPanel, 0, 0.31);
        let data = Json::parse(&save_layout(&layout).compact()).unwrap();
        assert_eq!(read_layout(&data), Some(layout.clone()));
        layout.hidden.push(DebugView::Console);
        assert!(read_layout(&save_layout(&layout)).is_none());
        layout.hidden.pop();
        layout.bottom[0].ratio = 0.;
        assert!(read_layout(&save_layout(&layout)).is_none());
    }

    #[test]
    fn debug_point_roundtrip_resets_verification() {
        let mut point = Breakpoint {
            line: 13,
            enabled: false,
            verified: true,
            condition: Some("n == 2".into()),
            hit_condition: Some("3".into()),
            log_message: Some("result: {foo.bar}".into()),
        };
        let saved = save_point(&point);
        point.verified = false;
        assert_eq!(read_point(&saved), Some(point));
        for line in [-1.0, 0.5, f64::INFINITY] {
            assert!(read_point(&Json::object([("line", Json::Number(line))])).is_none());
        }
    }
}
