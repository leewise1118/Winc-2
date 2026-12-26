//! Manual workspace association, local scheduling and recovery.
use super::*;
use chrono::{NaiveTime, Timelike};
use std::path::Path;

const JOBS: [&str; 4] = ["空闲摘要", "每日回顾", "每周整理", "每月汇总"];

fn parse_time(index: usize, text: &str) -> Result<u16, String> {
    let text = text.trim();
    if index == 0 {
        return text
            .parse::<u16>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| "请填写正整数分钟数".into());
    }
    let time = NaiveTime::parse_from_str(text, "%H:%M")
        .map_err(|_| "请用 24 小时制输入时间，例如 17:30")?;
    Ok((time.hour() * 60 + time.minute()) as u16)
}

fn binding_preview(data: &State, root: &Path, id: Id) -> Result<String, String> {
    let old = data.project_for(root);
    if old == id {
        return Err("项目关联已变化，请刷新后重试".into());
    }
    let from = data.project(old).map_or("未关联", |v| v.name.as_str());
    let to = if id == 0 {
        "未关联"
    } else {
        &data.project(id).ok_or("项目已不存在")?.name
    };
    let impact = data.binding_impact(root);
    let mut text = format!(
        "{}\n{from}  →  {to}\n\n需要复核的文章共 {} 篇",
        root.display(),
        impact.len()
    );
    for article in impact.into_iter().filter_map(|i| data.article(i)) {
        text.push_str(&format!("\n#{}　{}", article.id, article.title));
    }
    Ok(text)
}

fn latest_backup(store: &Store) -> PathBuf {
    let dir = store.root().join("backups");
    std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "sqlite3"))
        .filter(|e| e.file_type().is_ok_and(|kind| kind.is_file()))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map_or(dir, |e| e.path())
}

impl App {
    fn check_restore(&self, store: &Store) -> Result<(), String> {
        if self.knowledge.sources.busy()
            || self.knowledge.runtime.job.is_some()
            || self.knowledge.smart.running
        {
            return Err("正在导入或整理，请在任务结束后恢复备份".into());
        }
        let root = store.root();
        let canonical = winc_config::files::canonicalize(root).unwrap_or_else(|_| root.to_owned());
        if self
            .editor
            .documents
            .iter()
            .filter_map(|d| d.path.as_ref())
            .any(|path| {
                path.starts_with(root)
                    || winc_config::files::canonicalize(path)
                        .is_ok_and(|p| p.starts_with(&canonical))
            })
        {
            return Err("请先保存并关闭此知识库中打开的文档，再恢复备份".into());
        }
        Ok(())
    }

    pub(super) fn k_settings(&mut self, action: Action) -> Result<(), String> {
        match action {
            Action::NewProject => {
                let mut f = Form::new(
                    action,
                    "新建项目",
                    &[("项目名称", ""), ("工作属性", "待确认")],
                    None,
                );
                f.hint =
                    "工作属性可填公司研发、个人研发或待确认。创建后可关联一个或多个工作区。".into();
                f.submit = "创建项目".into();
                self.k_form(f);
            }
            Action::Bind(ref root, id) => {
                let data = &self.knowledge.data;
                let text = binding_preview(data, root, id)?;
                let mut f = Form::new(action, "确认项目关联", &[("影响范围", &text)], Some(0));
                f.version = data.revision;
                f.submit = if id == 0 {
                    "确认解绑"
                } else {
                    "确认关联"
                }
                .into();
                f.hint =
                    "仅影响今后的归属和知识引用。历史日志保留原项目，受影响的文章需要复核。".into();
                self.k_form(f);
            }
            Action::ToggleJob(i) => {
                self.k_change(|s| {
                    let enabled = s.settings.enabled.get_mut(i).ok_or("未知整理任务")?;
                    *enabled = !*enabled;
                    Ok(())
                })?;
            }
            Action::JobTime(i) => {
                let name = JOBS.get(i).ok_or("未知整理任务")?;
                let time = self.knowledge.data.settings.times[i];
                let (label, value) = if i == 0 {
                    ("空闲分钟", time.to_string())
                } else {
                    ("本机时间", format!("{:02}:{:02}", time / 60, time % 60))
                };
                let mut f = Form::new(action, format!("调整{name}时间"), &[(label, &value)], None);
                f.hint = if i == 0 {
                    "以分钟为单位，从会话最后一次活动开始计算。"
                } else {
                    "按本机时间执行，使用 24 小时制，例如 17:30。"
                }
                .into();
                self.k_form(f);
            }
            Action::Run(i) => {
                JOBS.get(i).ok_or("未知整理任务")?;
                self.k_run(Some(i))?;
            }
            Action::Reminder => {
                self.k_change(|s| {
                    s.settings.reminder = !s.settings.reminder;
                    s.settings.dismissed.clear();
                    Ok(())
                })?;
                self.knowledge.reminder = false;
                self.knowledge.runtime.next = None;
            }
            Action::Import(all) => self.knowledge_import(all),
            Action::Backup => {
                let path = self.knowledge_store()?.backup()?;
                let mut f = Form::new(
                    action,
                    "已创建并验证备份",
                    &[("备份文件", &path.to_string_lossy())],
                    Some(0),
                );
                f.hint = "可选中并复制本机备份路径。备份含原始记录与附件，请妥善保管。".into();
                f.submit = "完成".into();
                self.k_form(f);
            }
            Action::Restore => {
                let store = self.knowledge_store()?;
                self.check_restore(&store)?;
                let path = latest_backup(&store);
                let mut f = Form::new(
                    action,
                    "恢复本地备份",
                    &[("备份文件", &path.to_string_lossy()), ("输入恢复", "")],
                    None,
                );
                f.version = self.knowledge.data.revision;
                f.hint = "恢复将替换当前日志、知识库与附件。先自动备份当前数据，再恢复选定的 SQLite 文件。确认继续请输入“恢复”。".into();
                f.submit = "确认恢复".into();
                self.k_form(f);
            }
            _ => return Err("未知设置操作".into()),
        }
        Ok(())
    }

    pub(super) fn k_settings_submit(&mut self, f: &Form) -> Result<(), String> {
        match &f.action {
            Action::Backup => {}
            Action::NewProject => {
                let kind = match f.text(1).trim() {
                    "公司研发" | "公司" => WorkKind::Company,
                    "个人研发" | "个人" => WorkKind::Personal,
                    "待确认" | "" => WorkKind::Unknown,
                    _ => return Err("工作属性请填写公司研发、个人研发或待确认".into()),
                };
                let id = self.k_change(|s| s.add_project(f.text(0), kind))?;
                self.knowledge.project = id;
                self.knowledge.reset_range();
                self.k_page(Page::Projects);
                self.k_message("项目已创建，可以关联当前工作区");
            }
            Action::Bind(root, id) => {
                let aliases = if *id == 0 {
                    Vec::new()
                } else {
                    git_aliases(root)
                };
                self.k_change(|s| {
                    if s.revision != f.version || binding_preview(s, root, *id)? != f.text(0) {
                        return Err("关联范围已变化，请重新打开预览核对".into());
                    }
                    s.bind(root, *id, aliases)
                })?;
                self.knowledge.project = *id;
                self.knowledge.reset_range();
                self.knowledge.runtime.scan = None;
                self.knowledge.runtime.next = None;
                self.k_page(Page::Projects);
                self.k_message("已更新项目关联，历史记录保留原项目");
            }
            Action::JobTime(i) => {
                let value = parse_time(*i, f.text(0))?;
                self.k_change(|s| {
                    *s.settings.times.get_mut(*i).ok_or("未知整理任务")? = value;
                    Ok(())
                })?;
                self.knowledge.runtime.next = None;
                self.k_message("已保存整理时间");
            }
            Action::Restore => {
                if f.text(1).trim() != "恢复" {
                    return Err("请输入“恢复”确认替换当前知识库".into());
                }
                let path = Path::new(f.text(0).trim().trim_matches('"'));
                if !path.is_file() {
                    return Err("请选择有效的 SQLite 备份文件".into());
                }
                let store = self.knowledge_store()?;
                self.check_restore(&store)?;
                if store.revision()? != f.version {
                    return Err("当前数据已更新，请重新打开恢复窗口确认".into());
                }
                store.restore(path)?;
                let k = &mut self.knowledge;
                k.runtime.undo.clear();
                k.opened_versions.clear();
                k.selected.clear();
                k.reader_cache.take();
                k.article = 0;
                k.candidate = 0;
                k.project = 0;
                k.task.clear();
                k.reset_range();
                self.k_load()?;
                self.k_page(Page::Settings);
                self.k_message("已恢复知识库，原数据已另行备份");
            }
            _ => return Err("无法保存当前设置".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_times_distinguish_idle_minutes_from_local_clock() {
        assert_eq!(parse_time(0, "15"), Ok(15));
        assert_eq!(parse_time(1, "17:20"), Ok(1040));
        assert_eq!(parse_time(2, "00:00"), Ok(0));
        assert_eq!(parse_time(3, "23:59"), Ok(1439));
        assert!(parse_time(0, "0").is_err());
        assert!(parse_time(2, "24:00").is_err());
    }
}
