pub fn set(pw: &tauri::webview::PlatformWebview, factor: f64) {
    let controller = pw.controller();
    unsafe {
        let _ = controller.SetZoomFactor(factor);
    }
}
