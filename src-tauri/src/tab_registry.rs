// Design notes: src-tauri/DESIGN-NOTES.md § src/tab_registry.rs
use serde::{Deserialize, Serialize};

pub type ViewId = u32;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub color: String,
    #[serde(rename = "tabIndex")]
    pub tab_index: u32,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct PersistedWorkspace {
    pub id: String,
    pub name: String,
    pub color: String,
    pub tab_index: u32,
}

#[derive(Clone)]
struct Tab {
    id: ViewId,
    url: String,
    title: String,
    pinned: bool,
    live: bool,
    last_active: u64,
    created_at: u64,
    background_creation: bool,
    history: Vec<String>,
    hist_index: usize,
    private: bool,
    workspace_id: String,
}

#[derive(Clone)]
struct ClosedTab {
    url: String,
    title: String,
    position: usize,
    pinned: bool,
}

#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct TabMeta {
    pub id: ViewId,
    pub pinned: bool,
    pub live: bool,
    pub title: String,
    pub url: String,
    pub private: bool,
    #[serde(rename = "workspaceId")]
    pub workspace_id: String,
}
#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct TabsState {
    pub tabs: Vec<TabMeta>,
    #[serde(rename = "activeId")]
    pub active_id: ViewId,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct PersistedTab {
    pub id: ViewId,
    pub url: String,
    pub title: String,
    pub pinned: bool,
    #[serde(default)]
    pub workspace_id: String,
}

fn default_workspace_id() -> String {
    "default".into()
}

const MAX_NAV_HISTORY: usize = 100;

fn trim_history(history: &mut Vec<String>, hist_index: &mut usize) {
    let excess = history.len().saturating_sub(MAX_NAV_HISTORY);
    if excess == 0 {
        return;
    }
    history.drain(..excess);
    *hist_index = hist_index.saturating_sub(excess);
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct PersistedSession {
    pub tabs: Vec<PersistedTab>,
    #[serde(rename = "activeId")]
    pub active_id: ViewId,
    #[serde(rename = "nextId")]
    pub next_id: ViewId,
    #[serde(default)]
    pub workspaces: Vec<PersistedWorkspace>,
    #[serde(default = "default_workspace_id")]
    pub active_workspace_id: String,
}

pub struct CloseOutcome {
    pub closed_live: bool,
    pub spawn: Option<(ViewId, String)>,
}

pub struct Registry {
    tabs: Vec<Tab>,
    active_id: ViewId,
    closed_stack: Vec<ClosedTab>,
    next_id: ViewId,
    home_url: String,
    workspaces: Vec<Workspace>,
    active_workspace_id: String,
}

impl Registry {
    pub fn new(home_url: String) -> Self {
        Registry {
            tabs: vec![Tab {
                id: 1,
                url: home_url.clone(),
                title: String::new(),
                pinned: false,
                live: true,
                last_active: 0,
                created_at: 0,
                background_creation: false,
                history: vec![home_url.clone()],
                hist_index: 0,
                private: false,
                workspace_id: "default".into(),
            }],
            active_id: 1,
            closed_stack: Vec::new(),
            next_id: 2,
            home_url,
            workspaces: vec![Workspace {
                id: "default".into(),
                name: "General".into(),
                color: "slate".into(),
                tab_index: 0,
            }],
            active_workspace_id: "default".into(),
        }
    }

    pub fn restore(session: PersistedSession, home_url: String) -> Self {
        if session.tabs.is_empty() {
            return Self::new(home_url);
        }
        let active_id = session.active_id;
        let max_id = session.tabs.iter().map(|t| t.id).max().unwrap_or(0);
        let tabs = session
            .tabs
            .into_iter()
            .map(|p| Tab {
                history: vec![p.url.clone()],
                hist_index: 0,
                id: p.id,
                url: p.url,
                title: p.title,
                pinned: p.pinned,
                live: p.id == active_id,
                last_active: 0,
                private: false,
                created_at: 1,
                background_creation: false,
                workspace_id: if p.workspace_id.is_empty() {
                    "default".into()
                } else {
                    p.workspace_id
                },
            })
            .collect();

        let (workspaces, active_workspace_id) = if session.workspaces.is_empty() {
            (
                vec![Workspace {
                    id: "default".into(),
                    name: "General".into(),
                    color: "slate".into(),
                    tab_index: 0,
                }],
                "default".into(),
            )
        } else {
            (
                session
                    .workspaces
                    .into_iter()
                    .map(|pw| Workspace {
                        id: pw.id,
                        name: pw.name,
                        color: pw.color,
                        tab_index: pw.tab_index,
                    })
                    .collect(),
                session.active_workspace_id,
            )
        };

        let mut r = Registry {
            tabs,
            active_id,
            closed_stack: Vec::new(),
            next_id: session
                .next_id
                .max(max_id.checked_add(1).unwrap_or(ViewId::MAX)),
            home_url,
            workspaces,
            active_workspace_id,
        };
        if r.idx(active_id).is_none() {
            r.active_id = r.tabs[0].id;
            r.tabs[0].live = true;
        }
        r.resort_pinned();
        r
    }

    fn idx(&self, id: ViewId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn resort_pinned(&mut self) {
        self.tabs.sort_by_key(|t| !t.pinned);
    }

    pub fn active_id(&self) -> ViewId {
        self.active_id
    }

    pub fn all_ids(&self) -> Vec<ViewId> {
        self.tabs.iter().filter(|t| t.live).map(|t| t.id).collect()
    }

    pub fn url_of(&self, id: ViewId) -> Option<&str> {
        self.idx(id).map(|i| self.tabs[i].url.as_str())
    }

    pub fn tabs_state(&self) -> TabsState {
        TabsState {
            tabs: self
                .tabs
                .iter()
                .filter(|t| t.workspace_id == self.active_workspace_id)
                .map(|t| TabMeta {
                    id: t.id,
                    pinned: t.pinned,
                    live: t.live,
                    title: t.title.clone(),
                    url: t.url.clone(),
                    private: t.private,
                    workspace_id: t.workspace_id.clone(),
                })
                .collect(),
            active_id: self.active_id,
        }
    }

    pub fn set_title(&mut self, id: ViewId, title: String) {
        if let Some(i) = self.idx(id) {
            self.tabs[i].title = title;
        }
    }

    pub fn to_persisted(&self) -> PersistedSession {
        PersistedSession {
            tabs: self
                .tabs
                .iter()
                .filter(|t| !t.private)
                .map(|t| PersistedTab {
                    id: t.id,
                    url: t.url.clone(),
                    title: t.title.clone(),
                    pinned: t.pinned,
                    workspace_id: self.tab_workspace_id(t.id).unwrap_or_default(),
                })
                .collect(),
            active_id: self.active_id,
            next_id: self.next_id,
            workspaces: self
                .workspaces
                .iter()
                .map(|ws| PersistedWorkspace {
                    id: ws.id.clone(),
                    name: ws.name.clone(),
                    color: ws.color.clone(),
                    tab_index: ws.tab_index,
                })
                .collect(),
            active_workspace_id: self.active_workspace_id.clone(),
        }
    }

    fn alloc_tab_id(&mut self) -> ViewId {
        let mut candidate = if self.next_id == 0 { 1 } else { self.next_id };
        for _ in 0..=self.tabs.len() {
            if !self.tabs.iter().any(|t| t.id == candidate) {
                self.next_id = candidate.wrapping_add(1);
                return candidate;
            }
            candidate = if candidate == ViewId::MAX {
                1
            } else {
                candidate + 1
            };
        }
        panic!("tab registry holds every id: refusing to hand out a duplicate");
    }

    pub fn create(
        &mut self,
        url: Option<String>,
        background: bool,
        now_ms: u64,
    ) -> (ViewId, String) {
        self.create_private(url, background, now_ms, false)
    }

    pub fn create_private(
        &mut self,
        url: Option<String>,
        background: bool,
        now_ms: u64,
        private: bool,
    ) -> (ViewId, String) {
        let id = self.alloc_tab_id();
        let url = url.unwrap_or_else(|| self.home_url.clone());
        self.tabs.push(Tab {
            id,
            url: url.clone(),
            title: String::new(),
            pinned: false,
            live: !background,
            last_active: now_ms,
            created_at: now_ms,
            background_creation: background,
            history: vec![url.clone()],
            hist_index: 0,
            private,
            workspace_id: String::new(),
        });
        self.assign_tab_to_active(id);
        if !background {
            if let Some(i) = self.idx(self.active_id) {
                self.tabs[i].last_active = now_ms;
            }
            self.active_id = id;
        }
        (id, url)
    }

    pub fn is_private(&self, id: ViewId) -> Option<bool> {
        self.idx(id).map(|i| self.tabs[i].private)
    }

    pub fn mark_spawn_failed(&mut self, id: ViewId) -> bool {
        let Some(i) = self.idx(id) else { return false };
        let was_live = self.tabs[i].live;
        self.tabs[i].live = false;
        was_live
    }

    #[cfg_attr(target_os = "android", allow(dead_code))]
    pub fn is_background_tab(&self, id: ViewId) -> bool {
        self.idx(id)
            .map(|i| self.tabs[i].background_creation)
            .unwrap_or(false)
    }

    pub fn activate(&mut self, id: ViewId, now_ms: u64) -> Option<String> {
        if id == self.active_id {
            return None;
        }
        let i = self.idx(id)?;
        if let Some(prev_i) = self.idx(self.active_id) {
            self.tabs[prev_i].last_active = now_ms;
        }
        self.active_id = id;
        let tab = &mut self.tabs[i];
        let was_background = tab.background_creation;
        tab.last_active = now_ms;
        if was_background {
            tab.background_creation = false;
        }
        if tab.live {
            None
        } else {
            tab.live = true;
            Some(tab.url.clone())
        }
    }

    pub fn close(&mut self, id: ViewId, now_ms: u64) -> CloseOutcome {
        let Some(i) = self.idx(id) else {
            return CloseOutcome {
                closed_live: false,
                spawn: None,
            };
        };
        let t = self.tabs.remove(i);
        if !t.private {
            self.closed_stack.push(ClosedTab {
                url: t.url.clone(),
                title: t.title.clone(),
                position: i,
                pinned: t.pinned,
            });
        }
        if self.tabs.is_empty() {
            let (nid, nurl) = self.create(None, false, now_ms);
            return CloseOutcome {
                closed_live: t.live,
                spawn: Some((nid, nurl)),
            };
        }
        if id == self.active_id {
            let ni = i.min(self.tabs.len() - 1);
            self.active_id = self.tabs[ni].id;
            if !self.tabs[ni].live {
                self.tabs[ni].live = true;
                let url = self.tabs[ni].url.clone();
                return CloseOutcome {
                    closed_live: t.live,
                    spawn: Some((self.active_id, url)),
                };
            }
        }
        CloseOutcome {
            closed_live: t.live,
            spawn: None,
        }
    }

    pub fn set_pinned(&mut self, id: ViewId, pinned: bool) {
        if let Some(i) = self.idx(id) {
            self.tabs[i].pinned = pinned;
        }
        self.resort_pinned();
    }

    pub fn reorder(&mut self, ids: &[ViewId]) {
        let mut next: Vec<Tab> = Vec::with_capacity(self.tabs.len());
        for id in ids {
            if let Some(pos) = self.tabs.iter().position(|t| t.id == *id) {
                next.push(self.tabs.remove(pos));
            }
        }
        next.append(&mut self.tabs);
        self.tabs = next;
        self.resort_pinned();
    }

    pub fn record_nav(&mut self, id: ViewId, url: &str) {
        if let Some(i) = self.idx(id) {
            let t = &mut self.tabs[i];
            if t.history.get(t.hist_index).map(String::as_str) == Some(url) {
                return;
            }
            t.history.truncate(t.hist_index + 1);
            t.history.push(url.to_string());
            t.hist_index = t.history.len() - 1;
            trim_history(&mut t.history, &mut t.hist_index);
            t.url = url.to_string();
        }
    }

    pub fn can_go_back(&self, id: ViewId) -> bool {
        self.idx(id)
            .map(|i| self.tabs[i].hist_index > 0)
            .unwrap_or(false)
    }

    pub fn can_go_forward(&self, id: ViewId) -> bool {
        self.idx(id)
            .map(|i| {
                let t = &self.tabs[i];
                t.hist_index + 1 < t.history.len()
            })
            .unwrap_or(false)
    }

    pub fn go_back(&mut self, id: ViewId) -> Option<String> {
        let i = self.idx(id)?;
        let t = &mut self.tabs[i];
        if t.hist_index == 0 {
            return None;
        }
        t.hist_index -= 1;
        t.url = t.history[t.hist_index].clone();
        Some(t.url.clone())
    }

    pub fn go_forward(&mut self, id: ViewId) -> Option<String> {
        let i = self.idx(id)?;
        let t = &mut self.tabs[i];
        if t.hist_index + 1 >= t.history.len() {
            return None;
        }
        t.hist_index += 1;
        t.url = t.history[t.hist_index].clone();
        Some(t.url.clone())
    }

    pub fn sweep_idle(
        &mut self,
        now_ms: u64,
        timeout_ms: u64,
        background_timeout_ms: u64,
        aggressive_threshold: usize,
    ) -> Vec<ViewId> {
        let mut to_close = Vec::new();
        let active = self.active_id;
        let (eff_timeout, eff_bg_timeout) = if self.tabs.len() > aggressive_threshold {
            (
                timeout_ms.saturating_div(2),
                background_timeout_ms.saturating_div(2),
            )
        } else {
            (timeout_ms, background_timeout_ms)
        };
        for t in self.tabs.iter_mut() {
            if t.id == active || t.pinned || t.private {
                continue;
            }
            let expired = if t.background_creation {
                now_ms.saturating_sub(t.created_at) >= eff_bg_timeout
            } else {
                eff_timeout != 0 && now_ms.saturating_sub(t.last_active) >= eff_timeout
            };
            if expired {
                t.live = false;
                to_close.push(t.id);
            }
        }
        to_close
    }

    pub fn reopen_closed(&mut self, now_ms: u64) -> Option<(ViewId, String)> {
        let c = self.closed_stack.pop()?;
        let id = self.alloc_tab_id();
        let pos = c.position.min(self.tabs.len());
        self.tabs.insert(
            pos,
            Tab {
                id,
                url: c.url.clone(),
                title: c.title,
                pinned: c.pinned,
                live: true,
                last_active: now_ms,
                created_at: now_ms,
                background_creation: false,
                history: vec![c.url.clone()],
                hist_index: 0,
                private: false,
                workspace_id: String::new(),
            },
        );
        self.assign_tab_to_active(id);
        if let Some(i) = self.idx(self.active_id) {
            self.tabs[i].last_active = now_ms;
        }
        self.active_id = id;
        self.resort_pinned();
        Some((id, c.url))
    }

    pub fn workspace_list(&self) -> Vec<Workspace> {
        self.workspaces.clone()
    }

    pub fn active_workspace_id(&self) -> &str {
        &self.active_workspace_id
    }

    fn alloc_workspace_id(&self) -> String {
        let max_num = self
            .workspaces
            .iter()
            .filter_map(|ws| ws.id.strip_prefix("ws-"))
            .filter_map(|s| s.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        let mut n = max_num.wrapping_add(1);
        for _ in 0..=self.workspaces.len() {
            let id = format!("ws-{n}");
            if !self.workspaces.iter().any(|w| w.id == id) {
                return id;
            }
            n = if n == u32::MAX { 1 } else { n + 1 };
        }
        panic!("workspace list holds every id: refusing to hand out a duplicate");
    }

    pub fn create_workspace(&mut self, name: &str, color: &str) -> Workspace {
        let id = self.alloc_workspace_id();
        let ws = Workspace {
            id: id.clone(),
            name: name.to_string(),
            color: color.to_string(),
            tab_index: self.workspaces.len() as u32,
        };
        self.workspaces.push(ws.clone());
        ws
    }

    pub fn switch_workspace(&mut self, id: &str) -> bool {
        if self.workspaces.iter().any(|ws| ws.id == id) {
            self.active_workspace_id = id.to_string();
            true
        } else {
            false
        }
    }

    pub fn rename_workspace(&mut self, id: &str, name: &str) -> Option<Workspace> {
        self.workspaces.iter_mut().find(|ws| ws.id == id).map(|ws| {
            ws.name = name.to_string();
            ws.clone()
        })
    }

    pub fn set_workspace_color(&mut self, id: &str, color: &str) -> Option<Workspace> {
        self.workspaces.iter_mut().find(|ws| ws.id == id).map(|ws| {
            ws.color = color.to_string();
            ws.clone()
        })
    }

    pub fn remove_workspace(&mut self, id: &str) -> bool {
        if id == "default" {
            return false;
        }
        if self.workspaces.len() <= 1 {
            return false;
        }
        for tab in self.tabs.iter_mut() {
            if tab.workspace_id == id {
                tab.workspace_id = "default".into();
            }
        }
        self.workspaces.retain(|ws| ws.id != id);
        if self.active_workspace_id == id {
            self.active_workspace_id = "default".into();
        }
        true
    }

    pub fn reorder_workspaces(&mut self, ids: &[String]) {
        let mut reordered: Vec<Workspace> = Vec::new();
        for id in ids {
            if let Some(pos) = self.workspaces.iter().position(|ws| &ws.id == id) {
                reordered.push(self.workspaces.remove(pos));
            }
        }
        reordered.append(&mut self.workspaces);
        self.workspaces = reordered;
    }

    pub fn assign_tab_to_active(&mut self, tab_id: ViewId) {
        if let Some(i) = self.idx(tab_id) {
            self.tabs[i].workspace_id = self.active_workspace_id.clone();
        }
    }

    pub fn tab_workspace_id(&self, tab_id: ViewId) -> Option<String> {
        self.idx(tab_id).map(|i| self.tabs[i].workspace_id.clone())
    }
}

#[cfg(test)]
impl Registry {
    fn discard_for_test(&mut self, id: ViewId) {
        let i = self.idx(id).unwrap();
        self.tabs[i].live = false;
    }
}

#[cfg(test)]
mod tests;
