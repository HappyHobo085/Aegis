// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock_engine.rs
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;

static ENABLED: AtomicBool = AtomicBool::new(true);
static ALLOWLIST: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

fn allowlist() -> &'static Mutex<Vec<String>> {
    ALLOWLIST.get_or_init(|| Mutex::new(Vec::new()))
}

#[cfg(any(target_os = "android", test))]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn set_policy(enabled: bool, allowlisted_hosts: &[String]) {
    ENABLED.store(enabled, Ordering::Relaxed);
    let mut a = allowlist().lock().unwrap_or_else(|e| e.into_inner());
    a.clear();
    a.extend(allowlisted_hosts.iter().map(|h| h.to_ascii_lowercase()));
}

pub fn host_is_allowlisted(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    let g = allowlist().lock().unwrap_or_else(|e| e.into_inner());
    crate::adblock::host_covered(&g, host)
}

fn host_of(url: &str) -> Option<String> {
    let authority = url.split("://").nth(1)?.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

struct Query {
    url: String,
    source: String,
    rtype: String,
    reply: Sender<Verdict>,
    seq: u64,
}

struct Verdict {
    seq: u64,
    blocked: bool,
}

enum Msg {
    Query(Query),
}

const QUERY_TIMEOUT: Duration = Duration::from_secs(5);

fn build_engine(extra: &[String]) -> Engine {
    let mut set = FilterSet::new(false);
    for list in crate::adblock_lists::ALL {
        set.add_filter_list(list.to_string(), ParseOptions::default());
    }
    for text in extra {
        set.add_filter_list(text.clone(), ParseOptions::default());
    }
    Engine::new_with_filter_set(set)
}

const VERDICT_CACHE_MAX: usize = 4096;

struct VerdictCache {
    map: HashMap<(String, String, String), bool>,
}

impl VerdictCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }

    fn get(&self, key: &(String, String, String)) -> Option<bool> {
        self.map.get(key).copied()
    }

    fn put(&mut self, key: (String, String, String), blocked: bool) {
        if self.map.len() >= VERDICT_CACHE_MAX {
            self.map.clear();
        }
        self.map.insert(key, blocked);
    }
}

#[cfg(test)]
static MATCHED_URLS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[cfg(test)]
fn record_match(url: &str) {
    MATCHED_URLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(url.to_string());
}

#[cfg(test)]
pub fn match_count_for(url: &str) -> usize {
    MATCHED_URLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|u| u.as_str() == url)
        .count()
}

static TX: Mutex<Option<Sender<Msg>>> = Mutex::new(None);

static BUILD_LOCK: Mutex<()> = Mutex::new(());

fn tx() -> Sender<Msg> {
    let mut g = TX.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = g.as_ref() {
        return t.clone();
    }
    let t = spawn_engine_thread(Vec::new(), None);
    *g = Some(t.clone());
    t
}

fn spawn_engine_thread(
    extra: Vec<String>,
    ready: Option<std::sync::mpsc::SyncSender<bool>>,
) -> Sender<Msg> {
    let (tx, rx) = channel::<Msg>();
    std::thread::spawn(move || {
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_engine(&extra)));
        let engine = match built {
            Ok(e) => e,
            Err(_) => {
                eprintln!("[aegis-adblock] engine build panicked; keeping the previous engine");
                if let Some(r) = ready {
                    let _ = r.send(false);
                }
                return;
            }
        };
        if let Some(r) = ready {
            let _ = r.send(true);
        }
        serve(engine, rx);
    });
    tx
}

fn serve(engine: Engine, rx: std::sync::mpsc::Receiver<Msg>) {
    let mut cache = VerdictCache::new();
    while let Ok(msg) = rx.recv() {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match &msg {
            Msg::Query(q) => {
                let key = (q.url.clone(), q.source.clone(), q.rtype.clone());
                let blocked = match cache.get(&key) {
                    Some(known) => known,
                    None => {
                        let b = match Request::new(&q.url, &q.source, &q.rtype, "") {
                            Ok(req) => {
                                #[cfg(test)]
                                record_match(&q.url);
                                engine.check_network_request(&req).should_block()
                            }
                            Err(_) => false,
                        };
                        cache.put(key, b);
                        b
                    }
                };
                let _ = q.reply.send(Verdict {
                    seq: q.seq,
                    blocked,
                });
            }
        }));
        if outcome.is_err() {
            eprintln!("[aegis-adblock] engine panic recovered; keeping the engine");
            let Msg::Query(q) = &msg;
            let _ = q.reply.send(Verdict {
                seq: q.seq,
                blocked: false,
            });
        }
    }
}

pub fn reload_lists(extra_lists: Vec<String>) {
    {
        let mut pending = PENDING_RELOAD.lock().unwrap_or_else(|e| e.into_inner());
        pending.clone_from(&extra_lists);
        if PENDING_QUEUED.swap(true, Ordering::AcqRel) {
            return;
        }
    }
    #[cfg(test)]
    IN_FLIGHT.fetch_add(1, Ordering::AcqRel);
    std::thread::spawn(|| {
        let _order = BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let extra = {
            let mut pending = PENDING_RELOAD.lock().unwrap_or_else(|e| e.into_inner());
            let extra = std::mem::take(&mut *pending);
            PENDING_QUEUED.store(false, Ordering::Release);
            extra
        };
        #[cfg(test)]
        build_gate_tick();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let next = spawn_engine_thread(extra, Some(ready_tx));
        if ready_rx.recv().unwrap_or(false) {
            *TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(next);
            #[cfg(test)]
            REBUILDS.fetch_add(1, Ordering::Relaxed);
        }
        #[cfg(test)]
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
    });
}

#[cfg(test)]
static IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static PENDING_RELOAD: Mutex<Vec<String>> = Mutex::new(Vec::new());
static PENDING_QUEUED: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
static REBUILDS: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
static BUILD_GATE: Mutex<
    Option<(
        std::sync::mpsc::SyncSender<()>,
        std::sync::mpsc::Receiver<()>,
    )>,
> = Mutex::new(None);

#[cfg(test)]
fn build_gate_tick() {
    let gate = BUILD_GATE.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((parked, resume)) = gate {
        let _ = parked.send(());
        let _ = resume.recv();
    }
}

#[cfg(test)]
fn wait_for_reload() {
    let deadline = Instant::now() + Duration::from_secs(60);
    while (PENDING_QUEUED.load(Ordering::Acquire) || IN_FLIGHT.load(Ordering::Acquire) > 0)
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
fn rebuild_count() -> u64 {
    REBUILDS.load(Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    static LAST_QUERY_UNANSWERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn mark_query_unanswered() {
    LAST_QUERY_UNANSWERED.with(|unanswered| unanswered.set(true));
}

#[cfg(not(test))]
#[inline]
fn mark_query_unanswered() {}

#[cfg(test)]
fn last_query_was_unanswered() -> bool {
    LAST_QUERY_UNANSWERED.with(|unanswered| unanswered.get())
}

pub fn should_block(url: &str, source_url: &str, request_type: &str) -> bool {
    #[cfg(test)]
    LAST_QUERY_UNANSWERED.with(|unanswered| unanswered.set(false));
    if !ENABLED.load(Ordering::Relaxed) {
        return false;
    }
    if let Some(host) = host_of(source_url) {
        if host_is_allowlisted(&host) {
            return false;
        }
    }
    REPLY.with(|(reply, answer)| {
        let seq = next_seq();
        let q = Query {
            url: url.to_owned(),
            source: source_url.to_owned(),
            rtype: request_type.to_owned(),
            reply: reply.clone(),
            seq,
        };
        if tx().send(Msg::Query(q)).is_err() {
            mark_query_unanswered();
            return false;
        }
        let deadline = Instant::now() + QUERY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match answer.recv_timeout(left) {
                Ok(v) if v.seq == seq => return v.blocked,
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => {
                    mark_query_unanswered();
                    return false;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    mark_query_unanswered();
                    return false;
                }
            }
        }
    })
}

fn next_seq() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

thread_local! {
    static REPLY: (Sender<Verdict>, Receiver<Verdict>) = channel();
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn is_unwanted_popup(url: &str, opener_url: &str) -> bool {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    if u.is_empty() || lower.starts_with("about:") || lower.starts_with("javascript:") {
        return true;
    }
    should_block(url, opener_url, "document")
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeAdblock_shouldBlock(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    url: jni::objects::JString,
    source_url: jni::objects::JString,
    request_type: jni::objects::JString,
) -> jni::sys::jboolean {
    let url: String = env.get_string(&url).map(|s| s.into()).unwrap_or_default();
    let source: String = env
        .get_string(&source_url)
        .map(|s| s.into())
        .unwrap_or_default();
    let rtype: String = env
        .get_string(&request_type)
        .map(|s| s.into())
        .unwrap_or_default();
    match crate::ffi_guard(|| should_block(&url, &source, &rtype)) {
        Some(blocked) => blocked as jni::sys::jboolean,
        None => {
            eprintln!("[aegis-adblock] should_block panicked; failing open for this request");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_of_stops_at_a_query_or_fragment() {
        assert_eq!(
            super::host_of("https://Site.Example?x=1").as_deref(),
            Some("site.example")
        );
        assert_eq!(
            super::host_of("https://site.example#top").as_deref(),
            Some("site.example")
        );
        assert_eq!(
            super::host_of("https://site.example:8443/p").as_deref(),
            Some("site.example")
        );
    }

    use super::{
        is_unwanted_popup, last_query_was_unanswered, mark_query_unanswered, match_count_for,
        rebuild_count, reload_lists, set_policy, should_block, wait_for_reload, Duration, Instant,
        Verdict, BUILD_GATE, REPLY,
    };

    #[test]
    fn the_reload_flag_and_value_change_under_one_lock() {
        let prod = crate::test_support::rust_production_source(include_str!("adblock_engine.rs"));
        let body = prod
            .split("pub fn reload_lists(")
            .nth(1)
            .and_then(|b| b.split("\n}\n").next())
            .expect("reload_lists body");
        let lines: Vec<&str> = body.lines().map(str::trim).collect();
        let held = |needle: &str| {
            let at = lines
                .iter()
                .position(|l| l.contains(needle))
                .unwrap_or_else(|| panic!("{needle} missing from reload_lists"));
            let lock = lines[..at]
                .iter()
                .rposition(|l| l.starts_with("let mut pending = PENDING_RELOAD.lock()"))
                .unwrap_or_else(|| {
                    panic!("{needle} is not preceded by a held PENDING_RELOAD guard")
                });
            assert!(
                !lines[lock..at].iter().any(|l| l.starts_with('}')),
                "{needle} runs after the PENDING_RELOAD guard was dropped"
            );
        };
        held("PENDING_QUEUED.swap(true");
        held("PENDING_QUEUED.store(false");
    }

    const CACHE_PROBE_URL: &str = "https://cache-probe.example/assets/only-me-7f3a.js";
    const CACHE_PROBE_PAGE: &str = "https://cache-probe.example/page";

    #[test]
    fn repeated_queries_are_answered_without_re_running_the_engine_match() {
        let _guard = crate::test_support::lock();
        let before = match_count_for(CACHE_PROBE_URL);
        for _ in 0..5 {
            let _ = should_block(CACHE_PROBE_URL, CACHE_PROBE_PAGE, "other");
        }
        let matches = match_count_for(CACHE_PROBE_URL) - before;
        assert!(
            matches <= 1,
            "five identical queries ran the engine match {matches} times; the verdict cache \
             is not being consulted"
        );
    }

    #[test]
    fn a_filter_reload_invalidates_every_memoised_verdict() {
        let _guard = crate::test_support::lock();
        let _ = should_block(CACHE_PROBE_URL, CACHE_PROBE_PAGE, "other");
        let warm = match_count_for(CACHE_PROBE_URL);
        let _ = should_block(CACHE_PROBE_URL, CACHE_PROBE_PAGE, "other");
        assert_eq!(
            match_count_for(CACHE_PROBE_URL),
            warm,
            "precondition: the repeat query must be a cache hit, or this test proves nothing"
        );

        reload_lists(vec![
            "||cache-probe.example/assets/only-me-7f3a.js^".to_string()
        ]);
        wait_for_reload();

        let blocked_now = should_block(CACHE_PROBE_URL, CACHE_PROBE_PAGE, "other");
        assert!(
            blocked_now,
            "a freshly added filter must take effect on a URL whose old verdict was cached"
        );
        assert!(
            match_count_for(CACHE_PROBE_URL) > warm,
            "the post-reload query must have re-run the match, i.e. the cache was cleared"
        );
        reload_lists(vec![]);
        settle_after_reload(
            CACHE_PROBE_URL,
            CACHE_PROBE_PAGE,
            "other",
            "the cache probe's own filter must not survive into the next test",
        );
    }

    #[test]
    fn unwanted_popup_drops_blank_and_script_shells() {
        let _guard = crate::test_support::lock();
        assert!(is_unwanted_popup("about:blank", "https://site.example"));
        assert!(is_unwanted_popup("", "https://site.example"));
        assert!(is_unwanted_popup("  ", "https://site.example"));
        assert!(is_unwanted_popup(
            "javascript:void(0)",
            "https://site.example"
        ));
        assert!(is_unwanted_popup("ABOUT:BLANK", "https://site.example"));
        assert!(!is_unwanted_popup(
            "https://example.org/article",
            "https://site.example"
        ));
    }

    fn wait_until_engine_blocks(url: &str, source: &str, rtype: &str) -> bool {
        wait_until_engine_blocks_for(url, source, rtype, Duration::from_secs(30))
    }

    fn wait_until_engine_blocks_for(
        url: &str,
        source: &str,
        rtype: &str,
        deadline: Duration,
    ) -> bool {
        let started = std::time::Instant::now();
        loop {
            let blocked = should_block(url, source, rtype);
            if blocked || !last_query_was_unanswered() {
                return blocked;
            }
            if started.elapsed() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn verdict_of(url: &str, source: &str, rtype: &str) -> bool {
        let started = std::time::Instant::now();
        let deadline = Duration::from_secs(30);
        loop {
            let blocked = should_block(url, source, rtype);
            if blocked || !last_query_was_unanswered() {
                return blocked;
            }
            if started.elapsed() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn settle_after_reload(probe: &str, source: &str, rtype: &str, why: &str) {
        wait_for_reload();
        let matches_before = match_count_for(probe);
        assert!(
            !verdict_of(probe, source, rtype),
            "{why}: the probe domain must be allowed again once the rebuild has landed"
        );
        assert!(
            match_count_for(probe) > matches_before,
            "{why}: the probe must have been re-matched, so the `false` above came from the \
             rebuilt engine and not from a fail-open timeout"
        );
    }

    #[test]
    fn a_query_during_a_rebuild_is_answered_by_the_previous_engine() {
        let _guard = crate::test_support::lock();
        assert!(wait_until_engine_blocks(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script"
        ));
        let (parked_tx, parked_rx) = std::sync::mpsc::sync_channel(0);
        let (resume_tx, resume_rx) = std::sync::mpsc::sync_channel(0);
        *BUILD_GATE.lock().unwrap() = Some((parked_tx, resume_rx));
        reload_lists(vec!["||during-rebuild.example^".to_string()]);
        parked_rx.recv().expect("the rebuild parked");

        let started = Instant::now();
        let blocked = should_block(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script",
        );
        let waited = started.elapsed();
        let unanswered = last_query_was_unanswered();
        resume_tx.send(()).expect("resume the rebuild");
        assert!(
            !unanswered,
            "the query must be ANSWERED, not timed out (waited {waited:?})"
        );
        assert!(
            blocked,
            "the previous engine still blocks a bundled ad host"
        );
        assert!(
            waited < Duration::from_secs(1),
            "answered promptly, waited {waited:?}"
        );

        wait_for_reload();
        assert!(verdict_of(
            "https://during-rebuild.example/x",
            "https://site.example",
            "script"
        ));
        reload_lists(vec![]);
        wait_for_reload();
        settle_after_reload(
            "https://during-rebuild.example/x",
            "https://site.example",
            "script",
            "the rebuild probe must not survive into the next test",
        );
    }

    #[test]
    fn a_late_reply_from_a_timed_out_query_is_never_read_as_this_querys_answer() {
        let _guard = crate::test_support::lock();
        assert!(wait_until_engine_blocks(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script"
        ));
        REPLY.with(|(reply, _answer)| {
            let _ = reply.send(Verdict {
                seq: u64::MAX,
                blocked: true,
            });
        });
        assert!(
            !should_block(
                "https://stale-reply-probe.example/app.js",
                "https://site.example",
                "script"
            ),
            "a leftover verdict from a timed-out query must not answer this one"
        );
        assert!(should_block(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script"
        ));
    }

    #[test]
    fn a_burst_of_reload_requests_ends_on_the_last_one() {
        let _guard = crate::test_support::lock();
        assert!(wait_until_engine_blocks(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script"
        ));
        for round in 0..3 {
            let before = rebuild_count();
            for i in 0..200 {
                reload_lists(vec![format!("||superseded-{i}.example^")]);
            }
            reload_lists(vec![format!("||coalesce-final-{round}.example^")]);
            loop {
                if should_block(
                    &format!("https://coalesce-final-{round}.example/x"),
                    "https://site.example",
                    "script",
                ) {
                    break;
                }
            }
            let rebuilds = rebuild_count() - before;
            assert!(
                rebuilds <= 4,
                "a burst of 201 reload requests must collapse into a couple of rebuilds, \
                 not {rebuilds} (round {round})"
            );
            for i in [0usize, 100, 199] {
                assert!(
                    !should_block(
                        &format!("https://superseded-{i}.example/x"),
                        "https://site.example",
                        "script"
                    ),
                    "an earlier reload in the burst must not survive (round {round})"
                );
            }
        }
        reload_lists(vec![]);
        settle_after_reload(
            "https://superseded-0.example/x",
            "https://site.example",
            "script",
            "a burst filter must not survive into the next test",
        );
    }

    #[test]
    fn the_unanswered_flag_distinguishes_a_real_verdict_from_a_timeout() {
        let _guard = crate::test_support::lock();
        assert!(wait_until_engine_blocks(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script"
        ));
        should_block(
            "https://example.org/somewhere",
            "https://example.org/",
            "script",
        );
        assert!(
            !last_query_was_unanswered(),
            "an answered query must not report itself unanswered, or the helper would \\
             treat a real verdict as a timeout and keep retrying"
        );
        mark_query_unanswered();
        assert!(
            last_query_was_unanswered(),
            "a query the engine never answered must be visible as such"
        );
        should_block(
            "https://example.net/elsewhere",
            "https://example.net/",
            "script",
        );
        assert!(
            !last_query_was_unanswered(),
            "the following answered query must clear the flag, or the helper would give up \\
             on the next call before the engine ever spoke"
        );
    }

    #[test]
    fn the_warm_up_helper_gives_up_on_a_host_no_list_blocks() {
        let _guard = crate::test_support::lock();
        assert!(
            !wait_until_engine_blocks_for(
                "https://warm-up-never-blocks.example/app.js",
                "https://site.example",
                "script",
                Duration::from_millis(300),
            ),
            "the helper must give up and report false on a host no list blocks"
        );
    }

    #[test]
    fn blocks_ads_and_honors_toggle_and_allowlist() {
        let _guard = crate::test_support::lock();
        let _ = wait_until_engine_blocks(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script",
        );
        assert!(
            verdict_of(
                "https://adnxs.com/tag.js",
                "https://news.example.com",
                "script"
            ),
            "a known ad/tracker domain must be blocked"
        );
        assert!(
            verdict_of(
                "https://www.google-analytics.com/analytics.js",
                "https://news.example.com",
                "script"
            ),
            "an analytics tracker (EasyPrivacy) must be blocked"
        );
        assert!(
            verdict_of(
                "https://sb.scorecardresearch.com/beacon.js",
                "https://news.example.com",
                "script"
            ),
            "a comScore tracker (EasyPrivacy) must be blocked"
        );
        assert!(
            verdict_of(
                "https://cupcake.limbycocking.cfd/banner.jpg",
                "https://streamex.sh/watch",
                "image"
            ),
            "a rotating .cfd malvertising domain must be blocked by the abuse-TLD list"
        );
        assert!(
            verdict_of(
                "https://1x39.r5zkgi2ufhmkn5ty2i.cfd/x",
                "https://streamex.sh/watch",
                "script"
            ),
            "any .cfd host must be blocked regardless of the random subdomain"
        );
        assert!(
            !verdict_of(
                "https://cfd.example.com/app.js",
                "https://example.com",
                "script"
            ),
            "a host that merely contains 'cfd' as a non-TLD label must NOT be blocked"
        );
        assert!(
            !verdict_of("https://example.com/", "https://example.com/", "document"),
            "a normal first-party page must not be blocked"
        );
        assert!(
            !verdict_of(
                "https://example.com/styles.css",
                "https://example.com/",
                "stylesheet"
            ),
            "a normal first-party asset must not be blocked"
        );
        assert!(
            verdict_of(
                "https://adnxs.com/popunder",
                "https://news.example.com",
                "document"
            ),
            "an ad-domain pop-under (document) must be blocked"
        );
        assert!(
            !verdict_of(
                "https://example.org/article",
                "https://news.example.com",
                "document"
            ),
            "a legit target=_blank link (clean domain) must still open"
        );
        assert!(
            is_unwanted_popup("https://adnxs.com/popunder", "https://news.example.com"),
            "an ad-domain pop-under must be dropped"
        );

        set_policy(false, &[]);
        assert!(
            !verdict_of(
                "https://adnxs.com/tag.js",
                "https://news.example.com",
                "script"
            ),
            "with ad-block off, even ad domains are allowed"
        );

        set_policy(true, &["news.example.com".to_string()]);
        assert!(
            !verdict_of(
                "https://adnxs.com/tag.js",
                "https://news.example.com/article",
                "script"
            ),
            "ads on an allowlisted page must be allowed"
        );
        assert!(
            verdict_of(
                "https://adnxs.com/tag.js",
                "https://other.example.org/",
                "script"
            ),
            "ads on a non-allowlisted page must still block"
        );

        set_policy(true, &[]);
        assert!(verdict_of(
            "https://adnxs.com/tag.js",
            "https://news.example.com",
            "script"
        ));

        reload_lists(vec!["||reloadtest.example^".to_string()]);
        wait_for_reload();
        assert!(
            verdict_of(
                "https://reloadtest.example/x",
                "https://site.example",
                "script"
            ),
            "a reloaded custom filter must take effect"
        );
        assert!(
            verdict_of(
                "https://adnxs.com/tag.js",
                "https://news.example.com",
                "script"
            ),
            "the bundled lists still apply after a reload"
        );
        reload_lists(vec![]);
        wait_for_reload();
        assert!(
            !verdict_of(
                "https://reloadtest.example/x",
                "https://site.example",
                "script"
            ),
            "after reloading without the custom filter, it no longer blocks"
        );
    }
}
