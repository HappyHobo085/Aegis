// Design notes: src-tauri/DESIGN-NOTES.md § src/proxy.rs
use serde_json::Value;
use std::net::ToSocketAddrs;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ProxyConfig {
    pub mode: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    #[serde(rename = "bypassHosts")]
    pub bypass_hosts: Vec<String>,
}

impl ProxyConfig {
    pub fn from_value(v: &serde_json::Value) -> Self {
        let mode = v
            .get("mode")
            .and_then(|m| m.as_str())
            .unwrap_or("off")
            .trim()
            .to_string();

        let scheme = v
            .get("scheme")
            .and_then(|s| s.as_str())
            .unwrap_or("http")
            .trim()
            .to_string();

        let host = v
            .get("host")
            .and_then(|h| h.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let host = if is_valid_proxy_host(&host) {
            host
        } else {
            String::new()
        };

        let port_raw = v.get("port").and_then(|p| p.as_u64()).unwrap_or(0);
        let port: u16 = if (1..=65535).contains(&port_raw) {
            port_raw as u16
        } else {
            0
        };

        let bypass_hosts = v
            .get("bypassHosts")
            .and_then(|b| b.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| is_valid_bypass_host(s))
                    .collect()
            })
            .unwrap_or_default();

        ProxyConfig {
            mode,
            scheme,
            host,
            port,
            bypass_hosts,
        }
    }

    pub fn is_active(&self) -> bool {
        self.mode == "proxy"
            && (self.scheme == "http" || self.scheme == "socks5")
            && !self.host.is_empty()
            && self.port >= 1
    }

    pub fn default_uri(&self) -> Option<String> {
        if !self.is_active() {
            return None;
        }
        Some(format!("{}://{}:{}", self.scheme, self.host, self.port))
    }
}

fn is_valid_proxy_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']' | '%')
        })
}

fn is_valid_bypass_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '.' | '-' | '_' | ':' | '*' | '[' | ']' | '%' | '/' | '<' | '>'
                )
        })
}

pub struct ProxyState(pub Mutex<ProxyConfig>);

impl Default for ProxyState {
    fn default() -> Self {
        ProxyState(Mutex::new(ProxyConfig {
            mode: "off".into(),
            scheme: "http".into(),
            host: String::new(),
            port: 8080,
            bypass_hosts: vec![],
        }))
    }
}

pub fn current<R: Runtime>(app: &AppHandle<R>) -> ProxyConfig {
    if let Some(st) = app.try_state::<ProxyState>() {
        return st.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
    }
    ProxyConfig::from_value(&crate::settings::proxy_config(app))
}

fn state_json<R: Runtime>(app: &AppHandle<R>) -> Value {
    let cfg = current(app);
    let active = cfg.is_active();
    let uri = cfg.default_uri();
    serde_json::json!({
        "mode": cfg.mode,
        "scheme": cfg.scheme,
        "host": cfg.host,
        "port": cfg.port,
        "bypassHosts": cfg.bypass_hosts,
        "active": active,
        "uri": uri,
    })
}

pub fn apply_to_tab<R: Runtime>(app: &AppHandle<R>, id: u32) {
    let cfg = current(app);
    #[cfg(target_os = "linux")]
    crate::linux_layout::apply_proxy_label(app, &crate::nav::content_label(id), &cfg);
    #[cfg(target_os = "macos")]
    let _ = (id, cfg);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (id, cfg);
}

pub fn apply<R: Runtime>(app: &AppHandle<R>) {
    if let Some(s) = app.try_state::<crate::tabs::Tabs>() {
        let ids: Vec<u32> = s.reg.lock().unwrap_or_else(|e| e.into_inner()).all_ids();
        for id in ids {
            apply_to_tab(app, id);
        }
    }
    #[cfg(target_os = "android")]
    note_config(&current(app));
    crate::emit_event(app, "proxy.state", state_json(app));
}

#[cfg(target_os = "android")]
static ANDROID_PROXY_CONFIG: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

#[cfg(target_os = "android")]
pub fn note_config(cfg: &ProxyConfig) {
    let json = serde_json::to_string(cfg).unwrap_or_default();
    if let Ok(mut g) = ANDROID_PROXY_CONFIG.write() {
        *g = json;
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeProxy_proxyConfig<'a>(
    env: jni::JNIEnv<'a>,
    _this: jni::objects::JObject<'a>,
) -> jni::sys::jstring {
    let result = std::panic::catch_unwind(|| {
        ANDROID_PROXY_CONFIG
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    });
    let json = result.unwrap_or_default();
    match env.new_string(json) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "proxy.getState" => Some(Ok(state_json(app))),

        "proxy.setConfig" | "proxy.clear" => {
            let cfg = if channel == "proxy.clear" {
                ProxyConfig {
                    mode: "off".into(),
                    ..current(app)
                }
            } else {
                ProxyConfig::from_value(payload.get("config").unwrap_or(&Value::Null))
            };
            let cfg_value = serde_json::to_value(&cfg).unwrap_or(Value::Null);
            if let Err(e) = crate::settings::apply_local(
                app,
                &serde_json::json!({ "partial": { "proxy": cfg_value } }),
            ) {
                return Some(Err(e));
            }
            if let Some(st) = app.try_state::<ProxyState>() {
                *st.0.lock().unwrap_or_else(|e| e.into_inner()) = cfg;
            }
            apply(app);
            Some(Ok(state_json(app)))
        }

        "proxy.testConnection" => {
            let cfg = ProxyConfig::from_value(payload.get("config").unwrap_or(&Value::Null));
            Some(Ok(test_connection_bounded(cfg)))
        }

        _ => None,
    }
}

fn test_connection(cfg: &ProxyConfig) -> Value {
    if cfg.host.is_empty() {
        return serde_json::json!({ "ok": false, "error": "host is empty" });
    }
    let addr_str = format!("{}:{}", cfg.host, cfg.port);
    let t0 = std::time::Instant::now();
    match addr_str.to_socket_addrs().ok().and_then(|mut a| a.next()) {
        None => serde_json::json!({
            "ok": false,
            "error": format!("could not resolve '{addr_str}'"),
        }),
        Some(addr) => {
            match std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)) {
                Ok(_) => {
                    let ms = t0.elapsed().as_millis() as u64;
                    serde_json::json!({ "ok": true, "latencyMs": ms })
                }
                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
            }
        }
    }
}

const PROBE_BUDGET: Duration = Duration::from_secs(4);

fn await_probe<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    budget: Duration,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.recv_timeout(budget).ok()
}

pub fn test_connection_bounded(cfg: ProxyConfig) -> Value {
    test_connection_within(move || test_connection(&cfg), PROBE_BUDGET)
}

fn test_connection_within(
    work: impl FnOnce() -> Value + Send + 'static,
    budget: Duration,
) -> Value {
    match await_probe(work, budget) {
        Some(v) => v,
        None => serde_json::json!({
            "ok": false,
            "error": format!(
                "probe timed out after {}s (the host may be unreachable, or DNS is not responding)",
                budget.as_secs()
            ),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn from_value_applies_defaults_and_clamps() {
        let v = serde_json::json!({ "mode": "proxy", "scheme": "socks5", "host": "10.0.0.9", "port": 1080 });
        let c = ProxyConfig::from_value(&v);
        assert_eq!(c.mode, "proxy");
        assert_eq!(c.scheme, "socks5");
        assert_eq!(c.host, "10.0.0.9");
        assert_eq!(c.port, 1080);
        let d = ProxyConfig::from_value(&serde_json::json!({}));
        assert_eq!(d.mode, "off");
        assert!(!d.is_active());
        let bad = ProxyConfig::from_value(
            &serde_json::json!({ "mode": "proxy", "host": "h", "port": 0 }),
        );
        assert!(!bad.is_active());
    }

    #[test]
    fn is_active_requires_on_mode_host_port_scheme() {
        let on = ProxyConfig {
            mode: "proxy".into(),
            scheme: "http".into(),
            host: "p.example".into(),
            port: 8080,
            bypass_hosts: vec![],
        };
        assert!(on.is_active());
        let off = ProxyConfig {
            mode: "off".into(),
            ..on.clone()
        };
        assert!(!off.is_active());
        let nohost = ProxyConfig {
            host: "".into(),
            ..on.clone()
        };
        assert!(!nohost.is_active());
        let badscheme = ProxyConfig {
            scheme: "ftp".into(),
            ..on.clone()
        };
        assert!(!badscheme.is_active());
    }

    #[test]
    fn default_uri_builds_scheme_host_port_or_none_when_off() {
        let http = ProxyConfig {
            mode: "proxy".into(),
            scheme: "http".into(),
            host: "p".into(),
            port: 3128,
            bypass_hosts: vec![],
        };
        assert_eq!(http.default_uri().as_deref(), Some("http://p:3128"));
        let socks = ProxyConfig {
            scheme: "socks5".into(),
            ..http.clone()
        };
        assert_eq!(socks.default_uri().as_deref(), Some("socks5://p:3128"));
        assert_eq!(
            ProxyConfig {
                mode: "off".into(),
                ..http
            }
            .default_uri(),
            None
        );
    }

    #[test]
    fn port_boundary_values() {
        let c = ProxyConfig::from_value(
            &serde_json::json!({ "mode": "proxy", "scheme": "http", "host": "h", "port": 1 }),
        );
        assert!(c.is_active());
        assert_eq!(c.port, 1);
        let c = ProxyConfig::from_value(
            &serde_json::json!({ "mode": "proxy", "scheme": "http", "host": "h", "port": 65535 }),
        );
        assert!(c.is_active());
        assert_eq!(c.port, 65535);
        let c = ProxyConfig::from_value(
            &serde_json::json!({ "mode": "proxy", "scheme": "http", "host": "h", "port": 65536 }),
        );
        assert!(!c.is_active());
        assert_eq!(c.port, 0);
    }

    #[test]
    fn bypass_parsing_splits_and_trims() {
        let v = serde_json::json!({
            "mode": "proxy", "scheme": "http", "host": "h", "port": 8080,
            "bypassHosts": ["localhost", " 127.0.0.1 ", "::1", "", "internal.corp"]
        });
        let c = ProxyConfig::from_value(&v);
        assert_eq!(
            c.bypass_hosts,
            vec!["localhost", "127.0.0.1", "::1", "internal.corp"]
        );
    }

    #[test]
    fn bypass_missing_yields_empty_vec() {
        let v = serde_json::json!({ "mode": "proxy", "scheme": "http", "host": "h", "port": 8080 });
        let c = ProxyConfig::from_value(&v);
        assert!(c.bypass_hosts.is_empty());
    }

    #[test]
    fn bypass_hosts_survive_serde_roundtrip() {
        let original = ProxyConfig {
            mode: "proxy".into(),
            scheme: "http".into(),
            host: "proxy.corp".into(),
            port: 3128,
            bypass_hosts: vec!["localhost".into(), "192.168.0.0/24".into(), "*.corp".into()],
        };
        let serialized = serde_json::to_value(&original).expect("serialize");
        assert!(
            serialized.get("bypassHosts").is_some(),
            "serde must write 'bypassHosts' key, got: {serialized}"
        );
        assert!(
            serialized.get("bypass_hosts").is_none(),
            "serde must NOT write 'bypass_hosts'"
        );
        let reloaded = ProxyConfig::from_value(&serialized);
        assert_eq!(
            reloaded.bypass_hosts, original.bypass_hosts,
            "bypass hosts must survive the serde round-trip"
        );
    }

    #[test]
    fn host_and_scheme_are_trimmed() {
        let v = serde_json::json!({ "mode": "proxy", "scheme": " http ", "host": "  proxy.local  ", "port": 3128 });
        let c = ProxyConfig::from_value(&v);
        assert_eq!(c.scheme, "http");
        assert_eq!(c.host, "proxy.local");
        assert!(c.is_active());
    }

    #[test]
    fn unknown_mode_is_not_active() {
        let c = ProxyConfig::from_value(
            &serde_json::json!({ "mode": "manual", "scheme": "http", "host": "h", "port": 8080 }),
        );
        assert!(!c.is_active());
        assert_eq!(c.default_uri(), None);
    }

    #[test]
    fn default_uri_uses_correct_port_in_uri() {
        let c = ProxyConfig {
            mode: "proxy".into(),
            scheme: "socks5".into(),
            host: "10.0.0.9".into(),
            port: 1080,
            bypass_hosts: vec![],
        };
        assert_eq!(c.default_uri().as_deref(), Some("socks5://10.0.0.9:1080"));
    }

    #[test]
    fn test_connection_reachable() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let cfg = ProxyConfig {
            mode: "proxy".into(),
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port,
            bypass_hosts: vec![],
        };
        let result = test_connection(&cfg);
        assert_eq!(result.get("ok").and_then(|v| v.as_bool()), Some(true));
        assert!(result.get("latencyMs").is_some());
    }

    #[test]
    fn test_connection_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let cfg = ProxyConfig {
            mode: "proxy".into(),
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port,
            bypass_hosts: vec![],
        };
        let result = test_connection(&cfg);
        assert_eq!(result.get("ok").and_then(|v| v.as_bool()), Some(false));
        assert!(result.get("error").is_some());
    }

    #[test]
    fn test_connection_empty_host() {
        let cfg = ProxyConfig {
            mode: "proxy".into(),
            scheme: "http".into(),
            host: "".into(),
            port: 8080,
            bypass_hosts: vec![],
        };
        let result = test_connection(&cfg);
        assert_eq!(result.get("ok").and_then(|v| v.as_bool()), Some(false));
    }

    #[test]
    fn a_probe_that_finishes_in_time_returns_its_value() {
        let got = await_probe(|| 41u32 + 1, Duration::from_secs(30));
        assert_eq!(got, Some(42));
    }

    #[test]
    fn a_probe_that_overruns_its_budget_is_dropped_rather_than_waited_on() {
        let started = std::time::Instant::now();
        let got = await_probe(
            || {
                std::thread::sleep(Duration::from_millis(500));
                "should never be observed"
            },
            Duration::from_millis(20),
        );
        assert_eq!(got, None);
        assert!(
            started.elapsed() < Duration::from_millis(400),
            "await_probe blocked for {:?}, so the UI thread would still be frozen",
            started.elapsed()
        );
    }

    #[test]
    fn a_timed_out_probe_reports_a_distinct_error_not_a_bare_failure() {
        let out = test_connection_within(
            || {
                std::thread::sleep(Duration::from_millis(400));
                serde_json::json!({ "ok": false, "error": "Connection refused (os error 111)" })
            },
            Duration::from_millis(1),
        );
        assert_eq!(out.get("ok").and_then(|v| v.as_bool()), Some(false));
        let err = out
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        assert!(
            err.contains("timed out"),
            "a 1 ms budget must yield the timeout diagnosis, got {err:?}"
        );
        assert!(
            !err.contains("refused"),
            "the probe's own result leaked through, so the budget was not applied: {err:?}"
        );
    }

    #[test]
    fn the_budget_outlasts_the_connect_timeout_but_stays_short() {
        assert!(
            PROBE_BUDGET > Duration::from_secs(3),
            "budget must outlast the probe's 3s connect timeout"
        );
        assert!(
            PROBE_BUDGET <= Duration::from_secs(10),
            "a budget this long still reads as a freeze to the user"
        );
    }

    #[test]
    fn the_bounded_entry_point_still_answers_a_reachable_host() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let cfg = ProxyConfig {
            mode: "proxy".into(),
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port,
            bypass_hosts: vec![],
        };
        let result = test_connection_bounded(cfg);
        assert_eq!(result.get("ok").and_then(|v| v.as_bool()), Some(true));
        assert!(result.get("latencyMs").is_some());
    }

    #[test]
    fn the_test_connection_channel_answers_through_the_bounded_probe() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        crate::test_support::with_tmp_app(|app| {
            let out = dispatch(
                app,
                "proxy.testConnection",
                &serde_json::json!({
                    "config": { "mode": "proxy", "scheme": "http", "host": "127.0.0.1", "port": port }
                }),
            )
            .expect("proxy.testConnection must be owned by this module")
            .expect("a reachable proxy must not error");
            assert_eq!(out.get("ok").and_then(|v| v.as_bool()), Some(true));
            assert!(out.get("latencyMs").is_some());
        });
    }

    #[test]
    fn accepts_ordinary_hosts() {
        for h in [
            "127.0.0.1",
            "proxy.example.com",
            "my-proxy.internal",
            "under_score",
            "10.0.0.5",
            "[::1]",
            "fe80::1%eth0",
        ] {
            let c = ProxyConfig::from_value(&json!({
                "mode": "proxy", "scheme": "http", "host": h, "port": 8080
            }));
            assert_eq!(c.host, h, "{h} should be accepted");
            assert!(c.is_active(), "{h} should yield an active config");
        }
    }

    #[test]
    fn rejects_hosts_that_could_inject_a_browser_switch() {
        for h in [
            "127.0.0.1:1 --remote-debugging-port=9222",
            "127.0.0.1:1 --disable-web-security",
            "host --proxy-bypass-list=",
            "evil\" --x",
            "a b",
            "",
            "  ",
        ] {
            let c = ProxyConfig::from_value(&json!({
                "mode": "proxy", "scheme": "http", "host": h, "port": 8080
            }));
            assert_eq!(c.host, "", "host {h:?} must be rejected");
            assert!(
                !c.is_active(),
                "a rejected host must not produce an active proxy"
            );
            assert_eq!(c.default_uri(), None, "no URI may be built from {h:?}");
        }
    }

    #[test]
    fn keeps_real_bypass_syntax_and_drops_injected_entries() {
        let c = ProxyConfig::from_value(&json!({
            "mode": "proxy", "scheme": "http", "host": "127.0.0.1", "port": 8080,
            "bypassHosts": [
                "*.example.com",
                "localhost",
                "10.0.0.0/8",
                "intranet.corp:8080",
                "<local>",
                "bad; --remote-debugging-port=9222",
                "a b",
                "x --disable-web-security"
            ]
        }));
        assert_eq!(
            c.bypass_hosts,
            vec![
                "*.example.com".to_string(),
                "localhost".to_string(),
                "10.0.0.0/8".to_string(),
                "intranet.corp:8080".to_string(),
                "<local>".to_string()
            ],
            "real bypass tokens survive; anything with a space or a ';' is dropped"
        );
        let joined = c.bypass_hosts.join(";");
        assert!(
            !joined.contains(' '),
            "joined bypass list must contain no spaces"
        );
        assert!(!joined.contains(';') || joined.matches(';').count() == 4);
    }

    #[test]
    fn a_failed_settings_write_is_reported_rather_than_aborting_the_process() {
        crate::test_support::with_tmp_app(|app| {
            let blocked = crate::test_support::block_store_file(app, "settings.json");
            let out = dispatch(
                app,
                "proxy.setConfig",
                &json!({ "config": { "mode": "proxy", "scheme": "http",
                                     "host": "127.0.0.1", "port": 8080 } }),
            )
            .expect("proxy.setConfig must be owned by this module");
            crate::test_support::unblock_store_file(&blocked);

            let err = out.expect_err(
                "a settings write that cannot land must surface as Err, not abort the process",
            );
            assert!(
                err.contains("settings"),
                "the error must name the file that could not be written, got {err:?}"
            );
        });
    }

    #[test]
    fn the_persisted_proxy_is_the_sanitised_config_not_the_callers_bytes() {
        crate::test_support::with_tmp_app(|app| {
            dispatch(
                app,
                "proxy.setConfig",
                &json!({ "config": { "mode": "proxy", "scheme": "http",
                                     "host": "1.2.3.4 --remote-debugging-port=9222",
                                     "port": 8080 } }),
            )
            .expect("proxy.setConfig must be owned by this module")
            .expect("a rejected host is blanked into an inert config, not an error");

            let stored = crate::settings::load(app);
            let p = stored
                .get("proxy")
                .expect("the proxy key is persisted into settings.json");
            assert_eq!(
                p.get("host").and_then(Value::as_str),
                Some(""),
                "the blanked host is what was stored"
            );
            assert!(
                !p.to_string().contains("remote-debugging-port"),
                "no byte of the caller's host may reach settings.json, got {p}"
            );
        });
    }

    #[test]
    fn a_proxy_change_becomes_a_sync_projection_record() {
        crate::test_support::with_tmp_app(|app| {
            dispatch(
                app,
                "proxy.setConfig",
                &json!({ "config": { "mode": "proxy", "scheme": "http",
                                     "host": "127.0.0.1", "port": 8080 } }),
            )
            .expect("proxy.setConfig must be owned by this module")
            .expect("a well-formed config is saved");

            let recs = crate::settings::sync_records_readonly(app);
            let rec = recs
                .iter()
                .find(|r| r.get("key").and_then(Value::as_str) == Some("proxy"))
                .expect("a proxy record exists in the sync projection");
            assert_eq!(
                rec.get("value")
                    .and_then(|v| v.get("host"))
                    .and_then(Value::as_str),
                Some("127.0.0.1"),
                "the record carries the sanitised value"
            );
            assert_eq!(
                rec.get("deleted").and_then(Value::as_bool),
                Some(false),
                "a local edit is a live record, not a tombstone"
            );
        });
    }

    #[test]
    fn the_proxy_config_round_trips_through_the_store_and_clear_returns_to_off() {
        crate::test_support::with_tmp_app(|app| {
            dispatch(
                app,
                "proxy.setConfig",
                &json!({ "config": { "mode": "proxy", "scheme": "socks5",
                                     "host": "127.0.0.1", "port": 1080 } }),
            )
            .expect("owned")
            .expect("saved");

            let on = crate::settings::load(app)
                .get("proxy")
                .cloned()
                .expect("persisted");
            assert_eq!(on.get("mode").and_then(Value::as_str), Some("proxy"));
            assert_eq!(on.get("scheme").and_then(Value::as_str), Some("socks5"));
            assert_eq!(on.get("port").and_then(Value::as_u64), Some(1080));

            dispatch(app, "proxy.clear", &json!({}))
                .expect("owned")
                .expect("cleared");

            let off = crate::settings::load(app)
                .get("proxy")
                .cloned()
                .expect("still persisted, now off");
            assert_eq!(off.get("mode").and_then(Value::as_str), Some("off"));
        });
    }
}
