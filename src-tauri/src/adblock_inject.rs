// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock_inject.rs
#[cfg(not(target_os = "linux"))]
static BUILT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

const POPUP_GUARD: &str = r#"(function(){
  try {
    var realOpen = window.open;
    if (typeof realOpen !== 'function') return;
    var stub = { closed: true, __aegisBlocked: true,
      close: function(){}, focus: function(){}, blur: function(){}, postMessage: function(){} };
    window.open = function(u, name, features) {
      try {
        var d = new URL(u == null ? '' : String(u), location.href);
        if ((d.protocol === 'http:' || d.protocol === 'https:') && d.origin !== location.origin) {
          return stub; // cross-origin scripted popup = pop-under ad → drop it
        }
      } catch (e) {}
      return realOpen.apply(this, arguments);
    };
  } catch (e) {}
})();"#;

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn script<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    host_allowlisted: bool,
    host: &str,
) -> String {
    let webrtc_policy = crate::settings::webrtc_policy(app);
    let webrtc_exempt = crate::webrtc_exempt::host_exempt(app, host);
    let webrtc = if webrtc_exempt {
        String::new()
    } else {
        crate::webrtc_shim::get_precomputed(&webrtc_policy)
            .map(|s| s.to_string())
            .unwrap_or_else(|| crate::webrtc_shim::shim_for(&webrtc_policy, webrtc_exempt))
    };
    let farble = {
        let level = crate::farble::level(app);
        let fp_allowlisted = crate::farble::host_allowlisted(app, host);
        crate::farble::shim_for(&level, fp_allowlisted)
    };
    let vault = crate::vault_inject::script();
    let adblock_block = crate::adblock::enabled(app) && !host_allowlisted;
    let mut result = compose(&webrtc, &farble, adblock_block);
    if !vault.is_empty() {
        result.push('\n');
        result.push_str(&vault);
    }
    result
}

fn adblock_layer(block: bool) -> String {
    if !block {
        return String::new();
    }
    #[cfg(target_os = "linux")]
    {
        POPUP_GUARD.to_string()
    }
    #[cfg(not(target_os = "linux"))]
    {
        format!("{POPUP_GUARD}\n{}", BUILT.get_or_init(build))
    }
}

#[cfg(any(target_os = "android", test))]
pub(crate) fn android_document_start_layer(host: &str) -> String {
    let adblock = adblock_layer(
        crate::adblock_engine::enabled() && !crate::adblock_engine::host_is_allowlisted(host),
    );
    compose_layers(crate::link_gestures::script(), "", &adblock, "")
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn compose(webrtc: &str, farble: &str, adblock_block: bool) -> String {
    compose_layers(
        crate::link_gestures::script(),
        webrtc,
        &adblock_layer(adblock_block),
        farble,
    )
}

fn compose_layers(gestures: &str, webrtc: &str, adblock: &str, farble: &str) -> String {
    let parts: Vec<&str> = [gestures, webrtc, adblock, farble]
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .collect();
    parts.join("\n")
}

#[cfg(any(not(target_os = "linux"), test))]
fn build() -> String {
    let mut domains: Vec<&str> = Vec::new();
    let mut selectors: Vec<&str> = Vec::new();
    for line in crate::adblock_lists::ALL
        .iter()
        .flat_map(|list| list.lines())
    {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("||") {
            if let Some(dom) = rest.strip_suffix('^') {
                if !dom.is_empty()
                    && dom
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                {
                    domains.push(dom);
                }
            }
        } else if let Some(sel) = l.strip_prefix("##") {
            if !sel.is_empty() && !is_procedural(sel) {
                selectors.push(sel);
            }
        }
    }

    let domains_js = domains
        .iter()
        .map(|d| format!("\"{d}\""))
        .collect::<Vec<_>>()
        .join(",");

    let css: String = selectors
        .chunks(1000)
        .map(|chunk| format!("{}{{display:none!important}}", chunk.join(",")))
        .collect::<Vec<_>>()
        .join("\n");
    let css_js = serde_json::to_string(&css).unwrap_or_else(|_| "\"\"".into());

    format!(
        r#"(function(){{
  var B=new Set([{domains_js}]);
  function blk(u){{try{{var h=new URL(u,location.href).hostname;while(h){{if(B.has(h))return true;var i=h.indexOf('.');if(i<0)break;h=h.slice(i+1);}}return false;}}catch(e){{return false;}}}}
  var of=window.fetch;
  if(of)window.fetch=function(i){{var u=typeof i==='string'?i:(typeof URL!=='undefined'&&i instanceof URL)?i.href:(i&&i.url);if(u&&blk(u))return Promise.reject(new TypeError('Blocked by Aegis'));return of.apply(this,arguments);}};
  var XO=XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open=function(m,u){{this.__ab=!!(u&&blk(u));return XO.apply(this,arguments);}};
  var XS=XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send=function(){{if(this.__ab)return;return XS.apply(this,arguments);}};
  if(navigator.sendBeacon){{var sb=navigator.sendBeacon.bind(navigator);navigator.sendBeacon=function(u,d){{if(blk(u))return true;return sb(u,d);}};}}
  function css(){{try{{var s=document.createElement('style');s.id='aegis-cosmetic';s.textContent={css_js};(document.head||document.documentElement).appendChild(s);}}catch(e){{}}}}
  if(document.documentElement)css();else document.addEventListener('DOMContentLoaded',css);
}})();"#
    )
}

#[cfg(any(not(target_os = "linux"), test))]
fn is_procedural(sel: &str) -> bool {
    const MARKERS: [&str; 11] = [
        ":has(",
        ":has-text(",
        ":matches-css",
        ":style(",
        ":-abp",
        ":xpath(",
        ":upward(",
        ":contains(",
        ":if(",
        ":watch",
        ":remove(",
    ];
    MARKERS.iter().any(|m| sel.contains(m))
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeInject_documentStartScript<'a>(
    mut env: jni::JNIEnv<'a>,
    _this: jni::objects::JObject<'a>,
    host: jni::objects::JString,
) -> jni::sys::jstring {
    let host: String = env.get_string(&host).map(|s| s.into()).unwrap_or_default();
    let s = crate::ffi_guard(|| android_document_start_layer(&host)).unwrap_or_default();
    match env.new_string(s) {
        Ok(js) => js.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeAdblock_enabled(
    _env: jni::JNIEnv,
    _this: jni::objects::JObject,
) -> jni::sys::jboolean {
    crate::adblock_engine::enabled() as jni::sys::jboolean
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_fetch_guard_reads_url_objects_too() {
        let src = include_str!("adblock_inject.rs");
        let start = src.find("var of=window.fetch;").expect("the fetch guard");
        let line = &src[start..start + src[start..].find('\n').unwrap() + 200];
        assert!(line.contains("instanceof URL"), "fetch guard: {line}");
    }
    use serde_json::json;

    use crate::test_support::with_tmp_app;

    #[test]
    fn disabled_adblock_injects_no_js_layer() {
        with_tmp_app(|app| {
            crate::adblock::dispatch(app, "adblock.setEnabled", &json!({ "enabled": false }))
                .unwrap()
                .unwrap();
            let s = super::script(app, false, "site.example");
            assert!(
                !s.contains("__aegisBlocked"),
                "with ad-block OFF the pop-under guard must not be injected, \
                 but window.open is still stubbed: {}",
                &s[..s.len().min(120)]
            );
            assert!(
                !s.contains("window.fetch="),
                "with ad-block OFF the fetch/XHR/cosmetic body must not be injected"
            );
            crate::adblock::dispatch(app, "adblock.setEnabled", &json!({ "enabled": true }))
                .unwrap()
                .unwrap();
            let s = super::script(app, false, "site.example");
            assert!(
                s.contains("__aegisBlocked"),
                "re-enabling must restore the pop-under guard"
            );
        });
    }

    #[test]
    fn android_js_layer_follows_the_enabled_toggle() {
        let _guard = crate::test_support::lock();
        crate::adblock_engine::set_policy(false, &[]);
        assert!(
            !super::android_document_start_layer("site.example").contains("__aegisBlocked"),
            "with ad-block OFF the Android document-start script must carry no pop-under guard"
        );
        crate::adblock_engine::set_policy(true, &[]);
        assert!(
            super::android_document_start_layer("site.example").contains("__aegisBlocked"),
            "re-enabling must restore the Android ad-block layer"
        );
        crate::adblock_engine::set_policy(true, &["site.example".to_string()]);
        assert!(
            !super::android_document_start_layer("site.example").contains("__aegisBlocked"),
            "an allowlisted page must get no Android ad-block layer even with the toggle on"
        );
        assert!(
            super::android_document_start_layer("other.example").contains("__aegisBlocked"),
            "the allowlist is per host, so an unrelated page is unaffected"
        );
        crate::adblock_engine::set_policy(true, &[]);
    }

    #[test]
    fn builds_a_blocker_script_with_domains_and_cosmetics() {
        let s = super::build();
        assert!(s.starts_with("(function(){"));
        assert!(s.contains("window.fetch="));
        assert!(s.contains("display:none!important"));
        assert!(
            s.contains("\"adnxs.com\""),
            "expected a known ad domain in the set"
        );
        assert!(!s.contains(":matches-css"));
        assert!(!s.contains(":has-text("));
    }

    #[test]
    fn popup_guard_overrides_window_open_and_ships_everywhere() {
        let g = super::POPUP_GUARD;
        assert!(g.contains("window.open ="));
        assert!(g.contains("d.origin !== location.origin"));
        assert!(g.contains("__aegisBlocked"));
        assert!(g.contains("realOpen.apply"));
        assert!(super::compose("", "", true).contains("__aegisBlocked"));
        let s = super::compose("/*shim*/", "", true);
        let shim_pos = s.find("/*shim*/").expect("webrtc shim must be present");
        let guard_pos = s
            .find("__aegisBlocked")
            .expect("popup guard must be present");
        assert!(
            shim_pos < guard_pos,
            "the WebRTC shim must be composed ahead of the guard: shim@{shim_pos} guard@{guard_pos}"
        );
    }

    #[test]
    fn compose_appends_farble_after_popup_guard() {
        let s = super::compose("", "/*farble*/", true);
        let guard_pos = s
            .find("__aegisBlocked")
            .expect("popup guard must be present");
        let farble_pos = s.find("/*farble*/").expect("farble must be present");
        assert!(
            farble_pos > guard_pos,
            "farble must appear after the popup guard: guard@{guard_pos} farble@{farble_pos}"
        );
        assert!(s.ends_with("/*farble*/"), "farble must be at the end");
    }

    #[test]
    fn compose_empty_farble_unchanged() {
        let with_empty = super::compose("", "", true);
        assert!(!with_empty.contains("/*farble*/"));
        assert!(with_empty.contains("__aegisBlocked"));
    }

    #[test]
    fn allowlisted_page_gets_no_adblock_injection() {
        let s = super::compose("", "", false);
        assert!(
            !s.contains("__aegisBlocked"),
            "an ad-block-allowlisted page must not get the pop-under guard (window.open \
             stub), but the guard is still injected: {s}"
        );
        assert!(
            super::adblock_layer(false).is_empty(),
            "an allowlisted page must get an empty ad-block layer, not just lose the guard"
        );
        assert!(
            super::adblock_layer(true).contains("__aegisBlocked"),
            "a NON-allowlisted page must keep the guard"
        );
    }

    #[test]
    fn allowlisting_ads_does_not_disable_farbling() {
        let s = super::compose("", "/*farble*/", false);
        assert!(
            !s.contains("__aegisBlocked"),
            "ad-block layer must still be gated: {s}"
        );
        assert_eq!(
            s,
            format!("{}\n/*farble*/", crate::link_gestures::script()),
            "farble must survive on an allowlisted page with nothing but the gesture \
             layer ahead of it: {s}"
        );
        assert_eq!(
            super::compose("/*webrtc*/", "", false),
            format!("{}\n/*webrtc*/", crate::link_gestures::script()),
            "an allowlisted page gets no ad-block layer, only the gesture layer + the \
             shim it was handed"
        );
    }

    #[test]
    fn with_every_optional_layer_absent_the_script_is_exactly_the_gesture_layer() {
        let gestures = crate::link_gestures::script();
        assert_eq!(
            super::compose("", "", false),
            gestures,
            "an ad-block-exempt page with no shims must get the gesture layer and nothing \
             else: no blank lines, no empty joins"
        );
        let adblock = super::adblock_layer(true);
        #[cfg(target_os = "linux")]
        assert_eq!(adblock, super::POPUP_GUARD);
        #[cfg(not(target_os = "linux"))]
        assert_eq!(
            adblock,
            format!(
                "{}\n{}",
                super::POPUP_GUARD,
                super::BUILT.get_or_init(super::build)
            )
        );
        assert_eq!(
            super::compose("", "", true),
            format!("{gestures}\n{adblock}"),
            "with only the ad-block layer present the script is the gesture layer + that layer"
        );
        assert!(
            super::compose("", "", true).find(gestures)
                < super::compose("", "", true).find("__aegisBlocked"),
            "the gesture layer must be composed before the guard that would otherwise stub \
             out the open it captured"
        );
    }

    #[test]
    fn link_gestures_precede_the_popup_guard_on_the_android_path() {
        let _guard = crate::test_support::lock();
        crate::adblock_engine::set_policy(true, &[]);
        let s = super::android_document_start_layer("site.example");
        let gestures_pos = s
            .find("__aegis_link_gestures__")
            .expect("the link-gesture layer must be injected on Android too");
        let guard_pos = s
            .find("__aegisBlocked")
            .expect("the pop-under guard must be present when ad-blocking is on");
        assert!(
            gestures_pos < guard_pos,
            "Android must inject the gesture layer before the guard: gestures@{gestures_pos} \
             guard@{guard_pos}"
        );
        crate::adblock_engine::set_policy(false, &[]);
        assert_eq!(
            super::android_document_start_layer("site.example"),
            crate::link_gestures::script(),
            "with ad-blocking off, Android still gets the gesture layer alone"
        );
        crate::adblock_engine::set_policy(true, &[]);
    }
}
