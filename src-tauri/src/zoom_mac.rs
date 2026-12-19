// Design notes: src-tauri/DESIGN-NOTES.md § src/zoom_mac.rs
use objc2::rc::Retained;
use objc2_web_kit::WKWebView;

pub fn set(pw: &tauri::webview::PlatformWebview, factor: f64) {
    let ptr = pw.inner() as *mut WKWebView;
    if ptr.is_null() {
        return;
    }
    if let Some(webview) = unsafe { Retained::retain(ptr) } {
        unsafe { webview.setPageZoom(factor) };
    }
}
