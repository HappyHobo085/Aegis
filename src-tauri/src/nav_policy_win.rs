// Design notes: src-tauri/DESIGN-NOTES.md § src/nav_policy_win.rs
use tauri::AppHandle;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2NavigationStartingEventArgs,
};
use webview2_com::NavigationStartingEventHandler;

pub fn install(pw: &tauri::webview::PlatformWebview, app: AppHandle, id: u32) {
    let controller = pw.controller();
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
