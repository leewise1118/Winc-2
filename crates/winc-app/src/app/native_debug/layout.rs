//! Dock groups are identified by a member tab during moves, since removing
//! the source can change the destination index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DebugView {
    Frames,
    Breakpoints,
    Variables,
    Memory,
    Modules,
    Console,
    Terminal,
}
use DebugView::*;
pub(crate) const VIEWS: [DebugView; 7] = [
    Frames,
    Breakpoints,
    Variables,
    Memory,
    Modules,
    Console,
    Terminal,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DebugDock {
    LeftSidebar,
    RightSidebar,
    BottomPanel,
}
use DebugDock::*;
pub(crate) const DOCKS: [DebugDock; 3] = [LeftSidebar, RightSidebar, BottomPanel];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DebugPaneGroup {
    pub tabs: Vec<DebugView>,
    pub active: usize,
    pub ratio: f32,
}
impl DebugPaneGroup {
    fn new(tabs: Vec<DebugView>) -> Self {
        Self {
            tabs,
            active: 0,
            ratio: 1.0,
        }
    }
    pub fn current(&self) -> DebugView {
        self.tabs[self.active]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DebugLayout {
    pub left: Vec<DebugPaneGroup>,
    pub right: Vec<DebugPaneGroup>,
    pub bottom: Vec<DebugPaneGroup>,
    pub hidden: Vec<DebugView>,
}
impl Default for DebugLayout {
    fn default() -> Self {
        Self {
            left: vec![
                DebugPaneGroup::new(vec![Frames]),
                DebugPaneGroup::new(vec![Breakpoints]),
            ],
            right: vec![],
            bottom: vec![
                DebugPaneGroup::new(vec![Modules, Memory]),
                DebugPaneGroup::new(vec![Variables]),
                DebugPaneGroup::new(vec![Console, Terminal]),
            ],
            hidden: vec![],
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Placement {
    Merge(DebugView),
    Split(DebugDock),
    Hide,
}
impl DebugLayout {
    pub fn sidebar() -> Self {
        let mut l = Self::default();
        l.place(Variables, Placement::Split(LeftSidebar));
        l.left.rotate_right(1);
        for v in [Modules, Memory] {
            l.place(v, Placement::Merge(Console));
        }
        l.select(Console);
        l
    }
    pub fn groups(&self, d: DebugDock) -> &[DebugPaneGroup] {
        match d {
            LeftSidebar => &self.left,
            RightSidebar => &self.right,
            BottomPanel => &self.bottom,
        }
    }
    fn groups_mut(&mut self, d: DebugDock) -> &mut Vec<DebugPaneGroup> {
        match d {
            LeftSidebar => &mut self.left,
            RightSidebar => &mut self.right,
            BottomPanel => &mut self.bottom,
        }
    }
    pub fn locate(&self, v: DebugView) -> Option<(DebugDock, usize, usize)> {
        DOCKS.into_iter().find_map(|d| {
            self.groups(d)
                .iter()
                .enumerate()
                .find_map(|(i, g)| g.tabs.iter().position(|&t| t == v).map(|j| (d, i, j)))
        })
    }
    pub fn select(&mut self, v: DebugView) -> Option<DebugDock> {
        let (d, i, j) = self.locate(v)?;
        self.groups_mut(d)[i].active = j;
        Some(d)
    }
    pub fn place(&mut self, v: DebugView, p: Placement) {
        if let Placement::Merge(target) = p
            && (v == target || self.locate(target).is_none())
        {
            return;
        }
        if let Some((d, i, j)) = self.locate(v) {
            let groups = self.groups_mut(d);
            let g = &mut groups[i];
            g.tabs.remove(j);
            if g.tabs.is_empty() {
                groups.remove(i);
            } else if j < g.active || g.active == g.tabs.len() {
                g.active -= 1;
            }
        } else {
            self.hidden.retain(|t| *t != v);
        }
        match p {
            Placement::Hide => self.hidden.push(v),
            Placement::Split(d) => self.groups_mut(d).push(DebugPaneGroup::new(vec![v])),
            Placement::Merge(target) => {
                let (d, i, _) = self.locate(target).unwrap();
                let g = &mut self.groups_mut(d)[i];
                g.active = g.tabs.len();
                g.tabs.push(v);
            }
        }
    }
    // Position is a fraction of the pair's combined extent.
    pub fn resize(&mut self, d: DebugDock, index: usize, fraction: f32) {
        let groups = self.groups_mut(d);
        if !fraction.is_finite() || index >= groups.len().saturating_sub(1) {
            return;
        }
        let sum = groups[index].ratio + groups[index + 1].ratio;
        let first = sum * fraction.clamp(0.1, 0.9);
        groups[index].ratio = first;
        groups[index + 1].ratio = sum - first;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn move_to_later_group_and_restore_hidden_tab() {
        let mut l = DebugLayout::default();
        l.place(Variables, Placement::Merge(Console));
        assert_eq!(l.bottom[1].current(), Variables);
        l.place(Console, Placement::Hide);
        assert_eq!(l.bottom[1].current(), Variables);
        l.place(Console, Placement::Split(RightSidebar));
        assert!(l.hidden.is_empty());
        assert_eq!(l.right[0].current(), Console);
    }
    #[test]
    fn presets_and_arbitrary_moves_keep_every_view_once() {
        for mut l in [DebugLayout::default(), DebugLayout::sidebar()] {
            for v in VIEWS {
                for p in [
                    Placement::Hide,
                    Placement::Split(RightSidebar),
                    Placement::Merge(Memory),
                    Placement::Split(LeftSidebar),
                ] {
                    l.place(v, p);
                    let mut all = l.hidden.clone();
                    for d in DOCKS {
                        for g in l.groups(d) {
                            assert!(g.active < g.tabs.len());
                            all.extend(&g.tabs);
                        }
                    }
                    assert_eq!(all.len(), VIEWS.len());
                    assert!(VIEWS.iter().all(|v| all.contains(v)));
                }
            }
        }
    }
    #[test]
    fn resize_only_changes_the_adjacent_pair() {
        let mut l = DebugLayout::default();
        l.resize(BottomPanel, 0, 1.2);
        assert!(l.bottom[1].ratio > 0.0);
        assert_eq!(l.bottom[0].ratio + l.bottom[1].ratio, 2.0);
        assert_eq!(l.bottom[2].ratio, 1.0);
    }
}
