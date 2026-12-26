//! Manual scopes and consent for model-assisted knowledge curation.
//! Source discovery and model calls belong to the background worker.
use super::*;
use chrono::{NaiveTime, Timelike};
use winc_knowledge::{SmartScope, SmartSettings, smart::DEFAULT_PROMPT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmartAction {
    Run,
    Menu,
    Project,
    Selected,
    Full,
    Stop,
    History,
    Audit,
    Settings,
    General,
    Model,
    Prompt,
    Clock,
    Schedule,
    Cadence(SmartCadence),
    Native,
    Source(usize),
    Path(usize),
    Authorize,
    ProjectAccess(Id),
    Unbound,
}

impl SmartAction {
    pub(crate) const SOURCES: [&'static str; 5] =
        ["Codex", "Zed", "VS Code", "Claude Code", "ChatGPT 导出"];
    const MENU: [Self; 6] = [
        Self::Run,
        Self::Project,
        Self::Selected,
        Self::Full,
        Self::History,
        Self::Settings,
    ];
}

fn parse_minute(s: &str) -> Result<u16, String> {
    let t =
        NaiveTime::parse_from_str(s.trim(), "%H:%M").map_err(|_| "请输入本机时间，格式为 HH:MM")?;
    Ok((t.hour() * 60 + t.minute()) as u16)
}

fn scope_summary(c: &SmartSettings, data: &State) -> Result<String, String> {
    // Check the proposed grant even when the current configuration is a draft.
    let mut proposed = c.clone();
    proposed.enabled = true;
    proposed.check(data)?;
    let projects = c
        .projects
        .iter()
        .map(|&id| {
            format!(
                "{} (#{id})",
                data.project(id).map_or("未归类", |p| p.name.as_str())
            )
        })
        .collect::<Vec<_>>();
    let mut sources = Vec::new();
    if c.native {
        sources.push("Winc 工作日志、本地会话和本人提交".to_owned());
    }
    for (i, &label) in SmartAction::SOURCES.iter().enumerate() {
        if !c.sources[i] {
            continue;
        }
        let path = c.source_paths[i].trim();
        sources.push(format!(
            "{label}　{}",
            if path.is_empty() {
                "自动发现"
            } else {
                path
            }
        ));
    }
    let unbound = data
        .project(c.unbound_project)
        .map_or("跳过", |p| p.name.as_str());
    let key = if c.key_env.is_empty() {
        "无"
    } else {
        &c.key_env
    };
    Ok(format!(
        "模型　{}\n接口　{}\n密钥变量名　{key}\n授权项目　{}\n无工作区路径的资料　{unbound}\n\n允许读取的来源\n{}\n\n发送内容包括所选来源中的工作记录、会话内容、整理提示词和同项目内符合条件的知识文章。",
        c.model,
        c.endpoint,
        projects.join("、"),
        sources.join("\n")
    ))
}

impl App {
    fn smart_current_project(&self) -> Id {
        let k = &self.knowledge;
        if k.project != 0 {
            return k.project;
        }
        self.editor
            .root()
            .filter(|path| !winc_backend::is_remote(path))
            .map_or(0, |path| k.data.project_for(path))
    }

    fn smart_menu(&mut self, projects: bool) {
        let k = &self.knowledge;
        let choices = if projects {
            let mut names = vec!["跳过无工作区路径的资料".into()];
            let mut ids = vec![0];
            for p in &k.data.projects {
                if p.id != 0 && k.smart.config.projects.contains(&p.id) {
                    names.push(p.name.clone());
                    ids.push(p.id);
                }
            }
            ui::Choices {
                title: "无路径资料归属".into(),
                options: names,
                cursor: ids
                    .iter()
                    .position(|&p| p == k.smart.config.unbound_project)
                    .unwrap_or(0),
                projects: Some(ids),
            }
        } else {
            let project = k
                .data
                .project(self.smart_current_project())
                .map_or("未选择", |p| &p.name);
            ui::Choices {
                title: "智能整理".into(),
                options: vec![
                    "增量整理　仅处理新增和变化".into(),
                    format!("当前项目　{project}"),
                    format!("选中会话　已选 {} 项", k.selected.len()),
                    "全部授权内容".into(),
                    "整理历史".into(),
                    "智能整理设置".into(),
                ],
                cursor: 0,
                projects: None,
            }
        };
        self.knowledge.choices = Some(choices);
        self.knowledge.hits.clear();
    }

    pub(super) fn k_smart_choose(&mut self, index: usize) -> Result<(), String> {
        let menu = self.knowledge.choices.take().ok_or("选项已关闭")?;
        self.knowledge.hits.clear();
        if let Some(ids) = menu.projects {
            let project = *ids.get(index).ok_or("项目选项已变化")?;
            let mut c = self.knowledge.smart.config.clone();
            if project != 0
                && (!c.projects.contains(&project)
                    || self.knowledge.data.project(project).is_none())
            {
                return Err("请选择仍在授权范围内的项目".into());
            }
            if c.unbound_project != project {
                c.unbound_project = project;
                self.smart_save_scope(c)?;
            }
            return Ok(());
        }
        let action = SmartAction::MENU.get(index).ok_or("选项已变化")?;
        self.smart_ui(*action)
    }

    // Changing the recipient or the data boundary always invalidates consent.
    // A saved draft must never turn on a previously scheduled model call.
    fn smart_save_scope(&mut self, mut c: SmartSettings) -> Result<(), String> {
        let was_enabled = c.enabled;
        c.enabled = false;
        c.scheduled = false;
        self.save_smart(c)?;
        if was_enabled {
            self.k_message("设置已改变。已暂停发送和定时整理，请核对后重新授权。");
        }
        Ok(())
    }

    fn smart_form(&mut self, f: Form) {
        self.knowledge.smart.settings_scroll = self.knowledge.scroll[1];
        self.k_form(f);
    }

    pub(super) fn smart_ui(&mut self, a: SmartAction) -> Result<(), String> {
        use SmartAction as S;
        let k = &self.knowledge;
        let mut c = k.smart.config.clone();
        let action = Action::Smart(a);
        match a {
            S::Menu => self.smart_menu(false),
            S::Stop => self.stop_smart(),
            S::Settings | S::General => {
                self.knowledge.smart.settings_open = a == S::Settings;
                self.k_page(Page::Settings);
            }
            S::History => {
                self.knowledge.browse = 5;
                self.knowledge.tag.clear();
                self.knowledge.query.clear();
                self.k_page(Page::Library);
            }
            S::Audit => {
                self.knowledge.project = 0;
                self.knowledge.candidate = 0;
                self.knowledge.browse = 0;
                self.k_page(Page::Audit);
            }
            S::Run | S::Project | S::Selected | S::Full => {
                if k.smart.running {
                    return Err("智能整理正在进行中，可在知识库查看进度".into());
                }
                if !c.enabled || c.check(&k.data).is_err() {
                    self.smart_ui(S::Settings)?;
                    if c.endpoint.is_empty() || c.model.is_empty() {
                        self.smart_ui(S::Model)?;
                    } else {
                        self.k_message("请先选择来源和项目，核对后开启模型授权。");
                    }
                    return Ok(());
                }
                let scope = match a {
                    S::Run => SmartScope::Incremental,
                    S::Project => {
                        let id = self.smart_current_project();
                        if id == 0 {
                            return Err("请先在知识库选择项目，或关联当前工作区".into());
                        }
                        if !c.projects.contains(&id) {
                            return Err("当前项目尚未授权，请先在智能整理设置中选择该项目".into());
                        }
                        SmartScope::Project(id)
                    }
                    S::Selected => {
                        if k.selected.is_empty() {
                            return Err("请先在工作日志中多选会话，再选择此项".into());
                        }
                        SmartScope::Selected(k.selected.clone())
                    }
                    S::Full => SmartScope::Full,
                    _ => unreachable!(),
                };
                self.start_smart(scope)?;
            }
            S::Model => {
                let mut f = Form::new(
                    action,
                    "配置整理模型",
                    &[
                        ("接口地址", &c.endpoint),
                        ("模型名称", &c.model),
                        ("密钥变量名", &c.key_env),
                    ],
                    None,
                );
                f.hint = "填写兼容 OpenAI 的完整 chat/completions 地址。仅支持 HTTPS 或本机回环 HTTP。密钥变量名可留空，勿粘贴密钥。保存后还需选择来源、项目并授权。".into();
                self.smart_form(f);
            }
            S::Prompt => {
                let prompt = if c.prompt.is_empty() {
                    DEFAULT_PROMPT
                } else {
                    &c.prompt
                };
                let mut f = Form::new(action, "编辑整理提示词", &[("", prompt)], Some(0));
                f.hint = "清空并保存可恢复内置提示词。请勿写入密钥、账号或敏感资料。".into();
                self.smart_form(f);
            }
            S::Path(i) => {
                let name = S::SOURCES.get(i).ok_or("没有该来源")?;
                let mut f = Form::new(
                    action,
                    format!("{name} 来源路径"),
                    &[(
                        if i == 4 {
                            "导出文件"
                        } else {
                            "来源路径"
                        },
                        &c.source_paths[i],
                    )],
                    None,
                );
                f.hint = match i {
                    0 => "填写包含 state_5.sqlite 和 thread_history_1.sqlite 的 Codex 目录。留空自动发现。",
                    1 => "填写 Zed 应用根目录、含 threads 与 db 的数据目录或单个 threads.db 文件。留空自动发现。",
                    2 => "填写 User、workspaceStorage 或 chatSessions 目录，也可填写单个 JSON 或 JSONL 文件路径。留空自动发现。",
                    3 => "填写 .claude、projects 或单个项目目录，也可填写一个 JSONL 文件路径。留空自动发现。",
                    4 => "指定本机导出的 conversations.json 文件。发送前需明确选择无工作区路径资料的归属项目。",
                    _ => "填写本机来源的根目录，留空自动发现。",
                }.into();
                self.smart_form(f);
            }
            S::Clock => {
                let time = format!("{:02}:{:02}", c.minute / 60, c.minute % 60);
                let mut f = Form::new(action, "定时增量整理", &[("本机时间", &time)], None);
                f.hint = "使用 24 小时制，例如 17:30。保存时间不会自动开启定时整理。".into();
                self.smart_form(f);
            }
            S::Cadence(v) => {
                if c.cadence != v {
                    c.cadence = v;
                    self.save_smart(c)?;
                }
            }
            S::Schedule => {
                if !c.scheduled && !c.enabled {
                    return Err("先核对来源和项目，并授权发送到模型".into());
                }
                c.scheduled = !c.scheduled;
                self.save_smart(c)?;
            }
            S::Native => {
                c.native = !c.native;
                self.smart_save_scope(c)?;
            }
            S::Source(i) => {
                let enabled = c.sources.get_mut(i).ok_or("没有该来源")?;
                *enabled = !*enabled;
                self.smart_save_scope(c)?;
            }
            S::ProjectAccess(id) => {
                if id == 0 || k.data.project(id).is_none() {
                    return Err("请选择已有项目".into());
                }
                if c.projects.contains(&id) {
                    c.projects.retain(|&p| p != id);
                    if c.unbound_project == id {
                        c.unbound_project = 0;
                    }
                } else {
                    c.projects.push(id);
                }
                self.smart_save_scope(c)?;
            }
            S::Unbound => self.smart_menu(true),
            S::Authorize if c.enabled => {
                c.enabled = false;
                c.scheduled = false;
                self.save_smart(c)?;
                self.k_message("已关闭模型授权和定时整理");
            }
            S::Authorize => {
                let summary = scope_summary(&c, &k.data)?;
                let mut f = Form::new(
                    action,
                    "确认允许向模型发送资料",
                    &[("核对范围", &summary)],
                    Some(0),
                );
                f.fields[0].set_caret(0, false);
                f.hint = "确认具备处理权限后再授权。手动或定时整理将向此接口发送记录和同项目的知识文章。若要调整范围，请取消并修改设置。".into();
                f.submit = "允许发送".into();
                self.smart_form(f);
            }
        }
        Ok(())
    }

    pub(super) fn smart_submit(&mut self, f: &Form) -> Result<(), String> {
        use SmartAction as S;
        let Action::Smart(a) = &f.action else {
            return Err("未知整理设置".into());
        };
        let mut c = self.knowledge.smart.config.clone();
        match *a {
            S::Model => {
                let before = (&c.endpoint, &c.model, &c.key_env);
                let fields = (f.text(0).trim(), f.text(1).trim(), f.text(2).trim());
                if before.0 == fields.0 && before.1 == fields.1 && before.2 == fields.2 {
                    return Ok(());
                }
                c.endpoint = fields.0.into();
                c.model = fields.1.into();
                c.key_env = fields.2.into();
                if c.endpoint.is_empty() || c.model.is_empty() {
                    return Err("请填写模型接口和模型名称".into());
                }
                self.smart_save_scope(c)?;
            }
            S::Path(i) => {
                let value = f.text(0).trim().trim_matches('"');
                if !value.is_empty() && !std::path::Path::new(value).is_absolute() {
                    return Err("请填写本机绝对路径".into());
                }
                let path = c.source_paths.get_mut(i).ok_or("没有该来源")?;
                if path.as_str() == value {
                    return Ok(());
                }
                *path = value.into();
                self.smart_save_scope(c)?;
            }
            S::Prompt => {
                let value = f.text(0).trim();
                c.prompt = if value == DEFAULT_PROMPT.trim() {
                    String::new()
                } else {
                    value.into()
                };
                self.save_smart(c)?;
            }
            S::Clock => {
                c.minute = parse_minute(f.text(0))?;
                self.save_smart(c)?;
            }
            S::Authorize => {
                if scope_summary(&c, &self.knowledge.data)? != f.text(0) {
                    return Err("授权范围已变化，请取消并重新核对".into());
                }
                c.enabled = true;
                self.save_smart(c)?;
                self.k_message("授权已保存，可点击智能整理开始增量任务。");
            }
            _ => return Err("未知整理表单".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SmartAction as S;

    #[test]
    fn clock_rounds_to_a_valid_local_minute() {
        assert_eq!(parse_minute("00:00"), Ok(0));
        assert_eq!(parse_minute(" 23:59 "), Ok(1439));
        assert!(parse_minute("24:00").is_err());
        assert!(parse_minute("15:60").is_err());
    }

    #[test]
    fn menu_and_consent_do_not_start_a_job() -> Result<(), String> {
        // Use the temporary store. The test never invokes the model or opens a source.
        let mut app = App::for_test(
            winc_editor::Editor::default(),
            winc_config::Config::default(),
        );
        app.k_dispatch(Action::Smart(S::Menu))?;
        assert_eq!(
            app.knowledge.choices.as_ref().unwrap().options.len(),
            S::MENU.len()
        );
        app.k_dispatch(Action::Choose(0))?;
        assert_eq!(app.knowledge.page, Some(Page::Settings));
        assert!(app.knowledge.smart.settings_open);
        let form = app.knowledge.form.as_mut().unwrap();
        assert_eq!(form.action, Action::Smart(S::Model));
        form.fields[0].set_text("https://example.invalid/v1/chat/completions");
        form.fields[1].set_text("test");
        app.k_dispatch(Action::Submit)?;
        assert!(app.k_dispatch(Action::Smart(S::Authorize)).is_err());
        let id = app.k_change(|s| s.add_project("示例项目", WorkKind::Personal))?;
        app.k_dispatch(Action::Smart(S::ProjectAccess(id)))?;
        app.k_dispatch(Action::Smart(S::Authorize))?;
        assert!(!app.knowledge.smart.config.enabled);
        assert!(
            app.knowledge
                .form
                .as_ref()
                .unwrap()
                .text(0)
                .contains("示例项目")
        );
        app.k_dispatch(Action::Cancel)?;
        assert!(app.k_dispatch(Action::Smart(S::Schedule)).is_err());
        app.k_dispatch(Action::Smart(S::Authorize))?;
        app.k_dispatch(Action::Submit)?;
        assert!(app.knowledge.smart.config.enabled);
        app.k_dispatch(Action::Smart(S::Schedule))?;
        assert!(app.knowledge.smart.config.scheduled);
        app.k_dispatch(Action::Smart(S::Source(0)))?;
        assert!(!app.knowledge.smart.config.scheduled);
        assert!(!app.knowledge.smart.config.enabled);
        app.k_dispatch(Action::Smart(S::Unbound))?;
        app.k_dispatch(Action::Choose(1))?;
        assert_eq!(app.knowledge.smart.config.unbound_project, id);
        app.k_dispatch(Action::Smart(S::ProjectAccess(id)))?;
        assert_eq!(app.knowledge.smart.config.unbound_project, 0);
        app.k_dispatch(Action::Smart(S::Menu))?;
        app.k_dispatch(Action::Choose(4))?;
        assert_eq!(app.knowledge.page, Some(Page::Library));
        assert_eq!(app.knowledge.browse, 5);
        app.k_dispatch(Action::Smart(S::Audit))?;
        assert_eq!(app.knowledge.page, Some(Page::Audit));
        assert!(!app.knowledge.smart.running);
        Ok(())
    }
}
