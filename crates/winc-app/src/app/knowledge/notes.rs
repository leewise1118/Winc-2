//! A note can be captured before a workspace or model has been configured.
use super::*;

fn draft(form: &Form) -> Draft {
    Draft {
        text: form.text(0).to_owned(),
        day: form.text(1).to_owned(),
        time: form.text(2).to_owned(),
        project: form.project,
    }
}

impl App {
    fn k_draft_key(&self) -> String {
        self.editor
            .root()
            .map_or_else(|| "@window".into(), |p| p.to_string_lossy().into_owned())
    }

    pub(super) fn k_quick(&mut self, label: Option<&str>) -> Result<(), String> {
        let key = self.k_draft_key();
        let store = self.knowledge_store()?;
        if store.revision()? != self.knowledge.data.revision {
            self.k_load()?;
        }
        let k = &mut self.knowledge;
        let s = &k.data;
        let (day, time) = local_at(now());
        let saved = s.drafts.get(&key);
        let d = saved.cloned().unwrap_or_else(|| Draft {
            text: label.map_or_else(String::new, |label| format!("{label} ")),
            day: if label.is_some() { k.day.clone() } else { day },
            time,
            project: if k.page.is_some() && k.project != 0 {
                k.project
            } else {
                self.editor.root().map_or(0, |root| s.project_for(root))
            },
        });
        let mut f = Form::new(
            Action::Quick,
            "随手记",
            &[("工作内容", &d.text), ("日期", &d.day), ("时间", &d.time)],
            None,
        );
        if saved.is_some() {
            f.hint = "已恢复上次输入，保存前请核对日期。".into();
        }
        if s.project(d.project).is_some() {
            f.project = d.project;
        }
        f.fields[0].set_caret(d.text.len(), false);
        k.runtime.suspended = k.form.take().map(|form| (form, k.scroll[1]));
        self.k_form(f);
        Ok(())
    }

    pub(in crate::app) fn k_save_draft(&mut self) {
        let Some(f) = &self.knowledge.form else {
            return;
        };
        if f.action != Action::Quick {
            return;
        }
        let key = self.k_draft_key();
        let saved = (!f.text(0).is_empty()).then(|| draft(f));
        if let Err(e) = self
            .knowledge_store()
            .and_then(|s| s.save_draft(&key, saved))
        {
            self.k_message(format!("草稿写入失败，请保留输入。{e}"));
        }
    }

    pub(super) fn k_note_option(&mut self, action: Action) {
        let k = &mut self.knowledge;
        let Some(f) = &mut k.form else { return };
        match action {
            Action::NoteProject => {
                let list = &k.data.projects;
                if list.is_empty() {
                    self.k_message("尚无项目，可以先存为未归类");
                    return;
                }
                let index = list
                    .iter()
                    .position(|p| p.id == f.project)
                    .map_or(0, |n| n + 1);
                let mut options = vec!["未归类".into()];
                options.extend(list.iter().map(|p| p.name.clone()));
                let mut ids = vec![0];
                ids.extend(list.iter().map(|p| p.id));
                k.choices = Some(ui::Choices {
                    title: "选择项目".into(),
                    options,
                    cursor: index,
                    projects: Some(ids),
                });
                return;
            }
            Action::PickKind => {
                let mut options = vec!["公司研发".to_owned(), "个人研发".into(), "待确认".into()];
                let field = match f.action {
                    Action::Edit(_) => {
                        options.insert(0, "跟随项目".into());
                        4
                    }
                    Action::NewProject => 1,
                    _ => return,
                };
                let cursor = options.iter().position(|s| s == f.text(field)).unwrap_or(0);
                k.choices = Some(ui::Choices {
                    title: "工作属性".into(),
                    options,
                    cursor,
                    projects: None,
                });
                return;
            }
            Action::Yesterday if f.action == Action::Quick => {
                f.fields[1].set_text(&offset_day(&today(), -1));
                f.focus = 0;
            }
            Action::NoteDay if f.action == Action::Quick => f.focus = 1,
            _ => return,
        }
        self.k_save_draft();
    }

    pub(super) fn k_choose(&mut self, index: usize) -> Result<(), String> {
        let k = &mut self.knowledge;
        let choices = k.choices.take().ok_or("选择列表已关闭")?;
        let value = choices.options.get(index).ok_or("选项已变化，请重试")?;
        let f = k.form.as_mut().ok_or("表单已关闭")?;
        if let Some(ids) = choices.projects {
            let id = ids[index];
            if id != 0 && k.data.project(id).is_none() {
                return Err("所选项目已不存在".into());
            }
            f.project = id;
        } else {
            let field = if f.action == Action::NewProject { 1 } else { 4 };
            f.fields[field].set_text(value);
        }
        self.k_save_draft();
        Ok(())
    }

    pub(super) fn k_note_submit(&mut self, f: &Form) -> Result<(), String> {
        let key = self.k_draft_key();
        let d = draft(f);
        let activity = Activity {
            day: d.day.trim().into(),
            time: d.time.trim().into(),
            project: d.project,
            text: d.text.clone(),
            recorded: now(),
            workspace: self.editor.root().map(PathBuf::from).unwrap_or_default(),
            ..Default::default()
        };
        let id = self.k_journal_change(|s| {
            let id = s.save_activity(activity)?;
            // A newer draft may belong to a second window on the same checkout.
            if s.drafts.get(&key) == Some(&d) {
                s.drafts.remove(&key);
            }
            Ok(id)
        })?;
        let k = &mut self.knowledge;
        if k.page == Some(Page::Log) && k.runtime.suspended.is_none() {
            k.set_day(d.day.trim().to_owned());
            k.activity = id;
            if k.project != d.project {
                k.project = 0;
            }
            k.origin = None;
            k.kind = None;
            k.filter = 0;
            k.task.clear();
        }
        self.k_message(format!("已保存至 {} · 工作记录 #{id}", d.day));
        Ok(())
    }
}
