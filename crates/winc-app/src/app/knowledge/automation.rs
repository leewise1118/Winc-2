//! Local scheduling follows the window timer. No resident process or network is needed.
use super::*;
use crate::app::UserEvent;
use chrono::{NaiveTime, Timelike};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// A one-shot, window-local grant. It cannot be restored from the database
/// or a backup. Stopping the view also cancels uncommitted worker changes.
#[derive(Debug, Clone)]
pub(super) struct Permit {
    expires: Instant,
    revision: u64,
    revoked: Arc<AtomicBool>,
}

impl Permit {
    fn valid(&self, at: Instant) -> bool {
        at < self.expires && !self.revoked.load(Ordering::Acquire)
    }
}

fn needs_reminder(s: &State, unix: i64) -> bool {
    let (day, time) = local_at(unix);
    let settings = &s.settings;
    settings.reminder
        && settings.dismissed != day
        && NaiveTime::parse_from_str(&time, "%H:%M")
            .is_ok_and(|t| t.hour() * 60 + t.minute() >= u32::from(settings.times[1]))
}

impl App {
    pub(super) fn k_assist_preview(&mut self) -> Result<(), String> {
        if self.knowledge.page != Some(Page::Settings)
            || self.knowledge.runtime.job.is_some()
            || self.knowledge.smart.running
            || self.knowledge.sources.busy()
        {
            return Err("请在本地整理结束后，从设置开启协作".into());
        }
        let mut form = Form::new(
            Action::Assist,
            "本次授权协作",
            &[("输入「已获授权」", "")],
            None,
        );
        form.hint="仅在获准展示状态、使用外部模型和自动操作时开启。限本窗口 5 分钟，仅可执行一次到期整理。失焦停止，请先结束外部操作再退出。".into();
        form.submit = "显示状态页".into();
        form.version = self.knowledge.data.revision;
        self.k_form(form);
        Ok(())
    }

    pub(super) fn k_assist_open(&mut self, f: &Form) -> Result<(), String> {
        if f.text(0).trim() != "已获授权" {
            return Err("请确认已获许可后输入「已获授权」".into());
        }
        if self.knowledge.page != Some(Page::Settings)
            || self.knowledge.runtime.job.is_some()
            || self.knowledge.smart.running
            || self.knowledge.sources.busy()
            || self.knowledge_store()?.revision()? != f.version
        {
            return Err("状态有变化，请再次核对任务设置".into());
        }
        self.k_page(Page::Settings);
        let k = &mut self.knowledge;
        k.runtime.permit = Some(Permit {
            expires: Instant::now() + Duration::from_secs(300),
            revision: f.version,
            revoked: Arc::new(AtomicBool::new(false)),
        });
        k.assist = Some(Assist {
            state: AssistState::Ready,
            previous: k.data.settings.results.each_ref().map(|r| !r.is_empty()),
        });
        Ok(())
    }

    pub(in crate::app) fn stop_knowledge_assist(&mut self) {
        if let Some(permit) = self.knowledge.runtime.permit.take() {
            permit.revoked.store(true, Ordering::Release);
            if let Some(a) = &mut self.knowledge.assist
                && matches!(a.state, AssistState::Ready | AssistState::Running)
            {
                a.state = AssistState::Stopped;
            }
            self.request_redraw();
        }
    }

    fn k_assist_finish(&mut self, ok: bool) {
        if let Some(a) = &mut self.knowledge.assist
            && a.state == AssistState::Running
        {
            a.state = if ok {
                AssistState::Done
            } else {
                AssistState::Failed
            };
            a.previous = self
                .knowledge
                .data
                .settings
                .results
                .each_ref()
                .map(|r| !r.is_empty());
            self.stop_knowledge_assist();
        }
    }

    pub(super) fn k_assist_action(&mut self, action: Action) -> Result<(), String> {
        match action {
            Action::AssistExit => {
                self.stop_knowledge_assist();
                self.knowledge.assist = None;
                self.knowledge.message.clear();
                self.knowledge.runtime.next = None;
                self.k_page(Page::Settings);
            }
            Action::AssistRun => {
                if !self
                    .knowledge
                    .runtime
                    .permit
                    .as_ref()
                    .is_some_and(|p| p.valid(Instant::now()))
                    || !self.window.focused
                    || self.overlays.alert.is_some()
                {
                    self.stop_knowledge_assist();
                    return Ok(());
                }
                let Some(a) = &mut self.knowledge.assist else {
                    return Ok(());
                };
                if a.state != AssistState::Ready {
                    return Ok(());
                }
                a.state = AssistState::Running;
                let result = self.k_run(None);
                if result.is_err() || self.knowledge.runtime.job.is_none() {
                    self.k_assist_finish(result.is_ok());
                }
            }
            // Ignore global shortcuts and stale hit targets while sharing.
            _ => {}
        }
        Ok(())
    }

    pub(super) fn k_run(&mut self, manual: Option<usize>) -> Result<(), String> {
        if self.knowledge.runtime.job.is_some() {
            return Err("已有整理任务运行中".into());
        }
        let store = self.knowledge_store()?;
        let permit = self.knowledge.runtime.permit.clone();
        let work = move |s: &mut State| {
            if let Some(p) = &permit
                && (!p.valid(Instant::now()) || p.revision != s.revision)
            {
                return Err("协作已停止或资料已变化".into());
            }
            s.run_jobs(now(), manual)?;
            if let Some(p) = &permit
                && !p.valid(Instant::now())
            {
                return Err("协作已停止".into());
            }
            Ok(())
        };
        if self.link.proxy.is_none() {
            store.update(work)?;
            self.knowledge_refresh();
            return Ok(());
        }
        let (tx, rx) = mpsc::channel();
        self.knowledge.runtime.job = Some(rx);
        self.spawn_blocking_then(UserEvent::Agent, move || {
            let result = store.update(work);
            let _ = tx.send(result);
        });
        if manual.is_some() {
            self.k_message("正在本机整理记录…");
        }
        Ok(())
    }

    fn k_periodic(&mut self, at: Instant) -> Result<(), String> {
        let store = self.knowledge_store()?;
        if !self.knowledge.runtime.loaded || store.revision()? != self.knowledge.data.revision {
            self.k_load()?;
            self.request_redraw();
        }
        let unix = now();
        let k = &mut self.knowledge;
        let remind = needs_reminder(&k.data, unix);
        if k.reminder != remind {
            k.reminder = remind;
            self.request_redraw();
        }
        if self.knowledge.runtime.job.is_none() && self.knowledge.data.jobs_due(unix) {
            self.k_run(None)?;
        }
        if !self.knowledge.smart.running
            && !self.knowledge.sources.busy()
            && curation::due(&self.knowledge.data, unix)
        {
            self.scheduled_smart()?;
        }
        if self.link.proxy.is_some()
            && !self.knowledge.smart.running
            && !self.knowledge.data.bindings.is_empty()
            && self.knowledge.runtime.scan.is_none_or(|next| at >= next)
            && self
                .knowledge
                .data
                .settings
                .enabled
                .iter()
                .any(|enabled| *enabled)
        {
            self.knowledge.runtime.scan = Some(at + Duration::from_secs(900));
            self.knowledge_scan(false, false);
        }
        Ok(())
    }

    pub(in crate::app) fn knowledge_tick(&mut self, at: Instant) -> Option<Instant> {
        if self
            .knowledge
            .runtime
            .permit
            .as_ref()
            .is_some_and(|p| !p.valid(at))
            || self.overlays.alert.is_some()
            || !self.window.focused
        {
            self.stop_knowledge_assist();
        }
        self.knowledge_poll();
        self.poll_smart();
        if let Some(until) = self.knowledge.runtime.notice
            && at >= until
        {
            self.knowledge.runtime.notice = None;
            if self.knowledge.form.is_none() {
                self.knowledge.message.clear();
                self.request_redraw();
            }
        }
        if let Some(rx) = self.knowledge.runtime.job.as_ref() {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("本地整理中断，请重新运行".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.knowledge.runtime.job = None;
                let success = result.is_ok();
                if let Err(e) = result {
                    self.k_message(e);
                } else {
                    self.knowledge_refresh();
                    if self.knowledge.page == Some(Page::Settings) && self.knowledge.form.is_none()
                    {
                        self.k_message("本地整理已完成");
                    }
                }
                self.k_assist_finish(success);
            }
        }
        if self.knowledge.assist.is_some() {
            return self.knowledge.runtime.permit.as_ref().map(|p| p.expires);
        }
        if self.link.proxy.is_none() {
            return self.knowledge.runtime.notice;
        }
        if self.knowledge.runtime.next.is_none_or(|next| at >= next) {
            self.knowledge.runtime.next =
                Some(at + Duration::from_secs(if self.knowledge.active() { 4 } else { 45 }));
            if (self.knowledge.runtime.loaded
                || self
                    .knowledge_root()
                    .is_ok_and(|p| p.join("knowledge.sqlite3").is_file()))
                && let Err(e) = self.k_periodic(at)
            {
                self.k_message(e);
            }
        }
        self.knowledge
            .runtime
            .next
            .into_iter()
            .chain(self.knowledge.runtime.notice)
            .chain(
                self.knowledge
                    .smart
                    .running
                    .then(|| at + Duration::from_millis(350)),
            )
            .min()
    }
}
