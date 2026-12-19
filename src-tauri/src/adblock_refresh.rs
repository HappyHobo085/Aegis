// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock_refresh.rs
use tauri::{AppHandle, Manager, Runtime};

pub fn refresh<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(target_os = "linux")]
    crate::install_adblock(app.clone());

    #[cfg(any(desktop, target_os = "android", test))]
    {
        if let Some(s) = app.try_state::<crate::adblock::AdblockState>() {
            let g = s.0.lock().unwrap_or_else(|e| e.into_inner());
            crate::adblock_engine::set_policy(g.enabled, &g.allowlist);
        }
        let extra = vec![
            crate::subs::enabled_text(app),
            crate::customfilters::load(app),
        ];
        crate::adblock_engine::reload_lists(extra);
    }
}
