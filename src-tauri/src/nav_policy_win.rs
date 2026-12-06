//! Windows redirect guard: cancels scripted cross-origin top-frame redirects via
//! WebView2's NavigationStarting event (top-frame only by definition). Policy is
//! shared via `redirect_guard`. Install inside `content.with_webview(|pw| ...)`.
//!
//! Compile-verified (`cargo check --target x86_64-pc-windows-gnu` + CI msvc); the
//! runtime behavior needs a Windows desktop to confirm.
use tauri::AppHandle;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2NavigationStartingEventArgs,
};
use webview2_com::NavigationStartingEventHandler;

/// Install a `NavigationStarting` handler on the content webview that cancels
/// scripted cross-origin top-frame redirects. Call inside
/// `content.with_webview(|pw| nav_policy_win::install(&pw, app, id))`. Fails silently
/// (and fails OPEN) if the WebView2 isn't ready — browsing is unaffected.
pub fn install(pw: &tauri::webview::PlatformWebview, app: AppHandle, id: u32) {
    let controller = pw.controller();
    // SAFETY: COM objects are single-threaded apartment; this runs inside a
    unsafe {
        let Ok(core) = controller.CoreWebView2() else {
            return;
        };
        let handler = NavigationStartingEventHandler::create(Box::new(move |core, args| {
            if let (Some(core), Some(args)) = (core, args) {
                let _ = handle(&app, id, &core, &args);
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = core.add_NavigationStarting(&handler, &mut token);
    }
}

/// # Safety
/// `core` and `args` must be valid COM pointers; caller must be on the UI thread.
unsafe fn handle(
    app: &AppHandle,
    id: u32,
    core: &ICoreWebView2,
    args: &ICoreWebView2NavigationStartingEventArgs,
) -> windows::core::Result<()> {
    let target = {
        let mut p = windows::core::PWSTR::null();
        args.Uri(&mut p)?;
        webview2_com::take_pwstr(p)
    };
    let current = {
        let mut p = windows::core::PWSTR::null();
        core.Source(&mut p)?;
        webview2_com::take_pwstr(p)
    };
    let mut user = windows::core::BOOL::default();
    args.IsUserInitiated(&mut user)?;
    let mut redirected = windows::core::BOOL::default();
    args.IsRedirected(&mut redirected)?;
    let scripted = !user.as_bool();
    if let Some(from) = crate::redirect_guard::block_at_start(
        app,
        id,
        &current,
        &target,
        scripted,
        redirected.as_bool(),
    ) {
        args.SetCancel(true)?;
        crate::redirect_guard::on_blocked_redirect_to_new_tab(app, id, &from, &target);
    }
    Ok(())
}
