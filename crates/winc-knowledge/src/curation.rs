//! The same checkpointed pipeline backs a click and scheduled catch-up. No
//! network or filesystem scan runs inside a knowledge write transaction.
mod ingest;
mod provider;
#[cfg(test)]
mod tests;

use crate::{SmartScope, SmartSettings, State, Store, local_at, now, offset_day, smart, sources};
use std::{
    fs::OpenOptions,
    sync::atomic::{AtomicBool, Ordering},
};

const THROUGH: &str = "ai/daily/through";
const RETRY: &str = "ai/daily/retry";
const STOP: &str = "已停止，已完成的批次会保留";
const CHANGED: &str = "整理设置已变化，本批未保存";
const BUSY: &str = "另一窗口正在整理，请稍后查看历史";

/// Retry only unfinished batches. A long shutdown coalesces into one catch-up.
pub fn due(s: &State, t: i64) -> bool {
    let c = &s.smart_config;
    if !c.enabled || !c.scheduled || c.minute >= 1440 {
        return false;
    }
    if s.checkpoints
        .get(RETRY)
        .and_then(|v| v.parse::<i64>().ok())
        .is_some_and(|retry| t < retry && retry <= t + 3600)
    {
        return false;
    }
    let Some(end) = crate::schedule::smart_cutoff(t, c) else {
        return false;
    };
    s.checkpoints
        .get(THROUGH)
        .is_none_or(|through| through < &end)
}

/// Only explicit opt-in can activate a provider. Changing the destination or
/// expanding the readable set requires a separate grant in the settings UI.
pub fn configure(s: &mut State, c: SmartSettings, t: i64) -> Result<(), String> {
    c.check(s)?;
    let old = &s.smart_config;
    if c.enabled
        && (old.endpoint != c.endpoint
            || old.model != c.model
            || old.key_env != c.key_env
            || old.projects != c.projects
            || old.unbound_project != c.unbound_project
            || old.native != c.native
            || old.sources != c.sources
            || old.source_paths != c.source_paths)
    {
        return Err("请保存来源和模型设置后重新授权".into());
    }
    if c.scheduled && (!old.scheduled || c.minute != old.minute || c.cadence != old.cadence) {
        s.checkpoints
            .insert(THROUGH.into(), offset_day(&local_at(t).0, -1));
    }
    s.checkpoints.remove(RETRY);
    s.smart_config = c;
    Ok(())
}

#[derive(Default)]
struct Counts {
    added: usize,
    skipped: usize,
    batches: usize,
    done: usize,
    suggestions: usize,
    warnings: Vec<String>,
}

fn guard(s: &State, c: &SmartSettings, stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Acquire) {
        return Err(STOP.into());
    }
    if &s.smart_config != c || !c.enabled {
        return Err(CHANGED.into());
    }
    Ok(())
}

/// A process-scoped OS lock serializes manual and scheduled runs across
/// windows and disappears on process termination. The file carries no data.
pub fn execute(
    store: &Store,
    config: &SmartSettings,
    scope: SmartScope,
    automatic: bool,
    stop: &AtomicBool,
    mut progress: impl FnMut(String),
    native: impl FnOnce() -> Result<(usize, usize), String>,
) -> Result<String, String> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(store.root().join(".curation.lock"))
        .map_err(|_| "无法在本地知识库建立任务锁")?;
    lock.try_lock().map_err(|_| BUSY)?;
    let start = now();
    let initial = store.load()?;
    guard(&initial, config, stop)?;
    config.check(&initial)?;
    if automatic && !due(&initial, start) {
        return Ok("本期整理已完成".into());
    }
    if let SmartScope::Project(id) = &scope
        && !config.projects.contains(id)
    {
        return Err("当前项目尚未授权".into());
    }
    if let SmartScope::Selected(ids) = &scope
        && ids.is_empty()
    {
        return Err("请先勾选工作记录".into());
    }
    drop(initial);
    let name = match &scope {
        _ if automatic => "定时增量",
        SmartScope::Incremental => "增量",
        SmartScope::Full => "全量",
        SmartScope::Project(_) => "当前项目",
        SmartScope::Selected(_) => "选中记录",
    };
    let mut n = Counts::default();
    let result = (|| -> Result<(), String> {
        if !matches!(scope, SmartScope::Selected(_)) {
            if config.native {
                progress("正在同步本地会话与本人提交".into());
                let (added, warnings) = native()?;
                n.added += added;
                if warnings > 0 {
                    n.warnings.push(format!("有 {warnings} 项本地来源未能读取"));
                }
            }
            guard(&store.load()?, config, stop)?;
            if config.sources.iter().any(|b| *b) {
                progress("正在读取已授权的编辑器历史".into());
                let scan = sources::scan(config);
                n.warnings.extend(scan.warnings);
                if !scan.records.is_empty() {
                    let (added, skipped) = store.update(|s| {
                        guard(s, config, stop)?;
                        let counts = ingest::ingest(s, config, &scope, scan.records)?;
                        guard(s, config, stop)?;
                        Ok(counts)
                    })?;
                    n.added += added;
                    n.skipped += skipped;
                }
            }
        }
        progress("正在筛选变更与关联文章".into());
        let current = store.load()?;
        guard(&current, config, stop)?;
        let batches = smart::plan(&current, config, &scope);
        drop(current);
        n.batches = batches.len();
        for batch in batches {
            let snap = store.load()?;
            guard(&snap, config, stop)?;
            smart::validate(&snap, config, &batch)?;
            drop(snap);
            progress(format!(
                "分析第 {} / {} 批 · 已生成 {} 条建议",
                n.done + 1,
                n.batches,
                n.suggestions
            ));
            let reply = provider::request(config, &batch)?;
            n.suggestions += store.update(|s| {
                guard(s, config, stop)?;
                smart::validate(s, config, &batch)?;
                let count = smart::apply(s, &batch, &reply)?;
                guard(s, config, stop)?;
                Ok(count)
            })?;
            n.done += 1;
        }
        Ok(())
    })();
    let (day, time) = local_at(now());
    let cancelled = stop.load(Ordering::Acquire);
    let result = if cancelled {
        Err(STOP.to_owned())
    } else {
        result
    };
    let status = match &result {
        Err(e) => format!("{e} · 已完成 {}/{} 批", n.done, n.batches),
        Ok(()) if n.batches == 0 => "没有符合条件的新内容".into(),
        Ok(()) => format!("完成 {} 批", n.done),
    };
    let mut summary = format!(
        "{name} · 建议 {} 条 · 采集 {} 条 · {status}",
        n.suggestions, n.added
    );
    if n.skipped > 0 {
        summary.push_str(&format!(" · 范围外 {} 条", n.skipped));
    }
    if let Some(warning) = n.warnings.first() {
        summary.push_str(&format!(" · {} 项提醒 · {warning}", n.warnings.len()));
    }
    store.update(|s| {
        if &s.smart_config != config {
            return Err(CHANGED.into());
        }
        if automatic {
            if result.is_ok() || cancelled {
                let end = crate::schedule::smart_cutoff(start, config).ok_or("本机时间无效")?;
                s.checkpoints.insert(THROUGH.into(), end);
                s.checkpoints.remove(RETRY);
            } else {
                s.checkpoints
                    .insert(RETRY.into(), (now() + 1800).to_string());
            }
        }
        s.smart_history
            .insert(0, format!("{day} {time} · {summary}"));
        s.smart_history.truncate(40);
        Ok(())
    })?;
    result.map(|_| summary.clone()).map_err(|_| summary)
}
