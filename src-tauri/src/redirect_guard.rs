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
mod tests;
