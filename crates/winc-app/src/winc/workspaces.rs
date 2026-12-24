//! Native windows own one surface. Background workspaces keep their event address.
use super::*;

impl Winc {
    pub(super) fn refresh_workspace_list(&mut self) {
        let mut entries = self.shared.live_workspaces.borrow_mut();
        let mut changed = false;
        let mut i = 0;
        for slot in &mut self.windows {
            if slot.app.is_settings_window() || slot.app.window.hidden {
                continue;
            }
            if slot.app.window.focused && slot.app.agent_focused() {
                slot.app.conversation.unread = false;
            }
            slot.app.refresh_session_history();
            let path = slot.app.session_path();
            if !entries.get(i).is_some_and(|entry| {
                entry.key == Some(slot.key)
                    && entry.path.as_deref() == path
                    && slot.app.workspace_sessions_match(&entry.sessions)
            }) {
                let entry = WorkspaceEntry {
                    key: Some(slot.key),
                    path: path.map(Path::to_owned),
                    sessions: slot.app.workspace_sessions(),
                };
                if i == entries.len() {
                    entries.push(entry);
                } else {
                    entries[i] = entry;
                }
                changed = true;
            }
            i += 1;
        }
        if changed || entries.len() != i {
            entries.truncate(i);
            drop(entries);
            for slot in &mut self.windows {
                if !slot.parked {
                    slot.app.request_redraw();
                }
            }
        }
    }

    pub(crate) fn open_workspace(&mut self, from: WindowKey, path: &Path) {
        let Some(source) = self.windows.iter().find(|s| s.key == from) else {
            return;
        };
        let host = source.host;
        if let Some(key) = self
            .windows
            .iter()
            .find(|s| s.app.session_path() == Some(path))
            .map(|s| s.key)
            .or_else(|| self.shared.window_with(path, None))
        {
            self.activate(key);
            if let Some(app) = self.by_key(key) {
                app.raise();
            }
            return;
        }
        let Some(template) = self.template.clone() else {
            if let Some(app) = self.by_key(from) {
                app.flash(winc_i18n::t!("cmd-one-off-no-new-window"));
            }
            return;
        };
        let Some(key) = self.create_editor(template, false, false) else {
            return;
        };
        let slot = self.windows.iter_mut().find(|s| s.key == key).unwrap();
        slot.host = host;
        slot.parked = true;
        slot.app.open_folder_now(path);
        self.present(key, true);
        self.activate(key);
        self.refresh_shared();
    }

    pub(super) fn present_workspace(&mut self, key: WindowKey) {
        self.present(key, false);
    }

    fn present(&mut self, key: WindowKey, fresh: bool) {
        let Some(index) = self.windows.iter().position(|s| s.key == key && s.parked) else {
            return;
        };
        let host = self.windows[index].host;
        let Some(owner) = self
            .windows
            .iter()
            .position(|s| s.host == host && !s.parked)
        else {
            return;
        };
        let siblings = self
            .windows
            .iter()
            .any(|s| s.host == host && s.key != key && !s.app.window.hidden);
        let [source, target] = self.windows.get_disjoint_mut([owner, index]).unwrap();
        source.parked = true;
        target.parked = false;
        source
            .app
            .transfer_surface(&mut target.app, fresh, siblings);
    }
}
