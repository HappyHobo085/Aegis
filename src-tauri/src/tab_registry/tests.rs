
use super::*;

fn reg() -> Registry {
    Registry::new("https://home.test/".into())
}

#[test]
fn new_has_one_active_home_tab() {
    let r = reg();
    let s = r.tabs_state();
    assert_eq!(s.tabs.len(), 1);
    assert_eq!(s.active_id, s.tabs[0].id);
    assert!(s.tabs[0].live);
    assert_eq!(r.url_of(s.active_id), Some("https://home.test/"));
}

#[test]
fn persist_round_trips() {
    let mut r = reg();
    r.create(Some("https://a.test/".into()), false, 0);
    let p = r.to_persisted();
    let r2 = Registry::restore(p, "https://home.test/".into());
    let s = r2.tabs_state();
    assert_eq!(s.tabs.len(), 2);
    assert!(s.tabs.iter().find(|t| t.id == s.active_id).unwrap().live);
    assert!(s
        .tabs
        .iter()
        .filter(|t| t.id != s.active_id)
        .all(|t| !t.live));
}

#[test]
fn restore_empty_falls_back_to_one_home_tab() {
    let r = Registry::restore(PersistedSession::default(), "https://home.test/".into());
    assert_eq!(r.tabs_state().tabs.len(), 1);
}

#[test]
fn create_foreground_changes_active() {
    let mut r = reg();
    let (b, _) = r.create(Some("https://b.test/".into()), false, 1234);
    assert_eq!(r.active_id(), b);
}

#[test]
fn create_background_keeps_active() {
    let mut r = reg();
    let before = r.active_id();
    let (b, _) = r.create(Some("https://b.test/".into()), true, 1234);
    assert_eq!(r.active_id(), before);
    assert_ne!(b, before);
}

#[test]
fn restore_with_unknown_active_id_falls_back_to_first_tab() {
    let session = PersistedSession {
        tabs: vec![
            PersistedTab {
                id: 5,
                url: "https://a.test/".into(),
                title: String::new(),
                pinned: false,
                workspace_id: String::new(),
            },
            PersistedTab {
                id: 6,
                url: "https://b.test/".into(),
                title: String::new(),
                pinned: false,
                workspace_id: String::new(),
            },
        ],
        active_id: 999,
        next_id: 7,
        workspaces: Vec::new(),
        active_workspace_id: "default".into(),
    };
    let r = Registry::restore(session, "https://home.test/".into());
    let s = r.tabs_state();
    assert_eq!(s.active_id, s.tabs[0].id);
    assert!(s.tabs.iter().find(|t| t.id == s.active_id).unwrap().live);
}

#[test]
fn url_of_unknown_id_is_none() {
    let r = reg();
    assert_eq!(r.url_of(999), None);
}

#[test]
fn activate_live_tab_needs_no_spawn() {
    let mut r = reg();
    let (b, _) = r.create(Some("https://b.test/".into()), false, 0);
    assert_eq!(r.activate(1, 10), None);
    assert_eq!(r.active_id(), 1);
    let _ = b;
}

#[test]
fn activating_discarded_tab_returns_its_url_to_spawn() {
    let mut r = reg();
    let (b, _) = r.create(Some("https://b.test/".into()), false, 0);
    r.activate(1, 5);
    r.discard_for_test(b);
    let url = r.activate(b, 20);
    assert_eq!(url.as_deref(), Some("https://b.test/"));
    assert_eq!(r.active_id(), b);
}

#[test]
fn closing_active_activates_a_neighbor() {
    let mut r = reg();
    let (b, _) = r.create(None, false, 0);
    let out = r.close(b, 0);
    assert!(out.closed_live);
    assert!(out.spawn.is_none());
    assert_eq!(r.active_id(), 1);
    assert_eq!(r.tabs_state().tabs.len(), 1);
}

#[test]
fn closing_the_last_tab_creates_a_fresh_home_tab() {
    let mut r = reg();
    let out = r.close(1, 0);
    let s = r.tabs_state();
    assert_eq!(s.tabs.len(), 1);
    assert!(out.spawn.is_some());
    assert_eq!(out.spawn.unwrap().0, s.active_id);
}

#[test]
fn reopen_restores_the_last_closed_tab_as_active() {
    let mut r = reg();
    let (b, _) = r.create(Some("https://b.test/".into()), false, 0);
    r.close(b, 0);
    let (id, url) = r.reopen_closed(0).unwrap();
    assert_eq!(url, "https://b.test/");
    assert_eq!(r.active_id(), id);
}

#[test]
fn closing_a_background_tab_keeps_active_and_needs_no_spawn() {
    let mut r = reg();
    let (b, _) = r.create(None, false, 0);
    r.activate(1, 5);
    let out = r.close(b, 10);
    assert_eq!(r.active_id(), 1);
    assert!(out.spawn.is_none());
    assert!(out.closed_live);
    assert_eq!(r.tabs_state().tabs.len(), 1);
}

#[test]
fn activating_the_current_tab_is_a_noop() {
    let mut r = reg();
    assert_eq!(r.activate(1, 5), None);
    assert_eq!(r.active_id(), 1);
}

#[test]
fn reopen_on_empty_stack_returns_none() {
    let mut r = reg();
    assert!(r.reopen_closed(0).is_none());
}

#[test]
fn closing_active_respawns_a_discarded_neighbor() {
    let mut r = reg();
    let (b, _) = r.create(None, false, 0);
    r.discard_for_test(1);
    let out = r.close(b, 10);
    assert_eq!(r.active_id(), 1);
    let (sid, _surl) = out.spawn.expect("discarded neighbor must be respawned");
    assert_eq!(sid, 1);
}

#[test]
fn pinning_moves_the_tab_to_the_front() {
    let mut r = reg();
    let (b, _) = r.create(None, false, 0);
    r.set_pinned(b, true);
    assert_eq!(r.tabs_state().tabs[0].id, b);
    assert!(r.tabs_state().tabs[0].pinned);
}

#[test]
fn reorder_respects_given_order_but_keeps_pinned_first() {
    let mut r = reg();
    let (b, _) = r.create(None, false, 0);
    let (c, _) = r.create(None, false, 0);
    r.set_pinned(c, true);
    r.reorder(&[b, 1, c]);
    let ids: Vec<ViewId> = r.tabs_state().tabs.iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![c, b, 1]);
}

#[test]
fn sweep_discards_idle_background_tabs_only() {
    let mut r = reg();
    let (b, _) = r.create(None, false, 0);
    let victims = r.sweep_idle(60_000, 30_000, 30_000, 20);
    assert_eq!(victims, vec![1]);
    assert!(!r.tabs_state().tabs.iter().find(|t| t.id == 1).unwrap().live);
    assert!(r.tabs_state().tabs.iter().find(|t| t.id == b).unwrap().live);
}

#[test]
fn sweep_exempts_active_and_pinned() {
    let mut r = reg();
    let (_b, _) = r.create(None, false, 0);
    r.set_pinned(1, true);
    let victims = r.sweep_idle(999_999, 1, 30_000, 20);
    assert!(victims.is_empty());
}

#[test]
fn sweep_timeout_zero_disables() {
    let mut r = reg();
    let _ = r.create(None, false, 0);
    assert!(r.sweep_idle(u64::MAX, 0, 30_000, 20).is_empty());
}

#[test]
fn sweep_exempts_private_tabs() {
    let mut r = reg();
    let (p, _) = r.create_private(None, true, 0, true);
    let (_n, _) = r.create_private(None, false, 0, false);
    let victims = r.sweep_idle(999_999, 1, 30_000, 20);
    assert!(victims.contains(&1));
    assert!(
        !victims.contains(&p),
        "a private tab must never be discarded"
    );
}

#[test]
fn sweep_keeps_recently_active_tabs() {
    let mut r = reg();
    let (_b, _) = r.create(None, false, 50_000);
    let victims = r.sweep_idle(60_000, 30_000, 30_000, 20);
    assert!(victims.is_empty());
}

#[test]
fn a_swept_tab_keeps_its_row_and_respawns_on_activation() {
    let mut r = reg();
    let (b, b_url) = r.create(Some("https://b.test/".into()), false, 0);
    r.activate(1, 0);

    let victims = r.sweep_idle(60_000, 30_000, 30_000, 20);
    assert_eq!(victims, vec![b]);

    let state = r.tabs_state();
    let row = state
        .tabs
        .iter()
        .find(|t| t.id == b)
        .expect("a swept tab must keep its registry row");
    assert!(!row.live, "a swept tab must be marked non-live");
    assert_eq!(row.url, b_url, "the row must keep its url for the respawn");

    assert_eq!(
        r.activate(b, 60_000),
        Some(b_url),
        "activating a swept tab must ask the caller to respawn its webview"
    );
    assert!(
        r.tabs_state().tabs.iter().find(|t| t.id == b).unwrap().live,
        "the respawned tab is live again"
    );
}

#[test]
fn nav_history_tracks_back_forward() {
    let mut r = reg();
    r.record_nav(1, "https://a.test/");
    r.record_nav(1, "https://b.test/");
    assert!(r.can_go_back(1));
    assert!(!r.can_go_forward(1));
    assert_eq!(r.go_back(1), Some("https://a.test/".to_string()));
    assert_eq!(r.url_of(1), Some("https://a.test/"));
    assert!(r.can_go_back(1));
    assert!(r.can_go_forward(1));
    r.record_nav(1, "https://a.test/");
    assert!(r.can_go_forward(1));
    assert_eq!(r.go_forward(1), Some("https://b.test/".to_string()));
    r.record_nav(1, "https://c.test/");
    assert!(!r.can_go_forward(1));
}

#[test]
fn go_back_forward_at_ends_return_none() {
    let mut r = reg();
    assert_eq!(r.go_back(1), None);
    assert_eq!(r.go_forward(1), None);
}

#[test]
fn a_long_navigation_run_drops_the_oldest_steps_and_never_the_current_page() {
    let mut r = reg();
    let total = MAX_NAV_HISTORY + 40;
    for i in 0..total {
        r.record_nav(1, &format!("https://n{i}.test/"));
    }
    let current = format!("https://n{}.test/", total - 1);
    assert_eq!(r.url_of(1), Some(current.as_str()));
    let kept = r.tabs.iter().find(|t| t.id == 1).unwrap().history.len();
    assert_eq!(
        kept, MAX_NAV_HISTORY,
        "the stack must stop growing at the cap"
    );
    let oldest_kept = format!("https://n{}.test/", total - MAX_NAV_HISTORY);
    assert!(
        r.can_go_back(1),
        "a capped stack is still walkable backwards"
    );
    assert_eq!(
        r.go_back(1),
        Some(format!("https://n{}.test/", total - 2)),
        "one step back lands on the page immediately before the current one"
    );
    assert_eq!(
        r.go_forward(1),
        Some(format!("https://n{}.test/", total - 1)),
        "and forward returns to the current page"
    );
    let mut walked = vec![r.url_of(1).unwrap().to_string()];
    while let Some(u) = r.go_back(1) {
        walked.push(u);
    }
    assert_eq!(
        walked.len(),
        MAX_NAV_HISTORY,
        "every kept entry stays reachable"
    );
    assert_eq!(
        walked[walked.len() - 1],
        oldest_kept,
        "the walk ends on the OLDEST survivor, and home is gone"
    );
    assert!(
        walked.iter().all(|u| u.starts_with("https://n")),
        "no entry older than the cap survived the trim"
    );
}

#[test]
fn trimming_past_the_cap_keeps_the_index_on_the_same_entry() {
    let mut r = reg();
    for i in 0..MAX_NAV_HISTORY {
        r.record_nav(1, &format!("https://n{i}.test/"));
    }
    assert_eq!(
        r.tabs.iter().find(|t| t.id == 1).unwrap().hist_index,
        MAX_NAV_HISTORY - 1
    );
    r.go_back(1);
    r.go_back(1);
    let before = r.url_of(1).unwrap().to_string();
    r.record_nav(1, "https://fresh.test/");
    let t = r.tabs.iter().find(|t| t.id == 1).unwrap();
    assert_eq!(
        t.hist_index,
        t.history.len() - 1,
        "the index is the current page"
    );
    assert_eq!(t.url, "https://fresh.test/");
    assert_eq!(r.go_back(1), Some(before));
}

#[test]
fn tabs_state_carries_title_and_url() {
    let mut r = reg();
    r.record_nav(1, "https://a.test/");
    r.set_title(1, "Alpha".into());
    let meta = &r.tabs_state().tabs[0];
    assert_eq!(meta.url, "https://a.test/");
    assert_eq!(meta.title, "Alpha");
}

#[test]
fn create_private_tab_is_marked_private() {
    let mut r = reg();
    let (id, _) = r.create_private(Some("https://x.test/".into()), false, 0, true);
    let meta = r
        .tabs_state()
        .tabs
        .iter()
        .find(|t| t.id == id)
        .cloned()
        .unwrap();
    assert!(meta.private, "a private tab must report private=true");
    let (n, _) = r.create_private(None, true, 0, false);
    assert!(
        !r.tabs_state()
            .tabs
            .iter()
            .find(|t| t.id == n)
            .unwrap()
            .private
    );
}

#[test]
fn private_tabs_are_excluded_from_persisted_session() {
    let mut r = reg();
    r.create_private(Some("https://normal.test/".into()), true, 0, false);
    let (p, _) = r.create_private(Some("https://secret.test/".into()), true, 0, true);
    let session = r.to_persisted();
    assert!(
        session.tabs.iter().all(|t| t.id != p),
        "the private tab must not be persisted"
    );
    assert_eq!(session.tabs.len(), 2, "only the two normal tabs persist");
    assert!(session.next_id > p);
    let r2 = Registry::restore(session, "https://home.test/".into());
    let s2 = r2.tabs_state();
    assert!(
        s2.tabs.iter().all(|t| t.id != p),
        "restored session must not contain the private tab"
    );
}

#[test]
fn is_private_reads_the_flag() {
    let mut r = reg();
    let (p, _) = r.create_private(None, true, 0, true);
    assert_eq!(r.is_private(p), Some(true));
    assert_eq!(r.is_private(1), Some(false));
    assert_eq!(r.is_private(9999), None);
}

#[test]
fn sweep_discards_background_never_activated_tabs_after_30_seconds() {
    let mut r = reg();
    let (bg_id, _) = r.create(Some("https://background.test/".into()), true, 0);
    let victims = r.sweep_idle(31000, 0, 30_000, 20);
    assert_eq!(victims, vec![bg_id]);
    assert!(
        !r.tabs_state()
            .tabs
            .iter()
            .find(|t| t.id == bg_id)
            .unwrap()
            .live
    );
    assert!(r.tabs_state().tabs.iter().find(|t| t.id == 1).unwrap().live);
}

#[test]
fn sweep_aggressive_threshold_halves_timeouts() {
    let mut r = reg();
    let (b1, _) = r.create(Some("https://b1.test/".into()), true, 1000);
    let (b2, _) = r.create(Some("https://b2.test/".into()), true, 1000);
    let (_b3, _) = r.create(Some("https://b3.test/".into()), true, 1000);
    let victims = r.sweep_idle(6000, 20000, 10000, 3);
    assert!(
        victims.contains(&b1),
        "b1 (bg, age 5000) must be swept when effective bg timeout is 5000"
    );
    assert!(
        victims.contains(&b2),
        "b2 (bg, age 5000) must be swept when effective bg timeout is 5000"
    );
}

#[test]
fn sweep_below_threshold_uses_full_timeouts() {
    let mut r = reg();
    let (b1, _) = r.create(Some("https://b1.test/".into()), true, 1000);
    let (_b2, _) = r.create(Some("https://b2.test/".into()), true, 1000);
    let victims = r.sweep_idle(6000, 20000, 10000, 5);
    assert!(
        !victims.contains(&b1),
        "b1 must NOT be swept when below the threshold (full timeout applies)"
    );
}

#[test]
fn restored_tabs_are_never_private() {
    let session = PersistedSession {
        tabs: vec![PersistedTab {
            id: 5,
            url: "https://a.test/".into(),
            title: String::new(),
            pinned: false,
            workspace_id: String::new(),
        }],
        active_id: 5,
        next_id: 6,
        workspaces: Vec::new(),
        active_workspace_id: "default".into(),
    };
    let r = Registry::restore(session, "https://home.test/".into());
    assert!(r.tabs_state().tabs.iter().all(|t| !t.private));
}

#[test]
fn closing_a_private_tab_does_not_push_to_reopen_stack() {
    let mut r = reg();
    let (p, _) = r.create_private(Some("https://secret.test/".into()), true, 0, true);
    r.close(p, 0);
    assert!(
        r.reopen_closed(0).is_none(),
        "closing a private tab must NOT push it to the reopen stack"
    );
    let (b, _) = r.create(Some("https://b.test/".into()), false, 0);
    r.close(b, 0);
    let result = r.reopen_closed(0);
    assert!(
        result.is_some(),
        "a normal closed tab must still be reopenable after a private close"
    );
    assert_eq!(result.unwrap().1, "https://b.test/");
}

#[test]
fn active_private_tab_restore_falls_back_to_valid_active_id() {
    let mut r = reg();
    r.create_private(Some("https://normal.test/".into()), true, 0, false);
    let (p, _) = r.create_private(Some("https://secret.test/".into()), false, 0, true);
    assert_eq!(
        r.active_id(),
        p,
        "private tab must be active before persisting"
    );
    let session = r.to_persisted();
    assert!(
        session.tabs.iter().all(|t| t.id != p),
        "private tab must be absent from the persisted tab list"
    );
    let r2 = Registry::restore(session, "https://home.test/".into());
    let s2 = r2.tabs_state();
    assert!(
        s2.tabs.iter().all(|t| t.id != p),
        "restored session must not contain the private tab"
    );
    assert_ne!(
        s2.active_id, p,
        "active_id after restore must not point to the dropped private tab"
    );
    assert!(
        s2.tabs.iter().any(|t| t.id == s2.active_id),
        "the fallback active_id must exist in the restored tab list"
    );
}

mod workspace_tests {
    use super::*;

    #[test]
    fn default_workspace_exists_on_new() {
        let r = Registry::new("https://home.test/".into());
        let ws = r.workspace_list();
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].id, "default");
        assert_eq!(ws[0].name, "General");
        assert_eq!(ws[0].color, "slate");
        assert_eq!(r.active_workspace_id(), "default");
    }

    #[test]
    fn create_workspace_adds_to_list() {
        let mut r = Registry::new("https://home.test/".into());
        let ws = r.create_workspace("Work", "blue");
        let list = r.workspace_list();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|w| w.id == ws.id && w.name == "Work"));
        assert_eq!(ws.color, "blue");
    }

    #[test]
    fn switch_workspace_filters_tabs() {
        let mut r = Registry::new("https://home.test/".into());
        let ws1 = r.create_workspace("Work", "blue");
        let ws1_id = ws1.id.clone();
        r.switch_workspace(&ws1_id);
        r.create(Some("https://work.test/".into()), false, 0);

        r.switch_workspace("default");
        let state = r.tabs_state();
        assert_eq!(state.tabs.len(), 1, "only default workspace tabs shown");
        assert_eq!(state.tabs[0].url, "https://home.test/");

        r.switch_workspace(&ws1_id);
        let state = r.tabs_state();
        assert_eq!(state.tabs.len(), 1, "only work workspace tabs shown");
        assert_eq!(state.tabs[0].url, "https://work.test/");
    }

    #[test]
    fn rename_workspace() {
        let mut r = Registry::new("https://home.test/".into());
        let ws = r.rename_workspace("default", "Home");
        assert!(ws.is_some());
        assert_eq!(ws.unwrap().name, "Home");
        let list = r.workspace_list();
        assert_eq!(list[0].name, "Home");
        assert!(r.rename_workspace("nonexistent", "Nope").is_none());
    }

    #[test]
    fn set_workspace_color() {
        let mut r = Registry::new("https://home.test/".into());
        let ws = r.set_workspace_color("default", "green");
        assert!(ws.is_some());
        assert_eq!(ws.unwrap().color, "green");
        assert!(r.set_workspace_color("nonexistent", "red").is_none());
    }

    #[test]
    fn remove_workspace_moves_tabs_to_default() {
        let mut r = Registry::new("https://home.test/".into());
        let ws1 = r.create_workspace("Work", "blue");
        let ws1_id = ws1.id.clone();
        r.switch_workspace(&ws1_id);
        r.create(Some("https://work.test/".into()), false, 0);
        r.switch_workspace("default");

        assert!(r.remove_workspace(&ws1_id));
        let state = r.tabs_state();
        assert_eq!(state.tabs.len(), 2, "both tabs now in default workspace");
    }

    #[test]
    fn cannot_remove_last_workspace() {
        let mut r = Registry::new("https://home.test/".into());
        assert!(!r.remove_workspace("default"));
        assert_eq!(r.workspace_list().len(), 1);
    }

    #[test]
    fn cannot_remove_default_workspace() {
        let mut r = Registry::new("https://home.test/".into());
        let _ws1 = r.create_workspace("Work", "blue");
        assert!(!r.remove_workspace("default"));
        assert_eq!(r.workspace_list().len(), 2);
    }

    #[test]
    fn reorder_workspaces() {
        let mut r = Registry::new("https://home.test/".into());
        let ws1 = r.create_workspace("Work", "blue");
        let ws2 = r.create_workspace("Personal", "green");
        let ids = vec![ws2.id.clone(), "default".into(), ws1.id.clone()];
        r.reorder_workspaces(&ids);
        let list = r.workspace_list();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, ws2.id);
        assert_eq!(list[1].id, "default");
        assert_eq!(list[2].id, ws1.id);
    }

    #[test]
    fn persist_round_trips_workspaces() {
        let mut r = Registry::new("https://home.test/".into());
        let ws1 = r.create_workspace("Work", "blue");
        let ws1_id = ws1.id.clone();
        r.switch_workspace(&ws1_id);
        r.create(Some("https://work.test/".into()), false, 0);

        let session = r.to_persisted();
        assert_eq!(session.workspaces.len(), 2);
        assert_eq!(session.active_workspace_id, ws1_id);
        let work_tab = session.tabs.iter().find(|t| t.url == "https://work.test/");
        assert!(work_tab.is_some());
        assert_eq!(work_tab.unwrap().workspace_id, ws1_id);

        let mut r2 = Registry::restore(session, "https://home.test/".into());
        assert_eq!(r2.workspace_list().len(), 2);
        assert_eq!(r2.active_workspace_id(), &ws1_id);

        r2.switch_workspace("default");
        let state = r2.tabs_state();
        assert_eq!(state.tabs.len(), 1, "one tab in default");
        assert_eq!(state.tabs[0].url, "https://home.test/");

        r2.switch_workspace(&ws1_id);
        let state = r2.tabs_state();
        assert_eq!(state.tabs.len(), 1, "one tab in ws-1");
        assert_eq!(state.tabs[0].url, "https://work.test/");
    }

    #[test]
    fn new_tab_assigned_to_active_workspace() {
        let mut r = Registry::new("https://home.test/".into());
        let ws1 = r.create_workspace("Work", "blue");
        let ws1_id = ws1.id.clone();
        r.switch_workspace(&ws1_id);
        let (id, _) = r.create(Some("https://work.test/".into()), false, 0);
        let ws_id = r.tab_workspace_id(id).unwrap();
        assert_eq!(ws_id, ws1_id);
        r.switch_workspace("default");
        let (id2, _) = r.create(Some("https://other.test/".into()), false, 0);
        assert_eq!(r.tab_workspace_id(id2).unwrap(), "default");
    }

    #[test]
    fn restore_without_workspaces_creates_default() {
        let session = PersistedSession {
            tabs: vec![PersistedTab {
                id: 5,
                url: "https://a.test/".into(),
                title: String::new(),
                pinned: false,
                workspace_id: String::new(),
            }],
            active_id: 5,
            next_id: 6,
            workspaces: Vec::new(),
            active_workspace_id: String::new(),
        };
        let r = Registry::restore(session, "https://home.test/".into());
        let ws = r.workspace_list();
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].id, "default");
        assert_eq!(ws[0].name, "General");
        assert_eq!(r.active_workspace_id(), "default");
        assert_eq!(r.tab_workspace_id(5).unwrap(), "default");
    }

    #[test]
    fn switch_workspace_returns_false_for_unknown_id() {
        let mut r = Registry::new("https://home.test/".into());
        assert!(!r.switch_workspace("nonexistent"));
        assert_eq!(r.active_workspace_id(), "default");
    }

    #[test]
    fn a_tab_whose_spawn_failed_can_be_activated_again() {
        let mut r = reg();
        let (id, url) = r.create_private(Some("https://new.test/".into()), false, 0, false);
        let (other, _) = r.create_private(Some("https://other.test/".into()), false, 0, false);

        assert!(
            r.mark_spawn_failed(id),
            "a live tab must report the rollback"
        );
        let mut live_zombie = reg();
        let (zid, _) = live_zombie.create_private(Some("https://z.test/".into()), false, 0, false);
        let (oid, _) = live_zombie.create_private(Some("https://o.test/".into()), false, 0, false);
        live_zombie.activate(oid, 1);
        assert_eq!(
            live_zombie.activate(zid, 2),
            None,
            "a tab marked live with no webview behind it can never be respawned"
        );

        let _ = other;
        assert_eq!(
            r.activate(id, 1),
            Some(url.clone()),
            "a tab whose spawn failed must be respawnable, or it is dead for the session"
        );
        let (id2, _) = r.create_private(Some("https://twice.test/".into()), false, 0, false);
        assert!(
            r.mark_spawn_failed(id2),
            "a live tab must report the rollback"
        );
        assert!(
            !r.mark_spawn_failed(id2),
            "a repeated report has nothing left to roll back"
        );
        assert!(
            !r.mark_spawn_failed(9_999_001),
            "an unknown tab is not an error"
        );
    }

    #[test]
    fn assign_tab_to_active_reassigns_workspace() {
        let mut r = Registry::new("https://home.test/".into());
        let ws1 = r.create_workspace("Work", "blue");
        let ws1_id = ws1.id.clone();
        assert_eq!(r.tab_workspace_id(1).unwrap(), "default");
        r.switch_workspace(&ws1_id);
        r.assign_tab_to_active(1);
        assert_eq!(r.tab_workspace_id(1).unwrap(), ws1_id);
    }
}

#[test]
fn the_workspace_wire_shape_matches_the_declared_contract() {
    let ws = super::Workspace {
        id: "ws-1".into(),
        name: "Main".into(),
        color: "#fff".into(),
        tab_index: 7,
    };
    let json = serde_json::to_value(&ws).unwrap();
    assert_eq!(
        json.get("tabIndex").and_then(|v| v.as_u64()),
        Some(7),
        "the wire must carry tabIndex, the name shared/types.ts declares"
    );
    assert!(
        json.get("tab_index").is_none(),
        "snake_case leaked onto the wire: {json}"
    );
}

#[test]
fn the_persisted_workspace_shape_keeps_snake_case_on_disk() {
    let pw = super::PersistedWorkspace {
        id: "ws-1".into(),
        name: "Main".into(),
        color: "#fff".into(),
        tab_index: 7,
    };
    let json = serde_json::to_value(&pw).unwrap();
    assert_eq!(json.get("tab_index").and_then(|v| v.as_u64()), Some(7));
    assert!(json.get("tabIndex").is_none());
    let back: super::PersistedWorkspace = serde_json::from_value(json).unwrap();
    assert_eq!(back.tab_index, 7);
}

#[test]
fn a_restored_session_whose_tab_id_sits_at_the_ceiling_still_allocs_fresh_ids() {
    let tab = |id: ViewId, url: &str| PersistedTab {
        id,
        url: url.into(),
        title: String::new(),
        pinned: false,
        workspace_id: String::new(),
    };
    let session = PersistedSession {
        tabs: vec![
            tab(u32::MAX, "https://ceiling.test/"),
            tab(7, "https://seven.test/"),
        ],
        active_id: 7,
        next_id: u32::MAX,
        workspaces: Vec::new(),
        active_workspace_id: "default".into(),
    };
    let mut r = Registry::restore(session, "https://home.test/".into());
    let pre_existing: Vec<ViewId> = r.tabs.iter().map(|t| t.id).collect();

    let (first, _) = r.create(None, false, 0);
    let (second, _) = r.create(None, false, 0);
    assert!(
        !pre_existing.contains(&first),
        "a fresh id must not duplicate an existing tab: {pre_existing:?}"
    );
    assert!(
        !pre_existing.contains(&second),
        "…and neither must the next: {pre_existing:?}"
    );
    assert_ne!(
        first, second,
        "two tabs created back to back must not share an id — idx() returns \
             the first match, so closing one would close the other"
    );
    let before = r.tabs.len();
    r.close(first, 0);
    assert_eq!(
        r.tabs.len(),
        before - 1,
        "close must remove exactly one tab"
    );
    assert!(
        r.tabs.iter().any(|t| t.id == u32::MAX),
        "the tab at the ceiling must survive closing the newly created one"
    );
}

#[test]
fn a_new_workspace_never_reuses_an_existing_id_at_the_numeric_ceiling() {
    let mut r = Registry::restore(
        PersistedSession {
            tabs: vec![PersistedTab {
                id: 1,
                url: "https://a.test/".into(),
                title: String::new(),
                pinned: false,
                workspace_id: String::new(),
            }],
            active_id: 1,
            next_id: 2,
            workspaces: vec![
                super::PersistedWorkspace {
                    id: "default".into(),
                    name: "General".into(),
                    color: "slate".into(),
                    tab_index: 0,
                },
                super::PersistedWorkspace {
                    id: "ws-4294967295".into(),
                    name: "Ceiling".into(),
                    color: "red".into(),
                    tab_index: 1,
                },
                super::PersistedWorkspace {
                    id: "ws-0".into(),
                    name: "Zero".into(),
                    color: "red".into(),
                    tab_index: 2,
                },
            ],
            active_workspace_id: "default".into(),
        },
        "https://home.test/".into(),
    );
    let ws = r.create_workspace("Fresh", "blue");
    let ids: Vec<&str> = r.workspaces.iter().map(|w| w.id.as_str()).collect();
    assert!(
        !ids[..ids.len() - 1].contains(&ws.id.as_str()),
        "a new workspace must not reuse an existing id: {ids:?}"
    );
    r.rename_workspace(&ws.id, "Renamed");
    let zero = r
        .workspaces
        .iter()
        .find(|w| w.id == "ws-0")
        .expect("the pre-existing ws-0 must still exist");
    assert_eq!(
        zero.name, "Zero",
        "renaming one workspace must not touch another"
    );
}

#[test]
fn ordinary_allocation_is_unchanged_by_the_collision_guard() {
    let mut r = Registry::restore(
        PersistedSession {
            tabs: vec![PersistedTab {
                id: 5,
                url: "https://a.test/".into(),
                title: String::new(),
                pinned: false,
                workspace_id: String::new(),
            }],
            active_id: 5,
            next_id: 6,
            workspaces: vec![super::PersistedWorkspace {
                id: "default".into(),
                name: "General".into(),
                color: "slate".into(),
                tab_index: 0,
            }],
            active_workspace_id: "default".into(),
        },
        "https://home.test/".into(),
    );
    let (a, _) = r.create(None, false, 0);
    let (b, _) = r.create(None, false, 0);
    assert_eq!(
        (a, b),
        (6, 7),
        "ids must continue from the session's nextId"
    );
    let ws = r.create_workspace("Second", "blue");
    assert_eq!(
        ws.id, "ws-1",
        "the first created workspace keeps the ws-(max+1) numbering"
    );
}
