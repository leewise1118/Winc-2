use super::layout::*;
use super::*;
use crate::app::{AuxTab, Focus};
use winc_i18n::t;

impl DebugView {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Frames => t!("debug-frames"),
            Self::Breakpoints => t!("debug-breakpoints"),
            Self::Variables => t!("native-debug-variables"),
            Self::Memory => t!("debug-memory"),
            Self::Modules => t!("debug-modules"),
            Self::Console => t!("debug-console"),
            Self::Terminal => t!("debug-terminal"),
        }
    }
}

impl Input {
    pub(crate) fn point_labels() -> [&'static str; 3] {
        [
            t!("debug-condition"),
            t!("debug-hit-count"),
            t!("debug-log-message"),
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Input {
    Repl,
    Watch,
    EditWatch(usize),
    Set(i64, String),
    Inspect(inspect::Action),
    Point(PathBuf, usize, usize),
}
#[derive(Clone, Debug)]
pub(crate) enum Action {
    Cmd(&'static str),
    Tab(DebugView),
    Area(DebugView),
    Splitter(DebugDock, usize, f32, f32),
    Place(DebugView, Placement),
    Layout(bool),
    LayoutMenu,
    Close,
    ClearConsole,
    ChangeContext,
    Configs,
    Config(usize),
    Threads,
    Thread(i64),
    Frame(usize),
    Variable(i64, String, String, i64, String),
    Expand(i64),
    Input(Input),
    Inspect(inspect::Action),
    Watch(usize),
    RemoveWatch(usize),
    DeletePoint(PathBuf, usize),
    EnablePoint(PathBuf, usize),
    Point(PathBuf, usize, bool),
    Filter(usize),
    All(bool),
    Terminal,
    None,
}
use Action as A;
impl DebugState {
    fn evaluate(&mut self, expr: &str, context: &str, q: Query) {
        let mut args = vec![("expression", text(expr)), ("context", text(context))];
        if let Some(frame) = self.frame {
            args.push(("frameId", number(frame)));
        }
        self.request("evaluate", Json::object(args), q);
    }
    // Expressions can call functions. Never silently replay one configuration's
    // watches against another target. Workspace changes drop the whole state.
    pub(super) fn select_watches(&mut self, name: &str) {
        if self.watch_config.as_deref() == Some(name) {
            return;
        }
        if let Some(previous) = self.watch_config.replace(name.to_owned()) {
            let expressions = self
                .watches
                .drain(..)
                .map(|(expr, _)| expr)
                .collect::<Vec<_>>();
            if !expressions.is_empty() {
                self.saved_watches.insert(previous, expressions);
            }
            if let Some(saved) = self.saved_watches.remove(name) {
                self.watches
                    .extend(saved.into_iter().map(|expr| (expr, None)));
            }
        }
    }
    pub(super) fn refresh_watches(&mut self) {
        if self.phase != Phase::Paused {
            return;
        }
        // A newer refresh supersedes outstanding evaluations in the same frame.
        self.pending.retain(|_, q| !matches!(q, Query::Watch(..)));
        let mut seen = std::collections::HashSet::new();
        let mut expressions = Vec::new();
        for (expr, result) in &mut self.watches {
            *result = None;
            if seen.insert(expr.as_str()) {
                expressions.push(expr.clone());
            }
        }
        for expr in expressions {
            self.evaluate(&expr, "watch", Query::Watch(self.generation, expr.clone()));
        }
    }
}
impl App {
    pub(super) fn debug_edit(&mut self, i: Input, value: &str) {
        self.native_debug.field = TextField::default();
        if i == Input::Repl {
            self.native_debug.field.set_history(self.native_debug.history.clone());
        }
        self.native_debug.field.set_text(value);
        self.native_debug.field.select_all();
        self.native_debug.input = Some(i);
        self.set_focus(Focus::DebugInput);
    }
    pub(crate) fn submit_debug_input(&mut self) {
        let Some(input) = self.native_debug.input.clone() else {
            return;
        };
        let value = self.native_debug.field.text().trim().to_owned();
        if input != Input::Repl {
            self.set_focus(Focus::Editor);
        }
        let d = &mut self.native_debug;
        match input {
            Input::Repl if !value.is_empty() => {
                d.log(format!("> {value}"));
                d.history.push(value.clone());
                if d.history.len() > 100 {
                    d.history.remove(0);
                }
                d.field.remember();
                d.field.set_text("");
                if d.client.is_some() {
                    let is_codelldb = d
                        .config
                        .as_ref()
                        .is_some_and(|c| c.adapter_type == "codelldb");
                    let expr = if d.expression_mode || is_codelldb {
                        value.clone()
                    } else {
                        repl_expression(&value)
                    };
                    d.evaluate(
                        &expr,
                        if d.expression_mode { "watch" } else { "repl" },
                        Query::Repl,
                    );
                } else {
                    d.log(t!("debug-no-session"));
                }
            }
            Input::EditWatch(i) if !value.is_empty() && i < d.watches.len() => {
                d.watches[i] = (value, None);
                d.refresh_watches();
            }
            Input::Watch if !value.is_empty() => {
                d.watches.push((value, None));
                d.refresh_watches();
            }
            Input::Set(r, name) => d.request(
                "setVariable",
                Json::object([
                    ("variablesReference", number(r)),
                    ("name", text(&name)),
                    ("value", text(&value)),
                ]),
                Query::Set(d.generation, r),
            ),
            Input::Inspect(a) => self.inspect_submit(a, value),
            Input::Point(path, line, key) => self.edit_point(path, line, |bp| {
                let attr = match key {
                    0 => &mut bp.condition,
                    1 => &mut bp.hit_condition,
                    _ => &mut bp.log_message,
                };
                *attr = (!value.is_empty()).then_some(value);
            }),
            _ => {}
        }
        self.request_redraw();
    }
    fn edit_point(
        &mut self,
        path: PathBuf,
        line: usize,
        edit: impl FnOnce(&mut winc_editor::Breakpoint),
    ) {
        if let Some(mut points) = self.editor.breakpoints_for(&path).cloned()
            && let Some(mut bp) = points.remove(line)
        {
            edit(&mut bp);
            bp.verified = false;
            points.insert(bp);
            self.editor.set_breakpoints(path.clone(), points);
            self.native_sync_debug_breakpoints(&path);
        }
    }
    fn debug_move(&mut self, v: DebugView, p: Placement) {
        self.native_debug.layout.place(v, p);
        if let Some((dock, _, _)) = self.native_debug.layout.locate(v) {
            match dock {
                DebugDock::BottomPanel => self.show_debug_panel(),
                _ => self.show_debug_sidebar(dock == DebugDock::RightSidebar),
            }
        }
        self.remember_debug();
    }
    pub(in crate::app) fn debug_splitter_at(&self, x: f32, y: f32) -> Option<DebugDock> {
        if let Some((A::Splitter(dock, ..), ..)) = &self.native_debug.drag {
            return Some(*dock);
        }
        if self.native_debug.menu.is_some() {
            return None;
        }
        self.hits
            .native_debug
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .and_then(|(_, action)| match action {
                A::Splitter(dock, ..) => Some(*dock),
                _ => None,
            })
    }
    pub(crate) fn debug_drag(&mut self, release: bool) -> bool {
        let Some((action, x0, y0)) = self.native_debug.drag.clone() else {
            return false;
        };
        let (x, y) = self.mouse();
        if release {
            self.native_debug.drag = None;
        }
        match action {
            A::Splitter(d, i, start, span) => {
                let pos = if d == DebugDock::BottomPanel { x } else { y };
                self.native_debug.layout.resize(d, i, (pos - start) / span);
                if release {
                    self.remember_debug();
                }
            }
            A::Tab(v) if release && (x - x0).abs() + (y - y0).abs() > 5. => {
                let dest = self.hits.native_debug.iter().rev().find_map(|(r, a)| match a {
                    A::Tab(t) if r.contains(x, y) => Some(Placement::Merge(*t)),
                    A::Area(t) if r.contains(x, y) => self
                        .native_debug
                        .layout
                        .locate(*t)
                        .map(|(d, _, _)| Placement::Split(d)),
                    _ => None,
                });
                let w = self.layout.window;
                if let Some(p) = dest.or_else(|| {
                    if y > w.bottom() - 72. {
                        Some(Placement::Split(DebugDock::BottomPanel))
                    } else if x < w.x + 72. {
                        Some(Placement::Split(DebugDock::LeftSidebar))
                    } else if x > w.right() - 72. {
                        Some(Placement::Split(DebugDock::RightSidebar))
                    } else {
                        None
                    }
                }) {
                    self.debug_move(v, p);
                }
            }
            _ => {}
        }
        self.request_redraw();
        true
    }
    pub(crate) fn debug_menu_key(&mut self, key: winit::keyboard::NamedKey) -> bool {
        use winit::keyboard::NamedKey::*;
        let Some(menu) = &mut self.native_debug.menu else {
            return false;
        };
        let last = menu.items.len().saturating_sub(1);
        match key {
            ArrowDown | ArrowUp | Home | End | PageUp | PageDown => {
                let index = match key {
                    Home => 0,
                    End => last,
                    ArrowDown => menu.selected.map_or(menu.offset, |i| (i + 1).min(last)),
                    ArrowUp => menu
                        .selected
                        .map_or((menu.offset + menu.rows - 1).min(last), |i| {
                            i.saturating_sub(1)
                        }),
                    PageUp => menu
                        .selected
                        .unwrap_or(menu.offset)
                        .saturating_sub(menu.rows),
                    _ => (menu.selected.unwrap_or(menu.offset) + menu.rows).min(last),
                };
                menu.selected = Some(index);
                menu.offset = menu
                    .offset
                    .clamp((index + 1).saturating_sub(menu.rows), index);
            }
            Enter | Escape => {
                let action = menu
                    .items
                    .get(menu.selected.unwrap_or(menu.offset))
                    .map(|(_, a)| a.clone());
                self.hits.native_debug.truncate(menu.first_hit);
                self.native_debug.menu = None;
                if key == Enter
                    && let Some(action) = action
                {
                    self.debug_activate(action, false, self.mouse());
                }
            }
            _ => return false,
        }
        self.request_redraw();
        true
    }
    pub(crate) fn debug_wheel(&mut self, delta: f32) -> bool {
        if let Some(menu) = &mut self.native_debug.menu {
            menu.offset = menu
                .offset
                .saturating_add_signed(delta.round() as isize)
                .min(menu.items.len().saturating_sub(menu.rows));
            menu.selected = None;
            self.request_redraw();
            return true;
        }
        let (x, y) = self.mouse();
        let Some(v) = self.hits.native_debug.iter().rev().find_map(|(r, a)| match a {
            A::Area(v) if r.contains(x, y) => Some(*v),
            _ => None,
        }) else {
            return false;
        };
        let n = delta.round() as i32;
        match v {
            DebugView::Memory => self.inspect_action(inspect::Action::ScrollMemory(n)),
            DebugView::Modules => self.inspect_action(inspect::Action::ScrollModules(n)),
            _ => {
                let offset = self.native_debug.offsets.entry(v).or_default();
                *offset = offset.saturating_add_signed(if v == DebugView::Console {
                    -n as isize
                } else {
                    n as isize
                });
            }
        }
        self.request_redraw();
        true
    }
    pub(crate) fn debug_click(&mut self, right: bool) -> bool {
        let pos = self.mouse();
        let hit = self
            .hits
            .native_debug
            .iter()
            .rev()
            .find(|(r, _)| r.contains(pos.0, pos.1))
            .map(|(_, a)| a.clone());
        if let Some(menu) = self.native_debug.menu.take() {
            let inside = self
                .hits
                .native_debug
                .iter()
                .skip(menu.first_hit)
                .any(|(r, _)| r.contains(pos.0, pos.1));
            self.hits.native_debug.truncate(menu.first_hit);
            self.request_redraw();
            if !inside {
                return true;
            }
        }
        let hit = hit.or_else(|| {
            if !right {
                return None;
            }
            let line = self.breakpoint_at(pos.0, pos.1)?;
            let doc = self.editor.active()?;
            let path = doc.path.clone()?;
            if doc.breakpoints().get(line).is_none() {
                self.toggle_debug_breakpoint(line);
            }
            Some(A::Point(path, line, false))
        });
        let Some(action) = hit else { return false };
        if matches!(action, A::None) && self.focus == Focus::DebugInput {
            return true;
        }
        if self.focus == Focus::DebugInput {
            self.set_focus(Focus::Editor);
        }
        self.debug_activate(action, right, pos);
        true
    }
    pub(crate) fn debug_panel_key(&mut self, key: winit::keyboard::NamedKey) {
        use winit::keyboard::NamedKey::*;
        let d = &mut self.native_debug;
        let Some(view) = d.panel else {
            return;
        };
        match key {
            Escape => self.set_focus(Focus::Editor),
            ArrowDown | ArrowUp | Home | End => {
                let last = d.row_count.saturating_sub(1);
                d.cursor = match key {
                    Home => 0,
                    End => last,
                    ArrowDown => (d.cursor + 1).min(last),
                    _ => d.cursor.saturating_sub(1),
                };
                let offset = d.offsets.entry(view).or_default();
                *offset = (*offset).clamp(
                    d.cursor.saturating_sub(d.visible_rows.saturating_sub(1)),
                    d.cursor,
                );
            }
            ArrowLeft | ArrowRight => {
                if let Some(A::Expand(r) | A::Variable(_, _, _, r, _)) = d.current.as_ref() {
                    let r = *r;
                    if key == ArrowLeft {
                        d.variables.remove(&r);
                    } else if !d.variables.contains_key(&r) {
                        self.debug_variables(r);
                    }
                }
            }
            Enter | Space => {
                if let Some(mut a) = d.current.clone() {
                    if key == Space
                        && let A::Point(_, _, toggle) = &mut a
                    {
                        *toggle = true;
                    }
                    self.debug_activate(a, false, self.mouse());
                }
            }
            _ => return,
        }
        self.request_redraw();
    }
    fn debug_activate(&mut self, action: A, right: bool, pos: (f32, f32)) {
        let mut menu = vec![];
        match action {
            A::Cmd(cmd) => self.debug_command(cmd),
            A::Close => {
                self.close_aux_tab(AuxTab::NativeDebug);
                self.set_focus(Focus::Editor);
            }
            A::Tab(v) if right => {
                for d in DOCKS {
                    let label = match d {
                        DebugDock::LeftSidebar => t!("debug-split-left"),
                        DebugDock::RightSidebar => t!("debug-split-right"),
                        DebugDock::BottomPanel => t!("debug-split-bottom"),
                    };
                    menu.push((label.into(), A::Place(v, Placement::Split(d))));
                }
                for d in DOCKS {
                    for group in self.native_debug.layout.groups(d) {
                        if !group.tabs.contains(&v) {
                            let t = group.current();
                            menu.push((
                                t!("debug-merge", view = t.title()),
                                A::Place(v, Placement::Merge(t)),
                            ));
                        }
                    }
                }
                menu.push((t!("debug-hide").into(), A::Place(v, Placement::Hide)));
            }
            A::Tab(v) => {
                self.native_debug.layout.select(v);
                self.native_debug.panel = Some(v);
                self.native_debug.cursor = self.native_debug.offsets.get(&v).copied().unwrap_or_default();
                self.native_debug.current = None;
                self.set_focus(Focus::DebugPanel);
                if v == DebugView::Console {
                    self.debug_edit(Input::Repl, "");
                }
                self.native_debug.drag = Some((action, pos.0, pos.1));
                self.native_debug.refresh_inspect();
                self.remember_debug();
            }
            A::Splitter(..) => self.native_debug.drag = Some((action, pos.0, pos.1)),
            A::Place(v, p) => self.debug_move(v, p),
            A::LayoutMenu => {
                menu.push((t!("debug-reset-layout").into(), A::Layout(false)));
                menu.push((t!("debug-sidebar-layout").into(), A::Layout(true)));
                for &v in &self.native_debug.layout.hidden {
                    menu.push((
                        t!("debug-show", view = v.title()),
                        A::Place(v, Placement::Split(DebugDock::BottomPanel)),
                    ));
                }
            }
            A::Layout(side) => {
                self.native_debug.layout = if side {
                    DebugLayout::sidebar()
                } else {
                    DebugLayout::default()
                };
                self.show_debug_sidebar(false);
                self.remember_debug();
            }
            A::ClearConsole => {
                self.native_debug.console.clear();
                self.native_debug.offsets.remove(&DebugView::Console);
            }
            A::ChangeContext => self.native_debug.expression_mode = !self.native_debug.expression_mode,
            A::Configs => self.list_debug_configs(),
            A::Config(i) => {
                self.native_debug.selected = i;
                if matches!(self.native_debug.phase, Phase::Running | Phase::Paused) {
                    self.native_debug.stop(true);
                } else if let Some(config) = self.native_debug.configs.get(i) {
                    self.native_debug.select_watches(&config.name.clone());
                }
            }
            A::Threads => {
                for t in &self.native_debug.threads {
                    if let Some(i) = id(t, "id") {
                        menu.push((format!("{i}  {}", string(t, "name")), A::Thread(i)));
                    }
                }
            }
            A::Thread(t) => self.native_debug_thread(t),
            A::Frame(i) => self.native_debug_frame(i),
            A::Variable(parent, name, value, r, memory) if right => {
                if !memory.is_empty() {
                    menu.push((
                        t!("debug-view-memory").into(),
                        A::Inspect(inspect::Action::ViewMemory(memory)),
                    ));
                }
                if self.native_debug.supports("supportsSetVariable") {
                    menu.push((
                        t!(
                            "debug-edit-variable",
                            name = name.as_str(),
                            value = value.as_str()
                        ),
                        A::Input(Input::Set(parent, name)),
                    ));
                }
                let _ = r;
            }
            A::Expand(r) | A::Variable(_, _, _, r, _) if r > 0 => {
                if self.native_debug.variables.remove(&r).is_none() {
                    self.debug_variables(r);
                }
            }
            A::Watch(i) => {
                if let Some((name, result)) = self.native_debug.watches.get(i) {
                    let r = result
                        .as_ref()
                        .and_then(|v| id(v, "variablesReference"))
                        .unwrap_or(0);
                    if right || r == 0 {
                        self.debug_edit(Input::EditWatch(i), &name.clone());
                    } else if self.native_debug.variables.remove(&r).is_none() {
                        self.debug_variables(r);
                    }
                }
            }
            A::RemoveWatch(i) => {
                if i < self.native_debug.watches.len() {
                    self.native_debug.watches.remove(i);
                }
            }
            A::Input(i) => {
                let mut value = String::new();
                if let Input::Point(ref path, line, k) = i
                    && let Some(bp) = self.editor.breakpoints_for(path).and_then(|p| p.get(line))
                {
                    value = [&bp.condition, &bp.hit_condition, &bp.log_message][k]
                        .clone()
                        .unwrap_or_default();
                }
                if matches!(i, Input::Point(..)) {
                    self.native_debug.point_anchor = pos;
                }
                self.debug_edit(i, &value);
            }
            A::Inspect(a) => {
                if let Some(value) = self.native_debug.inspect.input(&a) {
                    self.debug_edit(Input::Inspect(a), &value);
                } else {
                    self.inspect_action(a);
                }
            }
            A::DeletePoint(path, line) => {
                if let Some(mut points) = self.editor.breakpoints_for(&path).cloned() {
                    points.remove(line);
                    self.editor.set_breakpoints(path.clone(), points);
                    self.native_sync_debug_breakpoints(&path);
                }
            }
            A::EnablePoint(path, line) => {
                self.edit_point(path, line, |bp| bp.enabled = !bp.enabled)
            }
            A::Point(path, line, _) if right => {
                let enabled = self
                    .editor
                    .breakpoints_for(&path)
                    .and_then(|p| p.get(line))
                    .is_some_and(|bp| bp.enabled);
                menu.push((
                    if enabled {
                        t!("debug-disable-point")
                    } else {
                        t!("debug-enable-point")
                    }
                    .into(),
                    A::EnablePoint(path.clone(), line),
                ));
                menu.push((
                    t!("debug-delete-point").into(),
                    A::DeletePoint(path.clone(), line),
                ));
                for (k, label) in Input::point_labels().into_iter().enumerate() {
                    menu.push((label.into(), A::Input(Input::Point(path.clone(), line, k))));
                }
            }
            A::Point(path, line, true) => {
                self.edit_point(path, line, |bp| bp.enabled = !bp.enabled)
            }
            A::Point(path, line, false) => {
                self.open_path_then(&path, move |app| app.jump_to(line, 0, 0))
            }
            A::Filter(i) => {
                if let Some(f) = self.native_debug.filters.get_mut(i) {
                    f.2 = !f.2;
                    self.native_debug.exceptions();
                }
            }
            A::All(clear) => {
                let points = self.editor.all_breakpoints();
                let enabled = !points.values().any(|p| p.iter().any(|b| b.enabled));
                for (p, mut set) in points {
                    if clear {
                        set = Default::default();
                    } else {
                        for mut point in set.clone().iter().cloned() {
                            point.enabled = enabled;
                            point.verified = false;
                            set.insert(point);
                        }
                    }
                    self.editor.set_breakpoints(p.clone(), set);
                    self.native_sync_debug_breakpoints(&p);
                }
            }
            A::Terminal => self.focus_debug_terminal(),
            _ => {}
        }
        if !menu.is_empty() {
            self.native_debug.menu = Some(DebugMenu::new(pos, menu));
        }
        self.request_redraw();
    }
}

/// In `lldb-dap` REPL mode, bare LLDB commands like `break lib.rs:101` or `bt`
/// are otherwise parsed as target expressions, which can stall DIA PDB loading
/// on large binaries. Prefix unambiguous LLDB commands with `` ` `` while
/// leaving variable names and expressions untouched.
fn repl_expression(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.starts_with('`') {
        return trimmed.to_owned();
    }
    let (head, rest) = match trimmed.find(char::is_whitespace) {
        Some(i) => (&trimmed[..i], trimmed[i..].trim_start()),
        None => (trimmed, ""),
    };
    let standalone = matches!(head, "bt" | "backtrace" | "disassemble" | "help");
    let with_args = !rest.is_empty()
        && !rest.starts_with([
            '=', '+', '-', '*', '/', '.', '[', '(', ',', ';', '?', ':', '&', '|', '^', '<', '>', '!',
        ])
        && matches!(
            head,
            "break"
                | "br"
                | "breakpoint"
                | "bt"
                | "backtrace"
                | "frame"
                | "thread"
                | "register"
                | "target"
                | "process"
                | "memory"
                | "disassemble"
                | "dis"
                | "image"
                | "settings"
                | "watchpoint"
                | "expr"
                | "expression"
                | "type"
                | "command"
                | "script"
                | "help"
                | "p"
                | "po"
                | "print"
        );
    if standalone || with_args {
        format!("`{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::repl_expression;

    #[test]
    fn repl_prefixes_lldb_commands_without_hijacking_expressions() {
        assert_eq!(repl_expression("break lib.rs:101"), "`break lib.rs:101");
        assert_eq!(repl_expression("bt"), "`bt");
        assert_eq!(repl_expression("`bt"), "`bt");
        assert_eq!(repl_expression("frame variable"), "`frame variable");
        assert_eq!(repl_expression("p counter"), "`p counter");
        assert_eq!(repl_expression("counter"), "counter");
        assert_eq!(repl_expression("frame"), "frame");
        assert_eq!(repl_expression("p + 1"), "p + 1");
        assert_eq!(repl_expression("p == 0"), "p == 0");
    }
}
