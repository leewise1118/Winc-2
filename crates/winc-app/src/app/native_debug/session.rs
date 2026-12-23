use super::*;

impl App {
    pub(crate) fn native_sync_debug_breakpoints(&mut self, path: &Path) {
        self.remember_debug();
        let d = &mut self.native_debug;
        if !d.configured {
            return;
        }
        d.breakpoint_ids.retain(|_, (file, _)| file != path);
        let points = self.editor.all_breakpoints();
        let mut lines = vec![];
        let mut items = vec![];
        if let Some(set) = points.get(path) {
            for bp in set.iter().filter(|bp| bp.enabled) {
                lines.push(bp.line);
                let mut fields = vec![("line", number(bp.line as i64 + 1))];
                for (k, v) in [
                    ("condition", &bp.condition),
                    ("hitCondition", &bp.hit_condition),
                    ("logMessage", &bp.log_message),
                ] {
                    if let Some(v) = v {
                        fields.push((k, text(v)));
                    }
                }
                items.push(Json::object(fields));
            }
        }
        d.pending
            .retain(|_, q| !matches!(q,Query::Points(p,_) if p==path));
        let Some(native) = winc_editor::shell::LspPlace::of(&d.root).debug_native_path(path) else {
            return;
        };
        let source = Json::object([("path", text(&native))]);
        d.request(
            "setBreakpoints",
            Json::object([("source", source), ("breakpoints", Json::Array(items))]),
            Query::Points(path.to_owned(), lines),
        );
    }
    fn configure_debug(&mut self) {
        if self.native_debug.configured {
            return;
        }
        self.native_debug.configured = true;
        for path in self.editor.all_breakpoints().keys() {
            self.native_sync_debug_breakpoints(path);
        }
        let d = &mut self.native_debug;
        d.exceptions();
        if d.supports("supportsConfigurationDoneRequest") {
            d.request(
                "configurationDone",
                Json::object([] as [(&str, Json); 0]),
                Query::Configure,
            );
        }
    }
    pub(crate) fn native_debug_thread(&mut self, thread: i64) {
        let d = &mut self.native_debug;
        if d.phase != Phase::Paused {
            return;
        }
        d.invalidate();
        d.thread = Some(thread);
        d.request(
            "stackTrace",
            Json::object([("threadId", number(thread))]),
            Query::Frames(d.generation),
        );
    }
    pub(crate) fn native_debug_frame(&mut self, index: usize) {
        let d = &mut self.native_debug;
        let Some(frame) = d.frames.get(index) else {
            return;
        };
        let Some(fid) = id(frame, "id") else { return };
        d.generation += 1;
        d.frame = Some(fid);
        d.hover = Default::default();
        d.variables.clear();
        d.scopes.clear();
        d.execution = None;
        if let Some(source) = frame.get("source") {
            let path = string(source, "path");
            if let Some(local) = winc_editor::shell::LspPlace::of(&d.root).debug_local_path(path)
                && let Some(line) = id(frame, "line").filter(|l| *l > 0)
            {
                d.execution = Some((local, line as usize - 1, index == 0));
            }
        }
        d.refresh_inspect();
        d.refresh_watches();
        d.request(
            "scopes",
            Json::object([("frameId", number(fid))]),
            Query::Scopes(d.generation),
        );
        if let Some((path, line, _)) = d.execution.clone() {
            let generation = d.generation;
            self.open_path_then(&path, move |app| {
                if app.native_debug.generation == generation {
                    app.jump_to(line, 0, 0)
                }
            });
        }
    }
    pub(crate) fn debug_variables(&mut self, r: i64) {
        let d = &mut self.native_debug;
        if r > 0 && d.phase == Phase::Paused {
            d.request(
                "variables",
                Json::object([("variablesReference", number(r))]),
                Query::Variables(d.generation, r),
            );
        }
    }
    pub(crate) fn poll_dap(&mut self) {
        self.poll_debug_process();
        self.poll_debug_launch();
        self.poll_debug_mcp();
        self.request_redraw();
        let Some(c) = &self.native_debug.client else { return };
        for msg in c.drain() {
            match msg {
                Message::Response {
                    request_seq,
                    command,
                    result,
                } => {
                    let Some(query) = self.native_debug.pending.remove(&request_seq) else {
                        continue;
                    };
                    match result {
                        Ok(body) => self.debug_response(query, &command, body),
                        Err(error) => {
                            if error.contains("timed out")
                                && self.native_debug.supports("supportsCancelRequest")
                            {
                                self.native_debug.request(
                                    "cancel",
                                    Json::object([("requestId", number(request_seq as i64))]),
                                    Query::Other,
                                );
                            }
                            if matches!(query, Query::Hover(..)) {
                                continue;
                            }
                            if let Query::Inspect(req) = query {
                                self.native_debug.inspect_error(req, &error);
                                continue;
                            }
                            if let Query::McpEval(eval_id) = query {
                                self.finish_mcp_eval(eval_id, Err(error));
                                continue;
                            }
                            self.native_debug.log(format!("{command}: {error}"));
                            if matches!(query, Query::Init | Query::Launch | Query::Configure) {
                                self.native_debug.stop(false);
                            }
                        }
                    }
                }
                Message::Event { event, body } => self.native_debug_event(&event, body),
                Message::Stderr(s) => self.native_debug.output("stderr", &s),
                Message::Closed(s) => {
                    let d = &mut self.native_debug;
                    d.log(s);
                    d.invalidate();
                    d.threads.clear();
                    d.thread = None;
                    d.pending.clear();
                    d.breakpoint_ids.clear();
                    d.inspect = Default::default();
                    d.capabilities = None;
                    d.filters.clear();
                    for (path, mut points) in self.editor.all_breakpoints() {
                        let verified: Vec<_> = points
                            .iter()
                            .filter(|bp| bp.verified)
                            .map(|bp| bp.line)
                            .collect();
                        if verified.is_empty() {
                            continue;
                        }
                        for line in verified {
                            if let Some(mut bp) = points.remove(line) {
                                bp.verified = false;
                                points.insert(bp);
                            }
                        }
                        self.editor.set_breakpoints(path, points);
                    }
                    d.client = None;
                    d.phase = Phase::Idle;
                    d.configured = false;
                    d.session_id += 1;
                    let restart = std::mem::take(&mut d.restart);
                    self.stop_debug_terminal();
                    if restart {
                        self.start_debug();
                    }
                    break;
                }
                Message::Request {
                    seq,
                    command,
                    arguments,
                } if command == "runInTerminal"
                    && self.native_debug.allows_terminal()
                    && self
                        .native_debug
                        .pending
                        .values()
                        .any(|q| matches!(q, Query::Launch))
                    && self.native_debug.phase != Phase::Stopping =>
                {
                    self.native_debug_terminal(seq, arguments)
                }
                Message::Request { seq, command, .. } => {
                    if let Some(c) = &self.native_debug.client {
                        c.respond(
                            seq,
                            &command,
                            Err(format!("Unsupported request: {command}")),
                        );
                    }
                }
            }
        }
        self.check_mcp_waiters();
    }
    fn native_debug_event(&mut self, event: &str, body: Json) {
        let d = &mut self.native_debug;
        if d.phase == Phase::Stopping && event != "output" {
            return;
        }
        match event {
            "breakpoint" => {
                let Some(bp) = body.get("breakpoint") else {
                    return;
                };
                let Some(key) = id(bp, "id") else { return };
                let removed = string(&body, "reason") == "removed";
                let Some((path, line)) = d.breakpoint_ids.get(&key).cloned() else {
                    return;
                };
                if removed {
                    d.breakpoint_ids.remove(&key);
                }
                if let Some(mut points) = self.editor.breakpoints_for(&path).cloned()
                    && let Some(mut point) = points.remove(line)
                {
                    point.verified = !removed && point.enabled && yes(bp, "verified");
                    points.insert(point);
                    self.editor.set_breakpoints(path, points);
                }
            }
            "memory" => d.memory_changed(&body),
            "module" => d.inspect_module(&body),
            "initialized" => self.configure_debug(),
            "output" => d.output(string(&body, "category"), string(&body, "output")),
            "stopped" => {
                d.invalidate();
                d.phase = Phase::Paused;
                d.thread = id(&body, "threadId");
                let reason = string(&body, "reason");
                let details = [string(&body, "description"), string(&body, "text")]
                    .into_iter()
                    .find(|s| !s.is_empty() && *s != reason);
                let label = winc_i18n::t!("debug-phase-paused");
                d.log(match details {
                    Some(detail) => format!("{label}: {reason} ({detail})"),
                    None => format!("{label}: {reason}"),
                });
                d.request(
                    "threads",
                    Json::object([] as [(&str, Json); 0]),
                    Query::Threads(d.generation),
                );
            }
            "continued" => d.resumed(),
            "exited" | "terminated" => d.stop(false),
            _ => {}
        }
    }
    fn debug_response(&mut self, q: Query, command: &str, body: Json) {
        let d = &mut self.native_debug;
        if d.phase == Phase::Stopping {
            return;
        }
        match q {
            Query::Hover(g, expr) if g == d.generation => d.hover_result(expr, body),
            Query::Inspect(req) => d.inspect_response(req, body),
            Query::Repl => d.output("result", string(&body, "result")),
            Query::McpEval(eval_id) => {
                let value = string(&body, "result").to_owned();
                self.finish_mcp_eval(eval_id, Ok(format!("Result: {value}")));
            }
            Query::Watch(g, expr) if g == d.generation => {
                for (_, result) in d.watches.iter_mut().filter(|v| v.0 == expr) {
                    *result = Some(body.clone());
                }
            }
            Query::Set(g, r) if g == d.generation => {
                d.refresh_watches();
                self.debug_variables(r);
            }
            Query::Init => {
                d.filters = array(&body, "exceptionBreakpointFilters")
                    .iter()
                    .map(|v| {
                        (
                            string(v, "filter").into(),
                            string(v, "label").into(),
                            yes(v, "default"),
                        )
                    })
                    .collect();
                d.capabilities = Some(body);
                #[cfg(windows)]
                if d.allows_terminal() {
                    self.launch_windows_terminal();
                    return;
                }
                if let Some(config) = &d.config {
                    d.request(config.request.as_str(), config.arguments(), Query::Launch);
                }
            }
            #[cfg(windows)]
            Query::Configure if d.allows_terminal() => self.resume_held_terminal(),
            Query::Launch if d.phase == Phase::Launching => {
                d.phase = Phase::Running;
                d.refresh_inspect();
                d.request(
                    "threads",
                    Json::object([] as [(&str, Json); 0]),
                    Query::Threads(d.generation),
                );
            }
            Query::Control(g) if g == d.generation && command != "pause" => d.resumed(),
            Query::Threads(g) if g == d.generation => {
                d.threads = array(&body, "threads").to_vec();
                d.thread = d.thread.or_else(|| id(d.threads.first()?, "id"));
                if let Some(t) = d.thread
                    && d.phase == Phase::Paused
                {
                    self.native_debug_thread(t);
                }
            }
            Query::Frames(g) if g == d.generation => {
                d.frames = array(&body, "stackFrames").to_vec();
                self.native_debug_frame(0);
            }
            Query::Scopes(g) if g == d.generation => {
                d.scopes = array(&body, "scopes").to_vec();
                if let Some(scope) = d
                    .scopes
                    .iter()
                    .find(|s| {
                        string(s, "presentationHint") == "locals"
                            || matches!(string(s, "name"), "Locals" | "Local")
                    })
                    .or_else(|| d.scopes.iter().find(|s| !yes(s, "expensive")))
                    && let Some(r) = id(scope, "variablesReference")
                {
                    self.debug_variables(r);
                }
            }
            Query::Variables(g, r) if g == d.generation => {
                d.variables.insert(r, array(&body, "variables").to_vec());
            }
            Query::Points(path, lines) => {
                if let Some(mut points) = self.editor.all_breakpoints().remove(&path) {
                    for (line, item) in lines.into_iter().zip(array(&body, "breakpoints")) {
                        if let Some(mut point) = points.remove(line) {
                            if let Some(key) = id(item, "id") {
                                d.breakpoint_ids.insert(key, (path.clone(), line));
                            }
                            point.verified = yes(item, "verified");
                            points.insert(point);
                        }
                    }
                    self.editor.set_breakpoints(path, points);
                }
            }
            _ => {}
        }
    }
}
