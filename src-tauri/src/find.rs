// Design notes: src-tauri/DESIGN-NOTES.md § src/find.rs
use serde_json::Value;
#[cfg(any(windows, test))]
use std::collections::HashMap;
#[cfg(any(windows, test))]
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Manager, Runtime};

#[cfg(any(windows, test))]
static FIND_QUERIES: OnceLock<Mutex<HashMap<u32, String>>> = OnceLock::new();

#[cfg(any(windows, test))]
fn find_queries() -> &'static Mutex<HashMap<u32, String>> {
    FIND_QUERIES.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(any(windows, test))]
pub(crate) fn note_query(id: u32, query: &str) {
    let mut q = find_queries().lock().unwrap_or_else(|e| e.into_inner());
    q.insert(id, query.to_string());
}

#[cfg(any(windows, test))]
pub(crate) fn live_query(id: u32) -> String {
    let q = find_queries().lock().unwrap_or_else(|e| e.into_inner());
    q.get(&id).cloned().unwrap_or_default()
}

#[cfg(any(windows, test))]
pub(crate) fn forget_query(id: u32) {
    let mut q = find_queries().lock().unwrap_or_else(|e| e.into_inner());
    q.remove(&id);
}

pub(crate) fn forget_query_on_close(id: u32) {
    #[cfg(any(windows, test))]
    forget_query(id);
    #[cfg(not(any(windows, test)))]
    let _ = id;
}

#[allow(dead_code)]
pub fn is_find_channel(channel: &str) -> bool {
    matches!(
        channel,
        "find.start" | "find.next" | "find.prev" | "find.close"
    )
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let id = payload
        .get("viewId")
        .and_then(Value::as_u64)
        .map(|n| n as u32)
        .unwrap_or_else(|| {
            app.try_state::<crate::tabs::Tabs>()
                .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
                .unwrap_or(1)
        });

    let res: Result<Value, String> = match channel {
        "find.start" => {
            let q = payload
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cs = payload
                .get("caseSensitive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            start(app, id, &q, cs).map(|()| Value::Null)
        }
        "find.next" => next(app, id).map(|()| Value::Null),
        "find.prev" => prev(app, id).map(|()| Value::Null),
        "find.close" => close(app, id).map(|()| Value::Null),
        _ => return None,
    };
    Some(res)
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub(crate) fn emit_state<R: Runtime>(
    app: &AppHandle<R>,
    view_id: u32,
    query: &str,
    match_count: u32,
    active: u32,
) {
    crate::emit_event(
        app,
        "find.state",
        serde_json::json!({
            "viewId": view_id,
            "query": query,
            "matchCount": match_count,
            "activeMatchIndex": active,
        }),
    );
}

const NATIVE_FIND: bool = cfg!(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos"
));

const NO_NATIVE_FIND: &str = "In-page find is not available on this platform.";

#[cfg(test)]
std::thread_local! {
    static TEST_NATIVE_FIND: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

fn native_find() -> bool {
    #[cfg(test)]
    if let Some(n) = TEST_NATIVE_FIND.with(|c| c.get()) {
        return n;
    }
    NATIVE_FIND
}

#[cfg(test)]
fn with_test_native_find<T>(native: bool, f: impl FnOnce() -> T) -> T {
    TEST_NATIVE_FIND.with(|c| {
        let previous = c.replace(Some(native));
        let out = f();
        c.set(previous);
        out
    })
}

fn refuse_without_native(native: bool) -> Result<(), String> {
    if native {
        Ok(())
    } else {
        Err(NO_NATIVE_FIND.to_string())
    }
}

fn start<R: Runtime>(
    app: &AppHandle<R>,
    id: u32,
    query: &str,
    case_sensitive: bool,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    crate::find_linux::start(app, id, query, case_sensitive);
    #[cfg(target_os = "windows")]
    crate::find_win::start(app, id, query, case_sensitive);
    #[cfg(target_os = "macos")]
    crate::find_mac::start(app, id, query, case_sensitive);
    let _ = (app, id, query, case_sensitive);
    refuse_without_native(native_find())
}

fn next<R: Runtime>(app: &AppHandle<R>, id: u32) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    crate::find_linux::next(app, id);
    #[cfg(target_os = "windows")]
    crate::find_win::next(app, id);
    #[cfg(target_os = "macos")]
    crate::find_mac::next(app, id);
    let _ = (app, id);
    refuse_without_native(native_find())
}

fn prev<R: Runtime>(app: &AppHandle<R>, id: u32) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    crate::find_linux::prev(app, id);
    #[cfg(target_os = "windows")]
    crate::find_win::prev(app, id);
    #[cfg(target_os = "macos")]
    crate::find_mac::prev(app, id);
    let _ = (app, id);
    refuse_without_native(native_find())
}

fn close<R: Runtime>(app: &AppHandle<R>, id: u32) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    crate::find_linux::close(app, id);
    #[cfg(target_os = "windows")]
    crate::find_win::close(app, id);
    #[cfg(target_os = "macos")]
    crate::find_mac::close(app, id);
    let _ = (app, id);
    refuse_without_native(native_find())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;
    use serde_json::json;
    use std::sync::mpsc;
    use tauri::Listener;

    fn find_call<R: Runtime>(app: &AppHandle<R>, channel: &str, payload: Value) -> Value {
        dispatch(app, channel, &payload)
            .unwrap_or_else(|| panic!("`{channel}` must be routed here, not fall through"))
            .unwrap_or_else(|e| panic!("`{channel}` must not fail, it reported: {e}"))
    }

    fn watch_states<R: Runtime>(app: &AppHandle<R>) -> mpsc::Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        let _id = app.listen("find:state", move |e| {
            let _ = tx.send(
                serde_json::from_str::<Value>(e.payload()).expect("a find.state payload is JSON"),
            );
        });
        rx
    }

    fn next_state(rx: &mpsc::Receiver<Value>) -> Value {
        rx.try_recv()
            .expect("the platform must have reported a find.state")
    }

    fn add_active_tab<R: Runtime>(app: &AppHandle<R>) -> (u32, u32) {
        let tabs = app.state::<crate::tabs::Tabs>();
        let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
        let previous = reg.active_id();
        let (id, _) = reg.create(Some("https://second.test/".into()), false, 1);
        (id, previous)
    }

    #[test]
    fn find_dispatch_declines_every_channel_it_does_not_own() {
        with_tmp_app(|app| {
            for name in [
                "find",
                "find.",
                "find.startx",
                "findstate",
                "find.state",
                "find.Start",
                "nav.navigate",
                "settings.get",
                "",
            ] {
                assert!(
                    dispatch(app, name, &Value::Null).is_none(),
                    "`{name}` is not a find channel and must fall through to the next dispatcher"
                );
            }
        });
    }

    #[test]
    fn every_find_channel_refuses_where_no_platform_implements_find() {
        assert!(
            native_find(),
            "this host has find_linux; without the override below the arms could only \
             ever answer Ok and the assertions would be measuring the wrong branch"
        );
        with_tmp_app(|app| {
            for (channel, payload) in [
                ("find.start", json!({ "query": "needle", "viewId": 1 })),
                ("find.next", json!({ "viewId": 1 })),
                ("find.prev", json!({ "viewId": 1 })),
                ("find.close", json!({ "viewId": 1 })),
            ] {
                let refused = with_test_native_find(false, || dispatch(app, channel, &payload))
                    .unwrap_or_else(|| panic!("`{channel}` is a find channel and must be handled"));
                assert_eq!(
                    refused.expect_err(&format!(
                        "`{channel}` must refuse where no platform implements find, \
                         not report a session it never started"
                    )),
                    NO_NATIVE_FIND
                );

                assert!(
                    dispatch(app, channel, &payload)
                        .unwrap_or_else(|| panic!("`{channel}` is handled"))
                        .is_ok(),
                    "`{channel}` HAS a native implementation on this host, so it must answer Ok"
                );
            }
        });
    }

    #[test]
    fn the_dispatcher_never_invents_a_find_state_of_its_own() {
        with_tmp_app(|app| {
            let rx = watch_states(app);
            for channel in ["find.start", "find.next", "find.prev"] {
                let reply = find_call(
                    app,
                    channel,
                    json!({ "query": "needle", "caseSensitive": true }),
                );
                assert!(
                    reply.is_null(),
                    "`{channel}` answers no value of its own; the state arrives as an event"
                );
            }
            assert!(
                rx.try_recv().is_err(),
                "find.start/next/prev must report no state themselves — the count comes from \
                 the platform's found-text / MatchCountChanged handler, and a fabricated \
                 zero-match event would wipe the term in the FindBar"
            );
        });
    }

    #[test]
    fn a_find_channel_acts_on_the_tab_it_names_and_on_the_active_tab_by_default() {
        with_tmp_app(|app| {
            let (second, first) = add_active_tab(app);
            assert_ne!(
                first, second,
                "the fixture must be able to tell two tabs apart"
            );

            let rx = watch_states(app);
            find_call(app, "find.close", json!({}));
            assert_eq!(
                next_state(&rx)["viewId"],
                json!(second),
                "with no viewId a find channel acts on the ACTIVE tab, which here is the \
                 second tab — a hardcoded default would name the first"
            );
            assert!(rx.try_recv().is_err(), "one close reports one reset");

            let rx = watch_states(app);
            find_call(app, "find.close", json!({ "viewId": first }));
            let s = next_state(&rx);
            assert_eq!(
                s["viewId"],
                json!(first),
                "an explicit viewId must win over the active tab"
            );
            assert_eq!(
                s["query"],
                json!(""),
                "close is what clears the term, and the renderer replaces the whole state"
            );
            assert_eq!(s["matchCount"], json!(0));
            assert_eq!(s["activeMatchIndex"], json!(0));
            assert!(
                rx.try_recv().is_err(),
                "closing one tab must not reset another tab's FindBar"
            );

            let rx = watch_states(app);
            find_call(app, "find.close", json!({ "viewId": 4242 }));
            assert_eq!(
                next_state(&rx)["viewId"],
                json!(4242),
                "a stale viewId is honoured as given; silently redirecting it at the active \
                 tab would close a find session the user never asked to close"
            );

            let rx = watch_states(app);
            find_call(app, "find.close", json!({ "viewId": "second" }));
            assert_eq!(
                next_state(&rx)["viewId"],
                json!(second),
                "a viewId that is not a number is not a tab id"
            );
        });
    }

    #[test]
    fn find_channels_recognized() {
        assert!(is_find_channel("find.start"));
        assert!(is_find_channel("find.next"));
        assert!(is_find_channel("find.prev"));
        assert!(is_find_channel("find.close"));
    }

    #[test]
    fn non_find_channel_rejected() {
        assert!(!is_find_channel("settings.get"));
        assert!(!is_find_channel("nav.navigate"));
        assert!(!is_find_channel("find."));
        assert!(!is_find_channel(""));
    }

    #[test]
    fn a_change_event_reports_the_query_start_recorded_not_an_empty_one() {
        let _guard = crate::test_support::lock();
        note_query(7, "needle");
        assert_eq!(live_query(7), "needle", "an emit must carry the live query");
        note_query(7, "haystack");
        assert_eq!(live_query(7), "haystack");
    }

    #[test]
    fn the_recorded_query_is_per_tab() {
        let _guard = crate::test_support::lock();
        note_query(1, "alpha");
        note_query(2, "beta");
        assert_eq!(live_query(1), "alpha");
        assert_eq!(live_query(2), "beta");
        forget_query(1);
        assert_eq!(live_query(1), "", "a closed session reports nothing");
        assert_eq!(
            live_query(2),
            "beta",
            "closing one tab must not touch another"
        );
        forget_query(1);
        forget_query(99);
    }

    #[test]
    fn a_tab_with_no_find_session_reports_an_empty_query() {
        let _guard = crate::test_support::lock();
        assert_eq!(live_query(4242), "");
    }

    #[test]
    fn the_tab_close_hook_removes_the_recorded_term() {
        let _guard = crate::test_support::lock();
        note_query(606, "needle");
        note_query(607, "other tab");
        assert_eq!(live_query(606), "needle", "precondition");

        super::forget_query_on_close(606);

        assert_eq!(
            live_query(606),
            "",
            "a closed tab's recorded term must not be inherited by whatever tab \
             is later given that id"
        );
        assert_eq!(
            live_query(607),
            "other tab",
            "closing one tab must not tear down another's find session"
        );
        forget_query(606);
        forget_query(99);
        forget_query(607);
    }
}
