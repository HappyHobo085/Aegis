#![cfg_attr(target_os = "macos", allow(dead_code))]
// Design notes: src-tauri/DESIGN-NOTES.md § src/redirect_guard.rs
use tauri::{AppHandle, Manager, Runtime, Url};

#[cfg_attr(not(any(test, target_os = "android")), allow(dead_code))]
pub fn should_block(current: &str, target: &str, scripted: bool, main_frame: bool) -> bool {
    scripted && main_frame && is_cross_origin_http(current, target)
}

fn is_cross_origin_http(current: &str, target: &str) -> bool {
    let (Ok(cur), Ok(tgt)) = (Url::parse(current), Url::parse(target)) else {
        return false;
    };
    if !matches!(tgt.scheme(), "http" | "https") {
        return false;
    }
    cur.origin() != tgt.origin() && !same_site_hop(&cur, &tgt)
}

fn same_site_hop(cur: &Url, tgt: &Url) -> bool {
    let scheme_ok =
        cur.scheme() == tgt.scheme() || (cur.scheme() == "http" && tgt.scheme() == "https");
    if !scheme_ok || !matches!(cur.scheme(), "http" | "https") {
        return false;
    }
    let ports_ok = if cur.scheme() == tgt.scheme() {
        cur.port_or_known_default() == tgt.port_or_known_default()
    } else {
        cur.port() == tgt.port()
    };
    let (Some(a), Some(b)) = (cur.host_str(), tgt.host_str()) else {
        return false;
    };
    let bare = |h: &str| -> String {
        let h = h.to_ascii_lowercase();
        match h.strip_prefix("www.") {
            Some(rest) if rest.contains('.') => rest.to_string(),
            _ => h,
        }
    };
    ports_ok && bare(a) == bare(b)
}

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

#[derive(Default)]
pub struct PendingNavs(pub Mutex<HashMap<u32, String>>);

impl PendingNavs {
    pub fn expect(&self, tab: u32, url: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(tab, url.to_string());
    }
    pub fn take_if_match(&self, tab: u32, target: &str) -> bool {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(&tab).is_some_and(|exp| same_target(exp, target)) {
            m.remove(&tab);
            return true;
        }
        false
    }
}

fn same_target(a: &str, b: &str) -> bool {
    match (Url::parse(a), Url::parse(b)) {
        (Ok(x), Ok(y)) => {
            x.scheme() == y.scheme()
                && x.host_str() == y.host_str()
                && x.port_or_known_default() == y.port_or_known_default()
                && x.path().trim_end_matches('/') == y.path().trim_end_matches('/')
                && x.query() == y.query()
        }
        _ => a == b,
    }
}

#[derive(Clone)]
#[cfg_attr(target_os = "android", allow(dead_code))]
pub struct ChainStart {
    pub from: String,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub origin_target: String,
    pub scripted: bool,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub app_initiated: bool,
}

#[derive(Default)]
pub struct Chains(pub Mutex<HashMap<u32, ChainStart>>);

pub fn should_block_pred(scripted: bool, from: &str, target: &str, app_initiated: bool) -> bool {
    scripted && !app_initiated && is_cross_origin_http(from, target)
}

#[cfg_attr(target_os = "android", allow(dead_code))]
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn note_nav<R: tauri::Runtime>(
    app: &AppHandle<R>,
    tab: u32,
    from: &str,
    target: &str,
    scripted: bool,
    is_redirect: bool,
    main_frame: bool,
) {
    let chain = if is_redirect {
        chain_origin(app, tab).unwrap_or(ChainStart {
            from: from.to_string(),
            origin_target: target.to_string(),
            scripted,
            app_initiated: false,
        })
    } else {
        let c = ChainStart {
            from: from.to_string(),
            origin_target: target.to_string(),
            scripted,
            app_initiated: false,
        };
        if let Some(s) = app.try_state::<Chains>() {
            s.0.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(tab, c.clone());
        }
        c
    };
    record_action(app, tab, target, chain, main_frame);
}

#[cfg_attr(target_os = "android", allow(dead_code))]
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn decide_at_response<R: Runtime>(
    app: &AppHandle<R>,
    tab: u32,
    final_url: &str,
) -> Option<String> {
    let chain = take_action(app, tab, final_url)?;
    let app_initiated = app
        .try_state::<PendingNavs>()
        .is_some_and(|p| p.take_if_match(tab, &chain.origin_target));
    should_block_pred(chain.scripted, &chain.from, final_url, app_initiated).then_some(chain.from)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn block_at_start<R: tauri::Runtime>(
    app: &AppHandle<R>,
    tab: u32,
    from: &str,
    target: &str,
    scripted: bool,
    is_redirect: bool,
) -> Option<String> {
    let chain = if is_redirect {
        chain_origin(app, tab).unwrap_or_else(|| {
            let app_initiated = app
                .try_state::<PendingNavs>()
                .is_some_and(|p| p.take_if_match(tab, target));
            ChainStart {
                from: from.to_string(),
                origin_target: target.to_string(),
                scripted,
                app_initiated,
            }
        })
    } else {
        let app_initiated = app
            .try_state::<PendingNavs>()
            .is_some_and(|p| p.take_if_match(tab, target));
        let c = ChainStart {
            from: from.to_string(),
            origin_target: target.to_string(),
            scripted,
            app_initiated,
        };
        if let Some(s) = app.try_state::<Chains>() {
            s.0.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(tab, c.clone());
        }
        c
    };
    should_block_pred(chain.scripted, &chain.from, target, chain.app_initiated)
        .then_some(chain.from)
}

pub fn chain_origin<R: tauri::Runtime>(app: &AppHandle<R>, tab: u32) -> Option<ChainStart> {
    Some(
        app.try_state::<Chains>()?
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&tab)?
            .clone(),
    )
}

#[cfg_attr(target_os = "android", allow(dead_code))]
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn clear_chain<R: Runtime>(app: &AppHandle<R>, tab: u32) {
    if let Some(s) = app.try_state::<Chains>() {
        s.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&tab);
    }
}

pub fn expect<R: Runtime>(app: &AppHandle<R>, tab: u32, url: &str) {
    if let Some(s) = app.try_state::<PendingNavs>() {
        s.expect(tab, url);
    }
}

#[derive(Clone, Default)]
pub struct RedirectBudget(std::sync::Arc<std::sync::Mutex<RedirectBudgetInner>>);

#[derive(Default)]
struct RedirectBudgetInner {
    recent: std::collections::HashMap<(String, String), std::time::Instant>,
    live: std::collections::HashSet<u32>,
}

pub const MAX_LIVE_REDIRECT_TABS: usize = 3;

pub const REDIRECT_DEDUP_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);

impl RedirectBudget {
    fn inner(&self) -> std::sync::MutexGuard<'_, RedirectBudgetInner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn admit(&self, from: &str, to: &str) -> bool {
        let now = std::time::Instant::now();
        let mut g = self.inner();
        g.recent.retain(|_, at| {
            now.checked_duration_since(*at)
                .is_some_and(|d| d < REDIRECT_DEDUP_WINDOW)
        });
        let key = (from.to_string(), to.to_string());
        if g.recent.contains_key(&key) {
            return false;
        }
        if g.live.len() >= MAX_LIVE_REDIRECT_TABS {
            return false;
        }
        g.recent.insert(key, now);
        true
    }

    pub fn occupy(&self, id: u32) {
        self.inner().live.insert(id);
    }

    pub fn release(&self, id: u32) {
        self.inner().live.remove(&id);
    }
}

fn open_blocked_redirect_tab<R: Runtime>(
    app: &AppHandle<R>,
    tab: u32,
    budget: &RedirectBudget,
    from: &str,
    to: &str,
) -> Option<u32> {
    if !budget.admit(from, to) {
        return None;
    }
    let private = crate::tabs::is_private(app, tab);
    let new_id = crate::tabs::open_redirect_background(app, to, private);
    budget.occupy(new_id);
    Some(new_id)
}

pub fn on_blocked_redirect_to_new_tab(app: &AppHandle, tab: u32, from: &str, to: &str) -> bool {
    let Some(budget) = app.try_state::<RedirectBudget>() else {
        return false;
    };
    let Some(new_id) = open_blocked_redirect_tab(app, tab, &budget, from, to) else {
        return false;
    };
    let app = app.clone();
    let budget: RedirectBudget = (*budget).clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(30));
        let should_close = {
            let tabs = app.try_state::<crate::tabs::Tabs>();
            match tabs {
                None => false,
                Some(t) => {
                    let reg = t.reg.lock().unwrap_or_else(|e| e.into_inner());
                    reg.is_background_tab(new_id) && reg.active_id() != new_id
                }
            }
        };
        if should_close {
            #[cfg(desktop)]
            {
                let app_close = app.clone();
                let _ = app.run_on_main_thread(move || {
                    crate::tabs::close_tab(&app_close, new_id);
                });
            }
            #[cfg(mobile)]
            {
                crate::tabs::close_tab(&app, new_id);
            }
        }
        budget.release(new_id);
    });
    true
}

pub type ActionRecord = (ChainStart, bool, u64);

#[derive(Default)]
#[cfg_attr(target_os = "android", allow(dead_code))]
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub struct NavActions(pub Mutex<HashMap<(u32, String), ActionRecord>>);

pub const MAX_ACTIONS_PER_TAB: usize = 32;

static ACTION_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg_attr(target_os = "android", allow(dead_code))]
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn norm_key(url: &str) -> String {
    match Url::parse(url) {
        Ok(u) => format!(
            "{}://{}:{}{}?{}",
            u.scheme(),
            u.host_str().unwrap_or(""),
            u.port_or_known_default()
                .map(|p| p.to_string())
                .unwrap_or_default(),
            u.path().trim_end_matches('/'),
            u.query().unwrap_or(""),
        ),
        _ => url.to_string(),
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn record_action<R: tauri::Runtime>(
    app: &AppHandle<R>,
    tab: u32,
    target: &str,
    chain: ChainStart,
    main_frame: bool,
) {
    if let Some(s) = app.try_state::<NavActions>() {
        let key = (tab, norm_key(target));
        let mut m = s.0.lock().unwrap_or_else(|e| e.into_inner());
        if !main_frame && m.get(&key).is_some_and(|(_, mf, _)| *mf) {
            return;
        }
        m.insert(
            key,
            (
                chain,
                main_frame,
                ACTION_SEQ.fetch_add(1, Ordering::Relaxed),
            ),
        );
        let held = m.keys().filter(|(t, _)| *t == tab).count();
        if held > MAX_ACTIONS_PER_TAB {
            let mut aged: Vec<(String, u64)> = m
                .iter()
                .filter_map(|((t, k), (_, _, seq))| {
                    if *t == tab {
                        Some((k.clone(), *seq))
                    } else {
                        None
                    }
                })
                .collect();
            aged.sort_by_key(|(_, seq)| *seq);
            for (dropped, _) in aged.into_iter().take(held - MAX_ACTIONS_PER_TAB) {
                m.remove(&(tab, dropped));
            }
        }
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn take_action<R: Runtime>(app: &AppHandle<R>, tab: u32, target: &str) -> Option<ChainStart> {
    let s = app.try_state::<NavActions>()?;
    let key = (tab, norm_key(target));
    let mut m = s.0.lock().unwrap_or_else(|e| e.into_inner());
    match m.get(&key) {
        Some((_, true, _)) => m.remove(&key).map(|(c, _, _)| c),
        _ => None,
    }
}

pub fn clear_tab_actions<R: Runtime>(app: &AppHandle<R>, tab: u32) {
    if let Some(s) = app.try_state::<NavActions>() {
        s.0.lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(t, _), _| *t != tab);
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeRedirectGuard_shouldBlock(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    current: jni::objects::JString,
    target: jni::objects::JString,
    scripted: jni::sys::jboolean,
    main_frame: jni::sys::jboolean,
) -> jni::sys::jboolean {
    let current: String = env
        .get_string(&current)
        .map(|s| s.into())
        .unwrap_or_default();
    let target: String = env
        .get_string(&target)
        .map(|s| s.into())
        .unwrap_or_default();
    match crate::ffi_guard(|| should_block(&current, &target, scripted != 0, main_frame != 0)) {
        Some(blocked) => blocked as jni::sys::jboolean,
        None => {
            eprintln!("[aegis-redirect] should_block panicked; failing open for this navigation");
            0
        }
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeRedirectGuard_openBlockedRedirect(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    tab: jni::sys::jint,
    from: jni::objects::JString,
    to: jni::objects::JString,
) -> jni::sys::jboolean {
    let from: String = env.get_string(&from).map(|s| s.into()).unwrap_or_default();
    let to: String = env.get_string(&to).map(|s| s.into()).unwrap_or_default();
    if from.is_empty() || to.is_empty() {
        return 0;
    }
    let Some(app) = crate::android_app() else {
        eprintln!("[aegis-redirect] no app handle yet; refusing to open {to}");
        return 0;
    };
    let tab = u32::try_from(tab).unwrap_or(0);
    match crate::ffi_guard(|| on_blocked_redirect_to_new_tab(app, tab, &from, &to)) {
        Some(opened) => opened as jni::sys::jboolean,
        None => {
            eprintln!("[aegis-redirect] opening a blocked redirect panicked; nothing opened");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;

    #[test]
    fn a_redirect_blocked_in_a_private_tab_reopens_privately() {
        with_tmp_app(|app| {
            let private_id = {
                let t = app.state::<crate::tabs::Tabs>();
                let mut reg = t.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.create_private(Some("https://opener.example/".into()), true, 0, true)
                    .0
            };
            let budget = RedirectBudget::default();
            let new_id = open_blocked_redirect_tab(
                app,
                private_id,
                &budget,
                "https://opener.example/",
                "https://landing.example/",
            )
            .expect("admitted");
            assert!(crate::tabs::is_private(app, new_id));
        });
    }

    #[test]
    fn android_passes_the_opener_tab_and_its_privateness_on() {
        let src = crate::test_support::kotlin_source("MainActivity.kt");
        let redirect =
            crate::test_support::kotlin_fn_body(&src, "private fun showRedirectBlocked(");
        assert!(
            redirect.contains("openBlockedRedirect(id, from, to)"),
            "the blocked-redirect bridge must pass the opener tab id:\n{redirect}"
        );
        let chrome = crate::test_support::kotlin_fn_body(&src, "private fun makeChromeClient(");
        assert!(
            chrome.contains("__aegisOpenTab(") && chrome.contains("privateTabs.contains(id)"),
            "the popup bridge must pass the opener's privateness:\n{chrome}"
        );
        assert!(
            chrome.contains("temp.settings.userAgentString = CHROME_UA"),
            "the popup capture WebView must use the tab user agent:\n{chrome}"
        );
    }

    #[test]
    fn a_redirect_blocked_in_a_normal_tab_reopens_normally() {
        with_tmp_app(|app| {
            let budget = RedirectBudget::default();
            let new_id = open_blocked_redirect_tab(
                app,
                1,
                &budget,
                "https://a.example/",
                "https://b.example/",
            )
            .expect("admitted");
            assert!(!crate::tabs::is_private(app, new_id));
        });
    }

    #[test]
    fn a_long_lived_top_level_document_cannot_grow_the_action_map_without_bound() {
        with_tmp_app(|app| {
            let actions = app.state::<NavActions>();
            let drive = 4 * MAX_ACTIONS_PER_TAB;
            for hop in 0..drive {
                note_nav(
                    app,
                    7,
                    "https://page.test/host",
                    &format!("https://embed.test/frame-{hop}"),
                    true,
                    true,
                    true,
                );
            }
            {
                let a = actions.0.lock().unwrap_or_else(|e| e.into_inner());
                let held = a.keys().filter(|(t, _)| *t == 7).count();
                assert_eq!(
                    held, MAX_ACTIONS_PER_TAB,
                    "{drive} subframe navigations on one tab must be capped at \
                     MAX_ACTIONS_PER_TAB, not grow with the page"
                );
                let mut survivors: Vec<String> = a
                    .keys()
                    .filter(|(t, _)| *t == 7)
                    .map(|(_, k)| k.clone())
                    .collect();
                survivors.sort();
                let mut expected: Vec<String> = (drive - MAX_ACTIONS_PER_TAB..drive)
                    .map(|hop| norm_key(&format!("https://embed.test/frame-{hop}")))
                    .collect();
                expected.sort();
                assert_eq!(
                    survivors, expected,
                    "the cap must keep the LAST MAX_ACTIONS_PER_TAB navigations and drop the \
                     oldest, so the surviving window is the tail of the drive"
                );
                let mut stamps: Vec<u64> = a.values().map(|(_, _, seq)| *seq).collect();
                stamps.sort_unstable();
                assert!(
                    stamps.windows(2).all(|w| w[0] < w[1]),
                    "stamps must be strictly increasing so 'oldest' is a total order"
                );
            }
            let newest = format!("https://embed.test/frame-{}", drive - 1);
            let chain = take_action(app, 7, &newest).expect(
                "the newest recorded navigation must survive the cap — evicting it would \
                 fail the next Response open",
            );
            assert_eq!(chain.from, "https://page.test/host");
            assert_eq!(chain.origin_target, newest);
        });
    }

    #[test]
    fn evicting_one_tabs_oldest_action_does_not_touch_another_tabs() {
        with_tmp_app(|app| {
            let actions = app.state::<NavActions>();
            note_nav(
                app,
                1,
                "https://a.test/",
                "https://a.test/quiet",
                true,
                true,
                true,
            );
            for hop in 0..(MAX_ACTIONS_PER_TAB + 5) {
                note_nav(
                    app,
                    2,
                    "https://b.test/",
                    &format!("https://b.test/noisy-{hop}"),
                    true,
                    true,
                    true,
                );
            }
            {
                let a = actions.0.lock().unwrap_or_else(|e| e.into_inner());
                assert!(
                    a.keys().any(|(t, _)| *t == 1),
                    "another tab's entries must not be evicted as overflow"
                );
            }
            assert!(
                take_action(app, 1, "https://a.test/quiet").is_some(),
                "the quiet tab's single decision must still resolve"
            );
        });
    }

    #[test]
    fn a_redirect_loop_cannot_drive_unbounded_background_tabs() {
        let b = RedirectBudget::default();
        let mut opened = 0usize;
        for i in 0..500 {
            let (from, to) = if i % 2 == 0 {
                ("https://a.test/", "https://b.test/")
            } else {
                ("https://b.test/", "https://a.test/")
            };
            if b.admit(from, to) {
                opened += 1;
                b.occupy(i as u32);
            }
        }
        assert!(
            opened <= MAX_LIVE_REDIRECT_TABS,
            "500 blocked hops across a two-key ping-pong opened {opened} background tabs; the \
             live set is capped at {MAX_LIVE_REDIRECT_TABS}"
        );
        let b2 = RedirectBudget::default();
        let mut opened2 = 0usize;
        for i in 0..500 {
            if b2.admit("https://a.test/", &format!("https://t{i}.test/")) {
                opened2 += 1;
                b2.occupy(i as u32);
            }
        }
        assert!(
            opened2 <= MAX_LIVE_REDIRECT_TABS,
            "500 blocked hops to 500 DISTINCT destinations opened {opened2} background tabs; \
             the live set is capped at {MAX_LIVE_REDIRECT_TABS}"
        );
    }

    #[test]
    fn a_released_slot_comes_back_so_later_redirects_still_work() {
        let b = RedirectBudget::default();
        let mut first = Vec::new();
        for i in 0..MAX_LIVE_REDIRECT_TABS as u32 {
            assert!(
                b.admit("https://a.test/", &format!("https://t{i}.test/")),
                "hop {i} is within budget and must be admitted"
            );
            b.occupy(i);
            first.push(i);
        }
        assert!(
            !b.admit("https://a.test/", "https://over.test/"),
            "with every slot taken, another hop must be refused"
        );
        for id in first {
            b.release(id);
        }
        assert!(
            b.admit("https://a.test/", "https://after.test/"),
            "a released slot must be reusable, otherwise the budget ratchets shut and the user \
             permanently stops seeing blocked-redirect destinations"
        );
    }

    #[test]
    fn the_same_hop_is_not_opened_twice_while_its_tab_is_live() {
        let b = RedirectBudget::default();
        assert!(
            b.admit("https://a.test/", "https://b.test/"),
            "the first hop is admitted"
        );
        b.occupy(7);
        assert!(
            !b.admit("https://a.test/", "https://b.test/"),
            "re-opening the same blocked redirect while its tab is still live just doubles the \
             tabs and the writes for no user benefit"
        );
        assert!(
            b.admit("https://c.test/", "https://d.test/"),
            "an unrelated blocked redirect must still be admitted while the budget has room"
        );
    }

    #[test]
    fn a_repeat_is_still_refused_after_the_slot_is_released() {
        let b = RedirectBudget::default();
        assert!(b.admit("https://a.test/", "https://b.test/"));
        b.occupy(7);
        b.release(7);
        assert!(
            !b.admit("https://a.test/", "https://b.test/"),
            "the dedup window must outlive the auto-close timer, or a slow loop re-opens the \
             same destination every 30 s indefinitely"
        );
    }

    #[test]
    fn the_budget_is_cheaply_clonable_for_the_timer_thread() {
        let b = RedirectBudget::default();
        let moved: RedirectBudget = b.clone();
        assert!(moved.admit("https://a.test/", "https://b.test/"));
        for i in 0..MAX_LIVE_REDIRECT_TABS as u32 {
            assert!(b.admit("https://a.test/", &format!("https://t{i}.test/")));
            b.occupy(i);
        }
        assert!(
            !moved.admit("https://a.test/", "https://fresh.test/"),
            "a clone must share state with the original, or `release` from the timer thread \
             would decrement a different set than `occupy` incremented, and the live set would \
             never come back down"
        );
        moved.release(0);
        assert!(
            b.admit("https://a.test/", "https://after-release.test/"),
            "a release through the clone must free the slot the original's `occupy` took"
        );
    }

    #[test]
    fn blocks_scripted_cross_origin_top_frame() {
        assert!(should_block(
            "https://streamex.to/watch",
            "https://google.com/",
            true,
            true
        ));
    }
    #[test]
    fn allows_same_origin() {
        assert!(!should_block(
            "https://a.com/x",
            "https://a.com/y",
            true,
            true
        ));
    }
    #[test]
    fn allows_user_gesture() {
        assert!(!should_block(
            "https://a.com/",
            "https://b.com/",
            false,
            true
        ));
    }
    #[test]
    fn allows_subframe() {
        assert!(!should_block(
            "https://a.com/",
            "https://b.com/",
            true,
            false
        ));
    }
    #[test]
    fn ignores_non_http_target() {
        assert!(!should_block("https://a.com/", "about:blank", true, true));
        assert!(!should_block(
            "https://a.com/",
            "data:text/html,x",
            true,
            true
        ));
        assert!(!should_block(
            "https://a.com/",
            "javascript:void(0)",
            true,
            true
        ));
    }
    #[test]
    fn fails_open_on_unparseable() {
        assert!(!should_block("", "https://b.com/", true, true));
        assert!(!should_block("not a url", "https://b.com/", true, true));
    }
    #[test]
    fn cross_origin_by_port_and_scheme() {
        assert!(should_block("https://a.com/", "http://a.com/", true, true));
        assert!(should_block(
            "https://a.com:8443/",
            "https://a.com/",
            true,
            true
        ));
    }

    #[test]
    fn same_site_upgrade_and_www_canonicalisation_are_not_blocked() {
        let blocked = |c: &str, t: &str| should_block(c, t, true, true);
        assert!(!blocked("http://a.com/", "https://a.com/x"));
        assert!(!blocked("https://a.com/", "https://www.a.com/"));
        assert!(!blocked("https://www.a.com/", "https://a.com/"));
        assert!(!blocked("http://a.com/", "https://www.a.com/"));
        assert!(!blocked("http://a.com:8080/", "https://a.com:8080/"));
    }

    #[test]
    fn the_same_site_relaxation_stays_narrow() {
        let blocked = |c: &str, t: &str| should_block(c, t, true, true);
        assert!(blocked("https://a.com/", "http://a.com/"));
        assert!(blocked("https://www.a.com/", "http://a.com/"));
        assert!(blocked("https://a.com/", "https://sub.a.com/"));
        assert!(blocked("https://a.com/", "https://www.b.com/"));
        assert!(blocked("https://www.a.com/", "https://www.b.a.com/"));
        assert!(blocked("https://a.com:8443/", "https://www.a.com/"));
        assert!(blocked("https://a.com/", "https://www.www.a.com/"));
        assert!(blocked("https://www.com/", "https://com/"));
    }

    #[test]
    fn pred_blocks_scripted_cross_origin_direct() {
        assert!(should_block_pred(
            true,
            "https://streamex.to/watch",
            "https://google.com/",
            false
        ));
    }
    #[test]
    fn pred_blocks_scripted_cross_origin_after_redirect() {
        assert!(should_block_pred(
            true,
            "https://streamex.to/watch",
            "https://www.google.com/",
            false
        ));
    }
    #[test]
    fn pred_allows_app_initiated_chain() {
        assert!(!should_block_pred(
            true,
            "https://old.example/",
            "https://www.google.com/",
            true
        ));
    }
    #[test]
    fn pred_allows_user_gesture_chain() {
        assert!(!should_block_pred(
            false,
            "https://app.example/",
            "https://accounts.google.com/",
            false
        ));
    }
    #[test]
    fn pred_allows_same_origin() {
        assert!(!should_block_pred(
            true,
            "https://a.com/x",
            "https://a.com/y",
            false
        ));
    }
    #[test]
    fn pred_ignores_non_http_target() {
        assert!(!should_block_pred(
            true,
            "https://a.com/",
            "about:blank",
            false
        ));
        assert!(!should_block_pred(
            true,
            "https://a.com/",
            "data:text/html,x",
            false
        ));
    }
    #[test]
    fn pred_fails_open_on_unparseable_origin() {
        assert!(!should_block_pred(true, "", "https://b.com/", false));
    }

    #[test]
    fn pending_match_is_consumed_once() {
        let p = PendingNavs::default();
        p.expect(1, "https://b.com/");
        assert!(p.take_if_match(1, "https://b.com/"));
        assert!(!p.take_if_match(1, "https://b.com/"));
    }
    #[test]
    fn pending_match_ignores_fragment_and_trailing_slash() {
        let p = PendingNavs::default();
        p.expect(1, "https://b.com/path");
        assert!(p.take_if_match(1, "https://b.com/path/#frag"));
    }
    #[test]
    fn pending_is_per_tab() {
        let p = PendingNavs::default();
        p.expect(1, "https://b.com/");
        assert!(!p.take_if_match(2, "https://b.com/"));
    }

    #[test]
    fn a_scripted_cross_origin_bounce_is_blocked_against_the_hop_that_started_it() {
        with_tmp_app(|app| {
            note_nav(
                app,
                1,
                "https://a.example/",
                "https://b.example/",
                true,
                false,
                true,
            );
            note_nav(
                app,
                1,
                "https://b.example/",
                "https://ads.tracker.example/",
                false,
                true,
                true,
            );
            assert_eq!(
                decide_at_response(app, 1, "https://ads.tracker.example/"),
                Some("https://a.example/".to_string()),
                "the chain's ORIGIN, not the redirecting hop"
            );
        });
    }

    #[test]
    fn the_app_initiated_match_against_the_chains_origin_overrides_a_scripted_hop() {
        with_tmp_app(|app| {
            expect(app, 1, "https://b.example/");
            note_nav(
                app,
                1,
                "https://a.example/",
                "https://b.example/",
                true,
                false,
                true,
            );
            note_nav(
                app,
                1,
                "https://b.example/",
                "https://b.cdn.example/",
                true,
                true,
                true,
            );
            assert_eq!(
                decide_at_response(app, 1, "https://b.cdn.example/"),
                None,
                "an app-initiated navigation is not a scripted redirect, however WebKit flags it"
            );

            note_nav(
                app,
                2,
                "https://a.example/",
                "https://b.example/",
                true,
                false,
                true,
            );
            note_nav(
                app,
                2,
                "https://b.example/",
                "https://b.cdn.example/",
                true,
                true,
                true,
            );
            assert_eq!(
                decide_at_response(app, 2, "https://b.cdn.example/"),
                Some("https://a.example/".to_string()),
                "the app-initiated match is one-shot, so a page-initiated twin is still blocked"
            );
        });
    }

    #[test]
    fn a_subframe_never_consumes_or_overwrites_the_main_frames_decision() {
        with_tmp_app(|app| {
            note_nav(
                app,
                1,
                "https://a.example/",
                "https://b.example/",
                true,
                false,
                true,
            );
            note_nav(
                app,
                1,
                "https://a.example/",
                "https://b.example/",
                true,
                false,
                false,
            );
            assert_eq!(
                decide_at_response(app, 1, "https://b.example/"),
                Some("https://a.example/".to_string())
            );
        });
    }

    #[test]
    fn a_redirect_hop_inherits_its_own_tabs_chain_and_nobody_elses() {
        with_tmp_app(|app| {
            note_nav(
                app,
                1,
                "https://a.example/",
                "https://b.example/",
                true,
                false,
                true,
            );
            note_nav(
                app,
                2,
                "https://x.example/",
                "https://y.example/",
                true,
                false,
                true,
            );
            assert_eq!(
                chain_origin(app, 1).map(|c| c.from),
                Some("https://a.example/".to_string())
            );
            assert_eq!(
                chain_origin(app, 2).map(|c| c.from),
                Some("https://x.example/".to_string())
            );
            assert!(chain_origin(app, 3).is_none());
            note_nav(
                app,
                3,
                "https://b.example/",
                "https://z.example/",
                true,
                true,
                true,
            );
            assert_eq!(
                decide_at_response(app, 3, "https://z.example/"),
                Some("https://b.example/".to_string()),
                "no chain of its own means no borrowed origin — it starts where it lands"
            );
        });
    }

    fn poison<T>(m: &Mutex<T>) {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = m.lock().expect("the mutex starts unpoisoned");
            panic!("deliberate: poison a redirect-guard store mutex");
        }));
        assert!(r.is_err(), "the helper has to poison, not merely run");
    }

    #[test]
    fn a_poisoned_pending_nav_or_chain_lock_still_answers_with_what_was_written() {
        with_tmp_app(|app| {
            expect(app, 7, "https://app.example/");
            note_nav(
                app,
                7,
                "https://from.example/",
                "https://to.example/",
                true,
                false,
                true,
            );
            assert!(
                chain_origin(app, 7).is_some(),
                "precondition: the hop seeded a chain to lose"
            );

            poison(&app.try_state::<PendingNavs>().unwrap().0);
            poison(&app.try_state::<Chains>().unwrap().0);

            expect(app, 8, "https://after.example/");
            let pending = app.try_state::<PendingNavs>().unwrap();
            assert!(pending.take_if_match(8, "https://after.example/"));
            assert!(pending.take_if_match(7, "https://app.example/"));
            assert!(
                !pending.take_if_match(7, "https://app.example/"),
                "the match is consumed once, poison or not"
            );

            let chain = chain_origin(app, 7).expect("the chain survived the poisoned lock");
            assert_eq!(chain.origin_target, "https://to.example/");
            assert!(
                chain.scripted,
                "its trust inputs survive too, not just its presence"
            );
            clear_chain(app, 7);
            assert!(chain_origin(app, 7).is_none());
        });
    }

    #[test]
    fn a_poisoned_budget_or_correlation_lock_still_honours_what_it_recorded() {
        with_tmp_app(|app| {
            let budget = app.try_state::<RedirectBudget>().unwrap();
            assert!(
                budget.admit("https://a.example/", "https://b.example/"),
                "precondition: the first hop was admitted"
            );
            note_nav(
                app,
                3,
                "https://a.example/",
                "https://b.example/",
                true,
                false,
                true,
            );

            poison(&budget.0);
            poison(&app.try_state::<NavActions>().unwrap().0);

            assert!(!budget.admit("https://a.example/", "https://b.example/"));
            assert!(budget.admit("https://a.example/", "https://c.example/"));

            assert_eq!(
                decide_at_response(app, 3, "https://b.example/"),
                Some("https://a.example/".to_string())
            );

            note_nav(
                app,
                4,
                "https://x.example/",
                "https://y.example/",
                true,
                false,
                true,
            );
            clear_tab_actions(app, 4);
            assert_eq!(decide_at_response(app, 4, "https://y.example/"), None);

            note_nav(
                app,
                5,
                "https://r.example/",
                "https://s.example/",
                true,
                false,
                true,
            );
            assert_eq!(
                decide_at_response(app, 5, "https://s.example/"),
                Some("https://r.example/".to_string())
            );
        });
    }

    #[test]
    fn the_single_phase_path_seeds_the_same_chain_the_two_phase_path_does() {
        with_tmp_app(|app| {
            assert_eq!(
                block_at_start(
                    app,
                    10,
                    "https://from.example/",
                    "https://to.example/",
                    true,
                    false
                ),
                Some("https://from.example/".to_string())
            );
            let chain = chain_origin(app, 10).expect("the single-phase path seeds Chains too");
            assert_eq!(chain.from, "https://from.example/");
            assert_eq!(chain.origin_target, "https://to.example/");
            assert!(chain.scripted && !chain.app_initiated);
            assert_eq!(
                block_at_start(
                    app,
                    10,
                    "https://to.example/",
                    "https://ads.example/",
                    true,
                    true
                ),
                Some("https://from.example/".to_string())
            );

            expect(app, 11, "https://elsewhere.example/");
            assert_eq!(
                block_at_start(
                    app,
                    11,
                    "https://x.example/",
                    "https://elsewhere.example/",
                    true,
                    true
                ),
                None,
                "an app-initiated destination is never blocked, with or without a chain"
            );
            assert_eq!(
                block_at_start(
                    app,
                    11,
                    "https://x.example/",
                    "https://ads.example/",
                    true,
                    true
                ),
                Some("https://x.example/".to_string()),
                "the match was one-shot, so the next hop is scripted again"
            );
        });
    }

    #[test]
    fn a_poisoned_chain_lock_still_carries_a_single_phase_hops_chain() {
        with_tmp_app(|app| {
            note_nav(
                app,
                5,
                "https://m.example/",
                "https://n.example/",
                true,
                false,
                true,
            );
            assert!(
                chain_origin(app, 5).is_some(),
                "precondition: a chain exists"
            );
            poison(&app.try_state::<Chains>().unwrap().0);

            let seeded = chain_origin(app, 5).expect("the chain survived the poisoned lock");
            assert_eq!(seeded.origin_target, "https://n.example/");

            assert_eq!(
                block_at_start(
                    app,
                    12,
                    "https://p.example/",
                    "https://q.example/",
                    true,
                    false
                ),
                Some("https://p.example/".to_string())
            );
            let chain = chain_origin(app, 12).expect("the write went through the poison");
            assert_eq!(chain.origin_target, "https://q.example/");
            assert_eq!(
                block_at_start(
                    app,
                    12,
                    "https://q.example/",
                    "https://ads.example/",
                    true,
                    true
                ),
                Some("https://p.example/".to_string()),
                "and the chain written through the poison still drives the redirect hop"
            );

            note_nav(
                app,
                13,
                "https://r.example/",
                "https://s.example/",
                true,
                false,
                true,
            );
            let two_phase = chain_origin(app, 13).expect("the write went through the poison");
            assert_eq!(two_phase.origin_target, "https://s.example/");
        });
    }
}
