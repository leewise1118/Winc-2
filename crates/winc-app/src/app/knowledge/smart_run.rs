//! Non-blocking model jobs. Cancellation also invalidates a response already
//! in flight. Settings are read from the same snapshot as the permission grant.
use super::*;
use crate::app::{UserEvent, conversation::knowledge::smart_import};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

enum Event {
    Progress(String),
    Finished(Result<String, String>),
}

#[derive(Debug)]
pub(super) struct Worker {
    stop: Arc<AtomicBool>,
    events: mpsc::Receiver<Event>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl App {
    pub(super) fn save_smart(&mut self, settings: SmartSettings) -> Result<(), String> {
        let current = self.knowledge.smart.config.clone();
        self.k_change(|s| {
            if s.smart_config != current {
                return Err("其他窗口修改了智能整理设置，请刷新后核对".into());
            }
            curation::configure(s, settings, now())
        })?;
        if self.knowledge.smart.running {
            self.stop_smart();
        }
        self.knowledge.runtime.next = None;
        Ok(())
    }

    pub(super) fn start_smart(&mut self, scope: SmartScope) -> Result<(), String> {
        self.launch_smart(scope, false)
    }
    pub(super) fn scheduled_smart(&mut self) -> Result<(), String> {
        self.launch_smart(SmartScope::Incremental, true)
    }

    fn launch_smart(&mut self, scope: SmartScope, automatic: bool) -> Result<(), String> {
        if self.knowledge.runtime.smart_worker.is_some() {
            return Err("已有智能整理任务运行中".into());
        }
        let config = self.knowledge.smart.config.clone();
        config.check(&self.knowledge.data)?;
        if !config.enabled || self.knowledge.assist.is_some() {
            return Err("请先核对来源和模型授权".into());
        }
        let store = self.knowledge_store()?;
        let (tx, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::default());
        self.knowledge.runtime.smart_worker = Some(Worker {
            stop: stop.clone(),
            events,
        });
        self.knowledge.smart.running = true;
        self.knowledge.smart.progress = "准备整理…".into();
        self.request_redraw();
        self.spawn_git(UserEvent::KnowledgeCurated, move |git| {
            let report = curation::execute(
                &store,
                &config,
                scope.clone(),
                automatic,
                &stop,
                |s| {
                    let _ = tx.send(Event::Progress(s));
                },
                || smart_import(&store, git.map_err(|e| e.to_string()), &scope, &config),
            );
            let _ = tx.send(Event::Finished(report));
        });
        Ok(())
    }

    pub(super) fn stop_smart(&mut self) {
        if let Some(worker) = &self.knowledge.runtime.smart_worker {
            worker.stop.store(true, Ordering::Release);
            self.knowledge.smart.progress = "停止中 · 当前请求返回后将丢弃结果".into();
            self.request_redraw();
        }
    }
    pub(in crate::app) fn poll_smart(&mut self) {
        let k = &mut self.knowledge;
        let Some(worker) = &k.runtime.smart_worker else {
            return;
        };
        let mut redraw = false;
        loop {
            let event = match worker.events.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Event::Finished(Err("整理任务中断，可从已完成的批次继续".into()))
                }
            };
            match event {
                Event::Progress(text) => {
                    if !worker.stop.load(Ordering::Acquire) {
                        k.smart.progress = text;
                        redraw = true;
                    }
                }
                Event::Finished(Ok(message) | Err(message)) => {
                    k.smart.running = false;
                    k.smart.progress = message.clone();
                    k.runtime.smart_worker = None;
                    self.knowledge_refresh();
                    if self.knowledge.active() && self.knowledge.form.is_none() {
                        self.k_message(message);
                    }
                    return;
                }
            }
        }
        if redraw {
            self.request_redraw();
        }
    }
}
