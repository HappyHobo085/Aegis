// Design notes: src-tauri/DESIGN-NOTES.md § src/link_gestures.rs
pub fn script() -> &'static str {
    include_str!("link_gestures.js")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layer_is_never_empty() {
        assert!(!script().trim().is_empty());
    }

    #[test]
    fn it_captures_the_native_open_before_the_guard_can_replace_it() {
        let js = script();
        assert!(
            js.contains("var nativeOpen = window.open;"),
            "the layer must read the native window.open at document-start; the pop-under \
             guard replaces it and would otherwise swallow every Ctrl+click"
        );
        assert!(
            !js.contains("window.open ="),
            "the layer must never reassign window.open: the pop-under guard's stub has to \
             stay in place for scripted popups"
        );
    }

    #[test]
    fn every_gesture_requires_a_trusted_event() {
        let js = script();
        assert!(
            js.contains("if (!e.isTrusted) return;"),
            "the gesture handler must bail on an untrusted event"
        );
    }

    #[test]
    fn both_click_and_middle_click_are_bound_on_the_capture_phase() {
        let js = script();
        assert!(
            js.contains("document.addEventListener('click', onGesture, true);"),
            "primary-button gestures need a capture-phase click listener"
        );
        assert!(
            js.contains("document.addEventListener('auxclick', onGesture, true);"),
            "middle-click needs a capture-phase auxclick listener; it never fires `click`"
        );
    }

    #[test]
    fn non_web_schemes_are_left_to_the_engine() {
        let js = script();
        assert!(
            js.contains("if (scheme !== 'http:' && scheme !== 'https:') return;"),
            "a non-http(s) target must not be turned into a background tab"
        );
        assert!(
            js.contains("new URL(url, window.location.href)"),
            "the scheme must be resolved against the document, not read off a relative href"
        );
    }

    #[test]
    fn the_gesture_never_navigates_this_tab_itself() {
        let js = script();
        assert!(
            !js.contains("location.href ="),
            "the layer must never ASSIGN location.href: a null window.open result is the \\
             SUCCESS case here, so a location fallback fires on every modifier-click and \\
             replaces the page behind the new tab"
        );
        assert!(
            !js.contains("location.assign(") && !js.contains("location.replace("),
            "location.assign/replace would navigate this tab the same way an assignment does"
        );
        assert!(
            !js.contains("if (!opened)"),
            "the layer must not treat a null window.open result as a refusal — see the doc"
        );
        assert!(
            js.contains("nativeOpen.call(window, url, '_blank', 'noopener');"),
            "the new tab is requested unconditionally"
        );
    }

    #[test]
    fn the_link_target_is_resolved_through_the_dom() {
        let js = script();
        assert!(
            js.contains("if (node.tagName === 'A' && node.hasAttribute('href')) return node.href;"),
            "walk to the nearest anchor with an href and use its resolved href"
        );
    }

    #[test]
    fn reinjection_is_a_no_op() {
        let js = script();
        assert!(js.contains("if (window[MARK]) return;"));
        assert!(js.contains("configurable: false,"));
        assert!(js.contains("writable: false,"));
        assert!(js.contains("enumerable: false,"));
    }

    #[test]
    fn no_top_level_var_can_leak_the_captured_open() {
        assert_eq!(
            script().matches("var nativeOpen = window.open;").count(),
            1,
            "exactly one capture, inside the closure"
        );
    }
}
