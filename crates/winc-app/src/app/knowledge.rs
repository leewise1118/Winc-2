//! One per-window controller for the local journal and Markdown library.
//! Forms own their text. Writes re-read the shared state inside a transaction.
mod automation;
mod events;
mod journal;
mod library;
mod notes;
mod preferences;
mod report;
mod smart_run;
mod smart_ui;
pub(crate) use smart_ui::SmartAction;
#[cfg(test)]
mod tests;
mod ui;

pub(crate) use ui::{Action, Assist, AssistState, Form, Hub, Page};

use super::App;
use std::{
    path::PathBuf,
    sync::{OnceLock, mpsc},
    time::{Duration, Instant},
};
use winc_knowledge::*;

#[derive(Debug, Default)]
pub(crate) struct Runtime {
    store: OnceLock<Store>,
    #[cfg(test)]
    temp: OnceLock<tempfile::TempDir>,
    input: events::InputState,
    loaded: bool,
    pub(super) next: Option<Instant>,
    scan: Option<Instant>,
    job: Option<mpsc::Receiver<Result<(), String>>>,
    smart_worker: Option<smart_run::Worker>,
    permit: Option<automation::Permit>,
    suspended: Option<(Form, f32)>,
    notice: Option<Instant>,
    undo: Vec<(Option<Activity>, Activity)>,
    aliases: Option<(PathBuf, Vec<String>)>,
}

impl Hub {
    pub(crate) fn active(&self) -> bool {
        self.page.is_some() || self.form.is_some()
    }
    pub(crate) fn can_undo(&self) -> bool {
        !self.runtime.undo.is_empty()
    }

    fn reset_range(&mut self) {
        self.activity = 0;
        self.draft.clear();
        self.reader_page = 0;
        self.scroll[1..].fill(0.);
    }

    fn set_day(&mut self, day: String) {
        self.day = day;
        if self.task.starts_with('#') {
            self.task.clear();
        }
        self.reset_range();
    }

    fn advance(&mut self, n: i32) {
        use chrono::{Months, NaiveDate};
        let day = if self.period == 2 {
            let Ok(day) = self.day.parse::<NaiveDate>() else {
                return;
            };
            let months = Months::new(n.unsigned_abs());
            let next = if n > 0 {
                day.checked_add_months(months)
            } else {
                day.checked_sub_months(months)
            };
            next.unwrap_or(day).to_string()
        } else {
            offset_day(
                &self.day,
                i64::from(n) * if self.period == 1 { 7 } else { 1 },
            )
        };
        self.set_day(day);
    }

    fn install(&mut self, data: State) {
        if self.day.is_empty() {
            self.day = today();
        }
        if self.reader_size == 0 {
            self.reader_size = 16;
        }
        if data.revision != self.data.revision {
            if data.activities != self.data.activities || data.projects != self.data.projects {
                self.draft.clear();
            }
            self.reader_cache.take();
        }
        self.selected.retain(|id| data.activity(*id).is_some());
        if data.project(self.project).is_none() {
            self.project = 0;
        }
        if data.activity(self.activity).is_none() {
            self.activity = 0;
        }
        self.recommendations = self
            .runtime
            .aliases
            .as_ref()
            .map_or_else(Vec::new, |(_, aliases)| data.recommend(aliases));
        self.smart.config.clone_from(&data.smart_config);
        self.data = data;
        self.runtime.loaded = true;
    }
}

impl App {
    pub(super) fn knowledge_root(&self) -> Result<PathBuf, String> {
        #[cfg(test)]
        {
            let temp = &self.knowledge.runtime.temp;
            if temp.get().is_none() {
                let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                let _ = temp.set(dir);
            }
            Ok(temp.get().unwrap().path().join("knowledge"))
        }
        #[cfg(not(test))]
        {
            // Use local (non-roaming) state, including the existing portable data root.
            self.store
                .state_path
                .clone()
                .or_else(winc_config::state_path)
                .and_then(|p| p.parent().map(|p| p.join("knowledge")))
                .ok_or_else(|| "无法定位 Winc 本地数据目录".into())
        }
    }

    pub(super) fn knowledge_store(&self) -> Result<Store, String> {
        let slot = &self.knowledge.runtime.store;
        if let Some(store) = slot.get() {
            return Ok(store.clone());
        }
        let store = Store::open(self.knowledge_root()?)?;
        Ok(slot.get_or_init(|| store).clone())
    }

    fn k_load(&mut self) -> Result<(), String> {
        let data = self.knowledge_store()?.load()?;
        self.knowledge.install(data);
        Ok(())
    }

    pub(super) fn knowledge_refresh(&mut self) {
        if let Err(e) = self.k_load() {
            self.k_message(e)
        }
        self.request_redraw();
    }

    fn k_change<T>(
        &mut self,
        f: impl FnOnce(&mut State) -> Result<T, String>,
    ) -> Result<T, String> {
        let value = self.knowledge_store()?.update(f)?;
        self.knowledge_refresh();
        Ok(value)
    }

    fn k_journal_change<T>(
        &mut self,
        f: impl FnOnce(&mut State) -> Result<T, String>,
    ) -> Result<T, String> {
        let store = self.knowledge_store()?;
        let (value, changes) = store.update(|s| {
            // Reuse the window snapshot when current. A competing writer may have
            // committed between render and click, in which case use the DB copy.
            let snapshot = &self.knowledge.data;
            let before = if snapshot.revision == s.revision {
                std::borrow::Cow::Borrowed(&snapshot.activities)
            } else {
                std::borrow::Cow::Owned(s.activities.clone())
            };
            let value = f(s)?;
            // Journal mutations update existing rows in place and append splits.
            let changes = s
                .activities
                .iter()
                .enumerate()
                .filter_map(|(i, after)| {
                    let prior = before.get(i);
                    (prior != Some(after)).then(|| (prior.cloned(), after.clone()))
                })
                .collect::<Vec<_>>();
            Ok((value, changes))
        })?;
        if !changes.is_empty() {
            self.knowledge.runtime.undo = changes;
            self.k_message("已保存工作记录");
        }
        self.knowledge_refresh();
        Ok(value)
    }

    fn k_undo(&mut self) -> Result<(), String> {
        let changes = &self.knowledge.runtime.undo;
        if changes.is_empty() {
            return Err("没有可撤销的工作记录".into());
        }
        self.knowledge_store()?.update(|s| {
            for (before, after) in changes {
                if s.activity(after.id) != Some(after) {
                    return Err("记录已有变化，无法直接撤销".into());
                }
                if before.is_none()
                    && (s
                        .articles
                        .iter()
                        .chain(&s.history)
                        .any(|a| a.sources.contains(&after.id))
                        || s.candidates.iter().any(|c| c.sources.contains(&after.id))
                        || s.activities.iter().any(|a| {
                            a.id != after.id && (a.group == after.id || a.duplicate_of == after.id)
                        }))
                {
                    return Err("已有其他内容引用这条记录，请先核对来源".into());
                }
            }
            for (before, after) in changes {
                if let Some(before) = before {
                    let mut old = before.clone();
                    old.revision = after.revision + 1;
                    old.modified = now();
                    *s.activities
                        .iter_mut()
                        .find(|a| a.id == after.id)
                        .ok_or("记录已不存在")? = old;
                } else {
                    s.activities.retain(|a| a.id != after.id);
                }
            }
            Ok(())
        })?;
        self.knowledge.runtime.undo.clear();
        self.knowledge_refresh();
        self.k_message("已撤销更改");
        Ok(())
    }

    pub(super) fn k_message(&mut self, text: impl Into<String>) {
        self.knowledge.message = text.into();
        self.knowledge.runtime.notice = Some(Instant::now() + Duration::from_secs(9));
        self.request_redraw();
    }

    fn k_form(&mut self, form: Form) {
        self.ime.clear_preedit();
        let k = &mut self.knowledge;
        k.message.clear();
        k.form_focus = None;
        k.form = Some(form);
        k.scroll[1] = 0.;
        k.hits.clear();
    }

    fn k_page(&mut self, page: Page) {
        let width = self.layout.window.w;
        let k = &mut self.knowledge;
        if k.page.is_none() {
            k.hide_nav = width < 680.;
            k.hide_inspector = width < 990.;
            k.runtime.next = None;
            if page == Page::Review && k.reminder {
                k.set_day(today());
                k.period = 0;
                k.task.clear();
                k.project = 0;
                k.filter = 0;
                k.kind = None;
                k.origin = None;
            }
        }
        k.page = Some(page);
        k.scroll = [0.; 3];
        k.reader_page = 0;
        k.hits.clear();
        if matches!(page, Page::Projects | Page::Library) {
            k.runtime.aliases = self
                .editor
                .root()
                .filter(|root| !winc_backend::is_remote(root))
                .map(|root| (root.to_owned(), git_aliases(root)));
            k.recommendations = k
                .runtime
                .aliases
                .as_ref()
                .map_or_else(Vec::new, |(_, a)| k.data.recommend(a));
        }
    }

    fn k_close(&mut self) {
        let k = &mut self.knowledge;
        k.page = None;
        k.form = None;
        k.hits.clear();
        k.message.clear();
        k.runtime.suspended = None;
        self.ime.clear_preedit();
    }

    pub(crate) fn knowledge_action(&mut self, action: Action) {
        if let Err(e) = self.k_dispatch(action) {
            self.k_message(e);
        }
        self.request_redraw();
    }

    fn k_dispatch(&mut self, action: Action) -> Result<(), String> {
        use Action as A;
        if self.knowledge.assist.is_some() {
            return self.k_assist_action(action);
        }
        if self.knowledge.choices.is_some() {
            match action {
                A::DismissChoice | A::Cancel => self.knowledge.choices = None,
                A::Choose(index) if self.knowledge.form.is_none() => self.k_smart_choose(index)?,
                A::Choose(index) => self.k_choose(index)?,
                _ => {}
            }
            return Ok(());
        }
        if !self.knowledge.runtime.loaded && !matches!(action, A::Close | A::Cancel | A::Dismiss) {
            self.k_load()?;
        }
        if let Some(f) = &self.knowledge.form {
            match action {
                A::Page(_) => return Err("请先保存或取消当前编辑".into()),
                A::Quick if f.action == A::Quick => return Ok(()),
                _ => {}
            }
        }
        let k = &mut self.knowledge;
        match action {
            A::Smart(cmd) => self.smart_ui(cmd)?,
            A::Assist => self.k_assist_preview()?,
            A::AssistRun | A::AssistExit => return Err("尚未开启本次协作".into()),
            A::Close if k.page == Some(Page::Reader) => {
                let back = if k.reader_journal {
                    Page::Log
                } else {
                    Page::Article
                };
                self.k_page(back);
            }
            A::Close => self.k_close(),
            A::Page(page) => {
                if k.page.is_none() && page == Page::Log && k.runtime.loaded {
                    k.set_day(today());
                }
                if page == Page::Reader {
                    k.reader_journal = false;
                }
                if k.page.is_none()
                    && self.knowledge_store()?.revision()? != self.knowledge.data.revision
                {
                    self.k_load()?;
                }
                self.k_page(page);
            }
            A::Navigation => {
                k.hide_nav = !k.hide_nav;
                if !k.hide_nav && self.layout.window.w < 990. {
                    k.hide_inspector = true;
                }
            }
            A::Inspector => {
                k.hide_inspector = !k.hide_inspector;
                if !k.hide_inspector && self.layout.window.w < 990. {
                    k.hide_nav = true;
                }
            }
            A::Quick => self.k_quick(None)?,
            A::Supplement(label) => self.k_quick(Some(&label))?,
            A::Submit | A::Cancel => self.k_finish(action == A::Submit)?,
            A::Focus(i) => {
                if let Some(f) = k.form.as_mut()
                    && i < f.fields.len()
                {
                    f.focus = i;
                }
            }
            A::NoteProject | A::NoteDay | A::Yesterday | A::PickKind => self.k_note_option(action),
            A::Choose(_) | A::DismissChoice => {}
            A::Undo => self.k_undo()?,
            A::Dismiss => {
                if k.message.is_empty() && k.reminder {
                    k.reminder = false;
                    self.k_change(|s| {
                        s.settings.dismissed = today();
                        Ok(())
                    })?;
                } else {
                    k.message.clear();
                }
            }
            A::Day(day) => k.set_day(day),
            A::Step(n) => k.advance(n),
            A::Period(n) => {
                k.period = n;
                k.reset_range();
            }
            A::Filter(n) => {
                k.filter = n;
                k.reset_range();
                self.k_page(Page::Log);
            }
            A::Kind(kind) => {
                k.kind = kind;
                k.reset_range();
            }
            A::Origin(source) => {
                k.origin = source;
                k.reset_range();
            }
            A::Task(task) => {
                k.task = task;
                k.reset_range();
            }
            A::Project(id) => {
                if k.browse == 5 {
                    k.browse = 0;
                }
                k.project = id;
                k.reset_range();
                if !matches!(k.page, Some(Page::Log | Page::Draft | Page::Review)) {
                    k.tag.clear();
                    self.k_page(Page::Library);
                }
            }
            A::Locate | A::Search => {
                let mut form = if action == A::Locate {
                    Form::new(
                        action,
                        "查找工作记录",
                        &[("任务号或记录编号", &k.task)],
                        None,
                    )
                } else {
                    Form::new(
                        action,
                        "搜索知识库",
                        &[("标题、正文、标签或任务号", &k.query)],
                        None,
                    )
                };
                form.submit = "查找".into();
                form.hint = "留空可清除查找条件。".into();
                self.k_form(form);
            }
            A::Browse(n) => {
                k.browse = n;
                k.tag.clear();
                if n == 0 {
                    k.query.clear();
                    k.project = 0;
                }
                self.k_page(Page::Library);
            }
            A::Tag(tag) => {
                k.tag = tag;
                k.project = 0;
                k.query.clear();
                k.browse = 0;
                self.k_page(Page::Library);
            }
            A::Article(id) => {
                let article = k.data.article(id).ok_or("文章已不存在")?;
                let stamp = now();
                if stamp > article.read {
                    self.k_change(|s| {
                        s.articles
                            .iter_mut()
                            .find(|a| a.id == id)
                            .ok_or("文章已不存在")?
                            .read = stamp;
                        Ok(())
                    })?;
                }
                self.knowledge.article = id;
                self.k_page(Page::Article);
            }
            A::JournalReader => {
                k.reader_journal = true;
                self.k_page(Page::Reader);
            }
            A::ReaderPage(step) => {
                k.reader_page = k
                    .reader_page
                    .saturating_add_signed(step as isize)
                    .min(k.reader_count.saturating_sub(1))
            }
            A::ReaderSize(step) => k.reader_size = (k.reader_size + step).clamp(12, 32),
            A::ReaderWidth => k.reader_width = (k.reader_width + 1) % 3,
            A::ReaderTheme => k.reader_light = !k.reader_light,
            A::Report | A::ReportAgent => self.report_action(action)?,
            A::PreviewReport => {}
            A::NewProject
            | A::Bind(..)
            | A::JobTime(_)
            | A::Run(_)
            | A::Reminder
            | A::ToggleJob(_)
            | A::Import(_)
            | A::Backup
            | A::Restore => self.k_settings(action)?,
            A::Activity(_)
            | A::Select(_)
            | A::Edit(_)
            | A::Minutes(_)
            | A::Split(_)
            | A::Merge
            | A::Duplicate
            | A::Reviewed(_)
            | A::Registered(_)
            | A::Source(_)
            | A::Summary(_)
            | A::Continue(_)
            | A::Summarize
            | A::EditDraft
            | A::CopyDraft => self.journal_action(action)?,
            _ => self.library_action(action)?,
        }
        Ok(())
    }

    fn k_finish(&mut self, submit: bool) -> Result<(), String> {
        let Some(form) = self.knowledge.form.take() else {
            return Ok(());
        };
        self.ime.clear_preedit();
        self.knowledge.message.clear();
        self.knowledge.form_focus = None;
        if submit && let Err(e) = self.k_submit(&form) {
            self.knowledge.form = Some(form);
            return Err(e);
        }
        if matches!(form.action, Action::Smart(_)) && self.knowledge.page == Some(Page::Settings) {
            self.knowledge.scroll[1] = self.knowledge.smart.settings_scroll;
        }
        if form.action == Action::Quick
            && let Some((original, scroll)) = self.knowledge.runtime.suspended.take()
        {
            self.k_form(original);
            self.knowledge.scroll[1] = scroll;
        }
        Ok(())
    }

    fn k_submit(&mut self, f: &Form) -> Result<(), String> {
        use Action as A;
        match f.action {
            A::Smart(_) => self.smart_submit(f)?,
            A::Assist => self.k_assist_open(f)?,
            A::Quick => self.k_note_submit(f)?,
            A::NewProject | A::Bind(..) | A::JobTime(_) | A::Backup | A::Restore => {
                self.k_settings_submit(f)?
            }
            A::Locate => {
                let value = f.text(0).trim();
                if let Some(id) = value.strip_prefix('#') {
                    let id = id.parse::<Id>().map_err(|_| "请在 # 后输入记录编号")?;
                    let a = self.knowledge.data.activity(id).ok_or("找不到该工作记录")?;
                    self.knowledge.day = a.day.clone();
                    self.knowledge.filter = 0;
                }
                self.knowledge.task = value.to_owned();
                self.knowledge.reset_range();
                self.k_page(Page::Log);
            }
            A::Search => {
                self.knowledge.query = f.text(0).trim().to_owned();
                self.knowledge.browse = 0;
                self.k_page(Page::Library);
            }
            A::Report | A::PreviewReport => self.report_submit(f)?,
            A::Edit(_)
            | A::Minutes(_)
            | A::Split(_)
            | A::Merge
            | A::Duplicate
            | A::Summary(_)
            | A::Continue(_)
            | A::Summarize
            | A::EditDraft => self.journal_submit(f)?,
            _ => self.library_submit(f)?,
        }
        Ok(())
    }
}
