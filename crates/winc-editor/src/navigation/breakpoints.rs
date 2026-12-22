//! 源码断点以文档行号（从 0 起）定位。协议层负责在 DAP 行号与文档行号之间换算。
use crate::{Document, Editor};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 用户设置与本次调试会话中的验证状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakpoint {
    /// 源码行号，从 0 起。
    pub line: usize,
    /// 是否向调试器发送。
    pub enabled: bool,
    /// 调试器是否已经确认该位置，仅在当次会话中有效。
    pub verified: bool,
    /// 命中时求值的条件表达式。
    pub condition: Option<String>,
    /// 命中次数的条件。
    pub hit_condition: Option<String>,
    /// 日志点模板。
    pub log_message: Option<String>,
}

impl Breakpoint {
    /// 在指定行创建启用的普通断点。
    pub fn new(line: usize) -> Self {
        Self {
            line,
            enabled: true,
            verified: false,
            condition: None,
            hit_condition: None,
            log_message: None,
        }
    }
}

/// 同一文件中每行至多一个断点，按行号排列。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Breakpoints(Vec<Breakpoint>);

/// 以文档路径为键的断点集合。
pub type BreakpointMap = BTreeMap<PathBuf, Breakpoints>;

impl Breakpoints {
    /// 是否没有断点。
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// 断点数，含已禁用的断点。
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// 按行号遍历断点。
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Breakpoint> {
        self.0.iter()
    }
    fn index(&self, line: usize) -> Result<usize, usize> {
        self.0.binary_search_by_key(&line, |point| point.line)
    }
    /// 查找某行的断点。
    pub fn get(&self, line: usize) -> Option<&Breakpoint> {
        Some(&self.0[self.index(line).ok()?])
    }
    /// 添加或替换同一行的断点。
    pub fn insert(&mut self, point: Breakpoint) {
        match self.index(point.line) {
            Ok(i) => self.0[i] = point,
            Err(i) => self.0.insert(i, point),
        }
    }
    /// 移除某行的断点。
    pub fn remove(&mut self, line: usize) -> Option<Breakpoint> {
        let i = self.index(line).ok()?;
        Some(self.0.remove(i))
    }
    /// 返回切换后是否存在断点。
    pub fn toggle(&mut self, line: usize) -> bool {
        if self.remove(line).is_some() {
            return false;
        }
        self.insert(Breakpoint::new(line));
        true
    }

    /// 从行首插入多行时，原行的断点应随原文一起下移；行内换行则保留在第一段。
    pub(crate) fn edit(&mut self, start: usize, end: usize, delta: isize, whole_lines: bool) {
        let first = if whole_lines { start } else { start + 1 };
        let next = if whole_lines { end } else { end + 1 };
        self.0.retain_mut(|point| {
            if point.line < first {
                return true;
            }
            if point.line < next {
                return false;
            }
            if delta != 0 {
                point.line = point.line.saturating_add_signed(delta);
                point.verified = false;
            }
            true
        });
    }
}

impl Document {
    /// 文档当前的源码断点。
    pub fn breakpoints(&self) -> &Breakpoints {
        &self.breakpoints
    }
    /// 修改文档的源码断点。
    pub fn breakpoints_mut(&mut self) -> &mut Breakpoints {
        &mut self.breakpoints
    }
}

impl Editor {
    /// 按路径查找断点，包括已经关闭或尚未加载的文件。
    pub fn breakpoints_for(&self, path: &Path) -> Option<&Breakpoints> {
        self.documents
            .iter()
            .find(|d| d.path.as_deref() == Some(path) && !d.is_pending() && d.unsupported.is_none())
            .map(Document::breakpoints)
            .or_else(|| self.breakpoints.get(path))
    }

    /// 替换某文件的断点，尚未载入的文件保留到打开时。
    pub fn set_breakpoints(&mut self, path: PathBuf, points: Breakpoints) {
        if let Some(doc) = self
            .documents
            .iter_mut()
            .find(|d| d.path.as_ref() == Some(&path) && !d.is_pending() && d.unsupported.is_none())
        {
            doc.breakpoints = points;
            self.breakpoints.remove(&path);
        } else if points.is_empty() {
            self.breakpoints.remove(&path);
        } else {
            self.breakpoints.insert(path, points);
        }
    }

    /// 返回所有已打开和未打开文件的断点，供会话初始化和保存使用。
    pub fn all_breakpoints(&self) -> BreakpointMap {
        let mut all = self.breakpoints.clone();
        for doc in &self.documents {
            if let Some(path) = &doc.path
                && !doc.breakpoints.is_empty()
            {
                all.insert(path.clone(), doc.breakpoints.clone());
            }
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winc_core::Selection;

    #[test]
    fn breakpoints_move_with_source_and_survive_close() {
        let dir = crate::test_util::scratch("debug-breakpoints");
        let path = crate::canonical_path(&dir).join("main.c");
        std::fs::write(&path, "a\nb\nc\nd\n").unwrap();
        let mut editor = Editor::default();
        let mut points = Breakpoints::default();
        let mut bp = Breakpoint::new(1);
        bp.verified = true;
        bp.condition = Some("n > 0".into());
        points.insert(bp);
        points.toggle(2);
        editor.set_breakpoints(path.clone(), points);
        let index = editor.open_pending(&path);
        assert_eq!(editor.all_breakpoints()[&path].len(), 2);
        assert!(editor.load(index));
        let doc = &mut editor.documents[index];
        let zero = Selection::new(0, 0);
        assert!(doc.replace_text_range(2..2, "x\n".into(), zero));
        let moved = doc.breakpoints().get(2).unwrap();
        assert!(!moved.verified);
        assert_eq!(moved.condition.as_deref(), Some("n > 0"));
        assert!(doc.replace_text_range(8..8, "y\n".into(), zero));
        assert!(doc.breakpoints().get(3).is_some());
        assert!(doc.replace_text_range(4..6, String::new(), zero));
        assert_eq!(doc.breakpoints().len(), 1);
        assert!(doc.breakpoints().get(2).unwrap().condition.is_none());
        editor.close(index);
        assert!(editor.breakpoints_for(&path).unwrap().get(2).is_some());
        let index = editor.open(&path);
        assert!(
            editor.documents[index]
                .breakpoints_mut()
                .remove(2)
                .is_some()
        );
        assert!(editor.all_breakpoints().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn breakpoints_track_first_and_last_line() {
        let mut points = Breakpoints::default();
        assert!(points.toggle(0));
        assert!(points.toggle(1));
        points.edit(0, 1, -1, true);
        assert_eq!(points.len(), 1);
        assert!(points.get(0).is_some());
        points.edit(0, 0, 2, false);
        assert!(!points.toggle(0));
        assert!(points.is_empty());
    }
}
