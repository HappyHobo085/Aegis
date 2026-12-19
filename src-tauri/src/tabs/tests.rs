#[test]
fn macos_tab_observers_are_released_when_the_webview_closes() {
    let mac: String = include_str!("../nav_url_mac.rs")
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !mac.contains("mem::forget"),
        "nav_url_mac must not leak its observers"
    );
    assert!(mac.contains("pub fn uninstall(id: u32)"));
    let tabs = crate::test_support::rust_production_source(include_str!("../tabs.rs"));
    let close = &tabs[tabs
        .find("fn close_webview(app: &AppHandle, id: u32)")
        .unwrap()..];
    let close = &close[..close.find("\n}\n").unwrap()];
    assert!(
        close.contains("crate::nav_url_mac::uninstall(id)"),
        "close_webview must release the macOS observers: {close}"
    );
}

#[test]
fn closing_a_tab_forgets_its_pending_navigation() {
    crate::test_support::with_tmp_app(|app| {
        let pending = app.state::<crate::redirect_guard::PendingNavs>();
        pending.expect(7, "https://expected.example/");
        forget_closed_tab(app, 7);
        assert!(
            !pending
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&7),
            "a closed tab's pending-navigation exemption must not outlive it"
        );
    });
}

#[test]
fn a_reused_tab_id_starts_the_shield_badge_at_zero_not_the_dead_tabs_count() {
    crate::test_support::with_tmp_app(|app| {
        crate::adblock::forget_page_blocked(1);
        for _ in 0..5 {
            crate::adblock::note_blocked(app, 1);
        }
        assert_eq!(
            crate::adblock::test_page_blocked(1),
            5,
            "precondition: the closed tab must have accumulated a count"
        );

        super::forget_closed_tab(app, 1);
        assert_eq!(
            crate::adblock::test_page_blocked(1),
            0,
            "a closed tab's per-page count must not survive: a later tab reusing the id \
                 inherits it, so the shield badge reports blocks for a page never visited"
        );

        crate::adblock::note_blocked(app, 1);
        assert_eq!(
            crate::adblock::test_page_blocked(1),
            1,
            "a tab reusing a closed id must start its badge at zero"
        );
    });
}

#[test]
fn forgetting_one_tab_leaves_another_tabs_badge_count_alone() {
    crate::test_support::with_tmp_app(|app| {
        crate::adblock::forget_page_blocked(1);
        crate::adblock::forget_page_blocked(2);
        crate::adblock::note_blocked(app, 1);
        crate::adblock::note_blocked(app, 2);
        crate::adblock::note_blocked(app, 2);

        super::forget_closed_tab(app, 1);
        assert_eq!(crate::adblock::test_page_blocked(1), 0);
        assert_eq!(
            crate::adblock::test_page_blocked(2),
            2,
            "another live tab's badge count must be untouched"
        );
    });
}
use super::*;
use crate::test_support::with_tmp_app;

#[test]
fn session_round_trips_through_the_app_data_dir() {
    with_tmp_app(|app| {
        {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.create(Some("https://a.test/".into()), false, 0);
        }

        persist(app);

        let data_dir = app.path().app_data_dir().expect("data dir resolves");
        let session_file = data_dir.join("tabs.json");
        assert!(
            session_file.exists(),
            "tabs.json must exist after persist()"
        );

        let loaded = load_session(app).expect("load_session must succeed after persist()");

        let expected = {
            let tabs = app.state::<Tabs>();
            let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.to_persisted()
        };

        assert_eq!(
            loaded.tabs.len(),
            expected.tabs.len(),
            "tab count must match"
        );
        assert_eq!(
            loaded.active_id, expected.active_id,
            "active_id must round-trip"
        );
        assert_eq!(loaded.next_id, expected.next_id, "next_id must round-trip");

        let found = loaded.tabs.iter().any(|t| t.url == "https://a.test/");
        assert!(found, "persisted tab URL must be present after load");
    });
}

#[test]
fn missing_session_file_returns_none() {
    with_tmp_app(|app| {
        let loaded = load_session(app);
        assert!(
            loaded.is_none(),
            "load_session with no file must return None"
        );
    });
}

#[test]
fn session_preserves_title_and_pinned() {
    with_tmp_app(|app| {
        {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            let (id, _) = reg.create(Some("https://pinned.test/".into()), false, 0);
            reg.set_pinned(id, true);
            reg.set_title(id, "Pinned Page".into());
        }

        persist(app);
        let loaded = load_session(app).expect("load_session must succeed");

        let pinned_tab = loaded
            .tabs
            .iter()
            .find(|t| t.url == "https://pinned.test/")
            .expect("pinned tab must be in the session");

        assert!(pinned_tab.pinned, "pinned flag must survive the roundtrip");
        assert_eq!(
            pinned_tab.title, "Pinned Page",
            "title must survive the roundtrip"
        );
    });
}

#[test]
fn managed_registry_tabs_state_is_well_formed() {
    with_tmp_app(|app| {
        let state = app.state::<Tabs>();
        let reg = state.reg.lock().unwrap_or_else(|e| e.into_inner());
        let ts = reg.tabs_state();

        assert!(
            !ts.tabs.is_empty(),
            "tabs_state must have at least the boot tab"
        );
        assert!(ts.active_id > 0, "active_id must be non-zero");

        let found = ts.tabs.iter().any(|t| t.id == ts.active_id);
        assert!(found, "active_id must correspond to a tab in the tabs list");
    });
}

#[test]
fn is_private_false_for_normal_tab_and_unknown_id() {
    with_tmp_app(|app| {
        assert!(!is_private(app, 1), "boot tab must not be private");
        assert!(!is_private(app, 9999), "unknown id must return false");
    });
}

#[test]
fn set_title_persists_through_session_roundtrip() {
    with_tmp_app(|app| {
        {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.set_title(1, "Hello".into());
        }

        persist(app);
        let loaded = load_session(app).expect("load_session must succeed");

        let boot_tab = loaded
            .tabs
            .iter()
            .find(|t| t.id == 1)
            .expect("boot tab must be in session");
        assert_eq!(
            boot_tab.title, "Hello",
            "title must survive persist/load roundtrip"
        );
    });
}

#[test]
fn record_nav_persists_url_and_title() {
    with_tmp_app(|app| {
        record_nav(app, 1, "https://restored.example/path", "Restored");

        let loaded = load_session(app).expect("load_session must succeed");
        let boot_tab = loaded
            .tabs
            .iter()
            .find(|t| t.id == 1)
            .expect("boot tab must be in session");
        assert_eq!(boot_tab.url, "https://restored.example/path");
        assert_eq!(boot_tab.title, "Restored");
    });
}

#[test]
fn set_pinned_persists_through_session_roundtrip() {
    with_tmp_app(|app| {
        {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.set_pinned(1, true);
        }

        persist(app);
        let loaded = load_session(app).expect("load_session must succeed");

        let boot_tab = loaded
            .tabs
            .iter()
            .find(|t| t.id == 1)
            .expect("boot tab must be in session");
        assert!(
            boot_tab.pinned,
            "pinned flag must survive persist/load roundtrip"
        );
    });
}

#[test]
fn reorder_changes_tab_order_in_managed_registry() {
    with_tmp_app(|app| {
        let id2 = {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            let (id, _) = reg.create(Some("https://b.test/".into()), false, 0);
            id
        };

        {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.reorder(&[id2, 1]);
        }

        let state = app.state::<Tabs>();
        let reg = state.reg.lock().unwrap_or_else(|e| e.into_inner());
        let ts = reg.tabs_state();

        assert!(ts.tabs.len() >= 2, "must have at least 2 tabs after create");
        let pos_id2 = ts
            .tabs
            .iter()
            .position(|t| t.id == id2)
            .expect("id2 must be present");
        let pos_1 = ts
            .tabs
            .iter()
            .position(|t| t.id == 1)
            .expect("tab 1 must be present");
        assert!(
            pos_id2 < pos_1,
            "id2 must appear before tab 1 after reorder"
        );
    });
}

#[test]
fn persist_is_idempotent() {
    with_tmp_app(|app| {
        persist(app);
        let first = load_session(app).expect("first persist must be loadable");
        persist(app);
        let second = load_session(app).expect("second persist must be loadable");

        assert_eq!(first.tabs.len(), second.tabs.len());
        assert_eq!(first.active_id, second.active_id);
        assert_eq!(first.next_id, second.next_id);
    });
}

#[test]
fn an_unparseable_url_rolls_the_spawn_back_instead_of_returning_silently() {
    let prod = crate::test_support::rust_production_source(include_str!("../tabs.rs"));
    let body = prod
        .split("fn spawn(app: &AppHandle")
        .nth(1)
        .expect("spawn exists")
        .split("\n}\n")
        .next()
        .unwrap();
    let parse = body.find("Url::parse(url)").expect("spawn parses the url");
    let rest = &body[parse..];
    let ret = rest.find("return").expect("the parse failure returns");
    assert!(
        rest[..ret].contains("on_spawn_failed("),
        "a url that fails to parse must call on_spawn_failed before returning"
    );
}

#[test]
fn private_tabs_are_excluded_from_persisted_session() {
    with_tmp_app(|app| {
        {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.create_private(Some("https://private.test/".into()), false, 0, true);
        }

        let private_id = {
            let tabs = app.state::<Tabs>();
            let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            let ts = reg.tabs_state();
            ts.active_id
        };
        assert!(
            is_private(app, private_id),
            "newly created private tab must be private"
        );

        persist(app);
        let loaded = load_session(app).expect("load_session must succeed");

        let found = loaded.tabs.iter().any(|t| t.url == "https://private.test/");
        assert!(
            !found,
            "private tab must be excluded from the persisted session"
        );
    });
}

#[test]
fn a_spawn_failure_rolls_the_tab_back_so_it_can_be_respawned() {
    use crate::test_support::with_tmp_app;
    use tauri::Manager;
    with_tmp_app(|app| {
        let (id, url) = {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            let (id, url) =
                reg.create_private(Some("https://zombie.test/".into()), false, 0, false);
            reg.create_private(Some("https://other.test/".into()), false, 0, false);
            (id, url)
        };

        assert!(
            super::on_spawn_failed(app, id, "test failure"),
            "a live tab must be rolled back when its spawn fails"
        );

        let to_spawn = {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.activate(id, 1)
        };
        assert_eq!(
            to_spawn.as_deref(),
            Some(url.as_str()),
            "a tab whose spawn failed must be respawnable, or it is dead for the \
                 session and every later launch"
        );

        assert!(
            !super::on_spawn_failed(app, 9_999_001, "late failure"),
            "an unknown tab must be reported, not panic"
        );
    });
}

#[test]
fn a_page_load_of_a_non_web_scheme_is_not_persisted_as_the_tabs_url() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        let url = "https://real.test/";
        let (id, _) = {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.create(Some(url.to_string()), false, 0)
        };
        super::on_tab_url(app, id, "file:///etc/passwd");

        let (persisted, history) = {
            let tabs = app.state::<Tabs>();
            let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            (
                reg.url_of(id).map(str::to_string),
                reg.to_persisted()
                    .tabs
                    .into_iter()
                    .find(|t| t.id == id)
                    .map(|t| t.url),
            )
        };
        assert_eq!(
            persisted.as_deref(),
            Some(url),
            "a non-web load must not become the tab's url — that is what \
                 session restore re-spawns from on the next launch"
        );
        assert_eq!(
            history.as_deref(),
            Some(url),
            "…nor may it enter the history, or Back walks the user into it"
        );
    });
}

#[test]
fn ordinary_page_loads_are_still_recorded() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        let (id, _) = {
            let tabs = app.state::<Tabs>();
            let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            reg.create(Some("https://home.test/".into()), false, 0)
        };
        super::on_tab_url(app, id, "https://next.test/page");
        super::on_tab_url(app, id, "about:blank");
        let tabs = app.state::<Tabs>();
        let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(reg.url_of(id), Some("about:blank"));
        assert!(reg.can_go_back(id), "the real page must stay in history");
    });
}

#[test]
fn forgetting_a_closed_tab_clears_both_side_tables() {
    crate::test_support::with_tmp_app(|app| {
        crate::nav::mark_tab_has_content(4242);
        crate::nav::note_tab_loading(4242, true);
        crate::find::note_query(4242, "needle");
        crate::zoom::dispatch(
            app,
            "zoom.set",
            &serde_json::json!({ "viewId": 4242, "factor": 2.0 }),
        )
        .expect("zoom.set is a zoom channel")
        .expect("zoom.set answers Ok");
        assert!(
            crate::nav::tab_has_content(4242),
            "precondition: content flag set"
        );
        assert!(
            crate::nav::tab_is_loading(4242),
            "precondition: loading flag set"
        );

        super::forget_closed_tab(app, 4242);

        assert!(
            !crate::nav::tab_has_content(4242),
            "a closed id left in the content set suppresses the pop-under auto-close \
                 for whatever tab is later given that id"
        );
        assert!(
            !crate::nav::tab_is_loading(4242),
            "a closed id left in the loading set makes reloadOrStop answer Stop \
                 forever on whatever tab is later given that id"
        );
        assert_eq!(
            crate::find::live_query(4242),
            "",
            "a closed id left in the find store makes the reusing tab report the \
                 dead tab's search term into its own FindBar"
        );
        assert_eq!(
            crate::zoom::dispatch(app, "zoom.get", &serde_json::json!({ "viewId": 4242 }))
                .expect("zoom.get is a zoom channel")
                .expect("zoom.get answers Ok")["factor"]
                .as_f64(),
            Some(1.0),
            "a closed id left in the zoom store is replayed at spawn, so the \
                 reusing tab opens zoomed to the dead tab's factor"
        );
    });
}

#[test]
fn forgetting_a_tab_twice_is_harmless() {
    crate::test_support::with_tmp_app(|app| {
        crate::nav::mark_tab_has_content(4243);
        super::forget_closed_tab(app, 4243);
        super::forget_closed_tab(app, 4243);
        super::forget_closed_tab(app, 999_999);
        assert!(!crate::nav::tab_has_content(4243));
    });
}

#[test]
fn closing_a_tab_drops_its_recorded_navigation_actions_and_chain() {
    use crate::redirect_guard::{block_at_start, note_nav, Chains, NavActions};
    crate::test_support::with_tmp_app(|app| {
        for (tab, target) in [(1u32, "https://a.test/1"), (1, "https://a.test/2")] {
            note_nav(app, tab, "https://start.test/", target, false, false, true);
        }
        note_nav(
            app,
            2,
            "https://start.test/",
            "https://b.test/1",
            false,
            false,
            true,
        );
        block_at_start(
            app,
            2,
            "https://start.test/",
            "https://b.test/2",
            false,
            false,
        );

        let actions = app.state::<NavActions>();
        let chains = app.state::<Chains>();
        {
            let a = actions.0.lock().unwrap_or_else(|e| e.into_inner());
            let c = chains.0.lock().unwrap_or_else(|e| e.into_inner());
            assert!(
                    a.keys().any(|(t, _)| *t == 1) && a.keys().any(|(t, _)| *t == 2),
                    "precondition: NavActions must hold entries for two tabs before the close, got {:?}",
                    a.keys().collect::<Vec<_>>()
                );
            assert!(
                c.contains_key(&1) && c.contains_key(&2),
                "precondition: Chains must hold entries for two tabs before the close"
            );
        }

        super::forget_closed_tab(app, 1);

        let a = actions.0.lock().unwrap_or_else(|e| e.into_inner());
        let c = chains.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            !a.keys().any(|(t, _)| *t == 1),
            "a closed tab left in NavActions keeps answering for a navigation target \
                 that no longer exists, and a later tab reusing the id inherits it"
        );
        assert!(
            !c.contains_key(&1),
            "a closed tab left in Chains is the real defect: chain_origin would return a \
                 chain belonging to an already-closed tab, for any tab that reuses the id"
        );
        assert!(
            a.keys().any(|(t, _)| *t == 2) && c.contains_key(&2),
            "closing one tab must not touch another tab's records"
        );
    });
}

#[test]
fn android_refuses_cookies_while_any_private_tab_is_alive_not_only_the_active_one() {
    use crate::test_support::{kotlin_fn_body, kotlin_production_source, kotlin_source};
    let src = [
        "MainActivity.kt",
        "ChromeBridge.kt",
        "ContentDownloads.kt",
        "BootProxy.kt",
    ]
    .map(kotlin_source)
    .join("\n");
    let production = kotlin_production_source(&src);

    let writers = production.matches("setAcceptCookie(").count();
    assert_eq!(
        writers,
        1,
        "setAcceptCookie is PROCESS-GLOBAL, so the gate must be written in exactly one \
             place. {writers} writers exist across the MainActivity split, so one of them can re-enable \
             cookies while a private WebView is live. The single writer must key off the whole \
             private set, never off the active tab; the writes are: {:?}",
        production
            .lines()
            .filter(|l| l.contains("setAcceptCookie("))
            .collect::<Vec<_>>()
    );
    let gate = kotlin_fn_body(&src, "internal fun syncCookieAcceptance(");
    assert!(
        gate.contains("setAcceptCookie(privateTabs.isEmpty())"),
        "the gate must refuse cookies while ANY private tab is alive; it reads: {gate}"
    );

    for (signature, member, why) in [
        (
            "override fun onDestroy(",
            "privateTabs.clear()",
            "onDestroy drops the last private tabs, so the gate must be restored after it",
        ),
        (
            "internal fun teardownTab(",
            "privateTabs.remove(id)",
            "closing a private tab must restore cookies only if no private tab survives",
        ),
        (
            "fun activateTab(",
            "if (isPrivate) activity.privateTabs.add(id)",
            "a new private tab must be refused cookies before it loads anything",
        ),
    ] {
        let body = kotlin_fn_body(&src, signature);
        let member_at = body.find(member).unwrap_or_else(|| {
            panic!(
                "{signature} no longer contains {member:?}, so this pin is describing \
                        a state of the file that no longer exists: {body}"
            )
        });
        let sync_at = body.find("syncCookieAcceptance()").unwrap_or_else(|| {
            panic!(
                "{signature} changes the private set ({why}) but never syncs the \
                        process-global cookie gate"
            )
        });
        assert!(
            member_at < sync_at,
            "{signature} must change the private set BEFORE syncing the gate, or the gate \
                 is written from the membership it is about to invalidate ({why}): {body}"
        );
    }

    for gone in [
        "setAcceptCookie(!privateTabs.contains(id))",
        "privateTabs.contains(activeTabId)",
    ] {
        assert!(
            !production.contains(gone),
            "{gone:?} is the active-tab keying this test exists to keep out of the file"
        );
    }
}

mod coverage {
    use super::*;
    use std::sync::mpsc;
    use tauri::test::MockRuntime;
    use tauri::Listener;

    fn listen(app: &AppHandle<MockRuntime>, wire: &str) -> mpsc::Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        app.listen(wire, move |ev| {
            let parsed: Value =
                serde_json::from_str(ev.payload()).expect("an emitted event is valid JSON");
            let _ = tx.send(parsed);
        });
        rx
    }

    fn poison<T>(m: &Mutex<T>) {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = m.lock().unwrap();
            panic!("poisoning the lock on purpose");
        }));
        assert!(r.is_err());
        assert!(m.is_poisoned(), "the fixture must really poison the lock");
    }

    fn tab_titles(app: &AppHandle<MockRuntime>) -> Vec<(u32, String)> {
        state_tabs(app)
            .tabs
            .iter()
            .map(|t| (t.id, t.title.clone()))
            .collect()
    }

    #[test]
    fn a_title_report_is_stored_announced_and_written_to_the_session_file() {
        with_tmp_app(|app| {
            let events = listen(app, "tabs:state");
            let id = app.state::<Tabs>().reg.lock().unwrap().active_id();

            on_tab_title(app, id, "Hello page");

            assert!(
                tab_titles(app).contains(&(id, "Hello page".to_string())),
                "the registry must hold the reported title"
            );
            let ev = events.try_recv().expect("tabs:state must be emitted");
            let titles: Vec<&str> = ev["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|t| t["title"].as_str())
                .collect();
            assert!(titles.contains(&"Hello page"), "event carried {ev}");
            let saved = load_session(app).expect("on_tab_title must persist the session");
            assert!(saved.tabs.iter().any(|t| t.title == "Hello page"));

            on_tab_title(app, id, "");
            assert!(
                tab_titles(app).contains(&(id, String::new())),
                "an empty title report is stored as given"
            );
        });
    }

    #[test]
    fn tab_events_still_land_after_another_thread_panicked_holding_the_registry() {
        with_tmp_app(|app| {
            let id = app
                .state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active_id();
            poison(&app.state::<Tabs>().reg);

            on_tab_title(app, id, "after poison");
            on_tab_url(app, id, "https://after.test/");
            record_nav(app, id, "https://after2.test/", "second");
            assert!(!is_private(app, id));
            assert!(
                on_spawn_failed(app, id, "boom"),
                "a live tab is rolled back"
            );

            let tabs = state_tabs(app);
            let t = tabs.tabs.iter().find(|t| t.id == id).expect("tab kept");
            assert_eq!(t.title, "second");
            assert_eq!(t.url, "https://after2.test/");
            let v = state_value(app);
            assert_eq!(v["activeId"].as_u64(), Some(id as u64));
            let ws = workspace_state_value(app);
            assert!(ws["workspaces"].as_array().is_some_and(|w| !w.is_empty()));
            assert!(ws["activeWorkspaceId"].as_str().is_some());
            persist(app);
            assert!(
                load_session(app).is_some(),
                "persist must work after poison"
            );
            let bg = open_redirect_background(app, "https://bg.test/", false);
            assert!(tab_titles(app).iter().any(|(i, _)| *i == bg));
        });
    }

    #[test]
    fn workspace_state_names_every_workspace_and_the_active_one() {
        with_tmp_app(|app| {
            let created = app
                .state::<Tabs>()
                .reg
                .lock()
                .unwrap()
                .create_workspace("Research", "blue");
            let v = workspace_state_value(app);
            let list = v["workspaces"].as_array().expect("a list");
            assert!(list.len() >= 2, "default plus the new one: {v}");
            assert!(list.iter().any(|w| w["name"] == "Research"));
            let active = v["activeWorkspaceId"].as_str().unwrap().to_string();
            assert_ne!(active, created.id, "creating must not switch the workspace");
            assert!(list
                .iter()
                .any(|w| w["id"].as_str() == Some(active.as_str())));
        });
    }

    #[test]
    fn a_background_tab_is_opened_inert_for_a_non_navigable_url_and_keeps_privacy() {
        with_tmp_app(|app| {
            let before = app.state::<Tabs>().reg.lock().unwrap().active_id();
            let a = open_redirect_background(app, "https://ok.test/p", false);
            let b = open_redirect_background(app, "javascript:alert(1)", true);
            let c = open_redirect_background(app, "not a url", false);
            let d = open_redirect_background(app, "file:///etc/passwd", false);
            let state = state_tabs(app);
            let url_of = |id: u32| {
                state
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| (t.url.clone(), t.private))
                    .expect("tab exists")
            };
            assert_eq!(url_of(a), ("https://ok.test/p".to_string(), false));
            assert_eq!(url_of(b), ("about:blank".to_string(), true));
            assert_eq!(url_of(c), ("about:blank".to_string(), false));
            assert_eq!(url_of(d), ("about:blank".to_string(), false));
            assert_eq!(
                state.active_id, before,
                "a background tab must not steal the active tab"
            );
            assert!(is_private(app, b));
            assert!(!is_private(app, a));
        });
    }

    #[test]
    fn a_failed_session_write_is_survived_and_leaves_the_blocker_alone() {
        with_tmp_app(|app| {
            let blocker = crate::test_support::block_store_file(app, "tabs.json");
            persist(app);
            assert!(
                blocker.is_dir() && blocker.join("occupied").is_file(),
                "a failed write must not clobber what is in the way"
            );
            crate::test_support::unblock_store_file(&blocker);
            persist(app);
            assert!(load_session(app).is_some(), "the next persist must succeed");
        });
    }

    #[test]
    fn a_corrupt_session_file_loads_as_no_session() {
        with_tmp_app(|app| {
            let p = session_path(app).expect("session path");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"{ this is not json").unwrap();
            assert!(load_session(app).is_none());
        });
    }

    #[test]
    fn forgetting_a_closed_tab_survives_a_poisoned_pending_navigation_table() {
        with_tmp_app(|app| {
            let pending = app.state::<crate::redirect_guard::PendingNavs>();
            pending.expect(77, "https://x.test/");
            poison(&pending.0);
            forget_closed_tab(app, 77);
            assert!(
                !pending
                    .0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(&77),
                "the closed tab's pending navigation must be dropped even through poison"
            );
        });
    }

    #[test]
    fn the_session_clock_runs_from_when_the_registry_was_built() {
        with_tmp_app(|app| {
            let a = now_ms(app);
            std::thread::sleep(std::time::Duration::from_millis(5));
            assert!(now_ms(app) >= a + 5);
        });
    }

    #[test]
    fn an_app_with_no_tab_registry_reports_a_zero_clock_and_no_private_tabs() {
        let bare = crate::test_support::mock_builder()
            .build(crate::test_support::mock_context(
                crate::test_support::noop_assets(),
            ))
            .expect("bare mock app");
        let app = bare.handle();
        assert_eq!(now_ms(app), 0, "no registry means no clock");
        assert!(!is_private(app, 1));
        assert!(!on_spawn_failed(app, 1, "nothing to roll back"));
        let p = session_path(app).expect("path resolves");
        let existed = p.exists();
        persist(app);
        assert_eq!(
            p.exists(),
            existed,
            "persist without a registry writes nothing"
        );
    }
}
