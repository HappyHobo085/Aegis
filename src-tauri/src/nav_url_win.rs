// Design notes: src-tauri/DESIGN-NOTES.md § src/nav_url_win.rs
use tauri::AppHandle;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use webview2_com::{DocumentTitleChangedEventHandler, SourceChangedEventHandler};
use windows::core::PWSTR;

pub fn install(pw: &tauri::webview::PlatformWebview, app: AppHandle, id: u32) {
    let controller = pw.controller();
    unsafe {
        let core = match controller.CoreWebView2() {
            Ok(c) => c,
            Err(_) => return,
        };

        let app_url = app.clone();
        let app_title = app;

        let core_for_handler = core.clone();
        let handler = SourceChangedEventHandler::create(Box::new(move |_sender, args| {
            let loading = args
                .and_then(|a| {
                    let mut is_new = windows::core::BOOL::default();
                    a.IsNewDocument(&mut is_new).ok().map(|_| is_new.as_bool())
                })
                .unwrap_or(false);
            if let Ok(url) = source_url(&core_for_handler) {
                if !url.is_empty() {
                    crate::nav::emit_state(&app_url, id, &url, "", loading);
                }
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        let _ = core.add_SourceChanged(&handler, &mut token);

        let core_for_title = core.clone();
        let title_handler =
            DocumentTitleChangedEventHandler::create(Box::new(move |_sender, _args| {
                if let Ok(title) = document_title(&core_for_title) {
                    if let Some(payload) = title.strip_prefix(crate::picker::SENTINEL) {
                        crate::picker::on_picked(&app_title, payload);
                    }
                }
                Ok(())
            }));
        let mut token_title: i64 = 0;
        let _ = core.add_DocumentTitleChanged(&title_handler, &mut token_title);
    }
}

unsafe fn source_url(core: &ICoreWebView2) -> windows::core::Result<String> {
    let mut uri = PWSTR::null();
    core.Source(&mut uri)?;
    if uri.is_null() {
        return Ok(String::new());
    }
    Ok(webview2_com::take_pwstr(uri))
}

unsafe fn document_title(core: &ICoreWebView2) -> windows::core::Result<String> {
    let mut title = PWSTR::null();
    core.DocumentTitle(&mut title)?;
    if title.is_null() {
        return Ok(String::new());
    }
    Ok(webview2_com::take_pwstr(title))
}
