#![deny(unsafe_code)]
// Design notes: src-tauri/DESIGN-NOTES.md § src/lib.rs

mod adblock;
#[cfg(any(target_os = "linux", test))]
mod adblock_convert;
#[cfg(any(desktop, target_os = "android", test))]
mod adblock_engine;
#[cfg(any(desktop, target_os = "android", test))]
mod adblock_inject;
mod adblock_lists;
mod adblock_refresh;
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod adblock_webkit;
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod adblock_win;
#[cfg(target_os = "linux")]
mod aegis_container;
#[cfg(any(target_os = "linux", test))]
mod aegis_layout;
mod crypto;
mod customfilters;
mod data;
mod downloads;
mod farble;
mod find;
#[cfg(target_os = "linux")]
mod find_linux;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod find_mac;
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod find_win;
mod form;
mod history;
mod jsonstore;
mod link_gestures;
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux_layout;
mod nav;
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod nav_policy_win;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod nav_url_mac;
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod nav_url_win;
mod permissions;
#[allow(unsafe_code)]
mod picker;
mod places;
mod popover;
mod proxy;
#[cfg(any(desktop, target_os = "android", test))]
mod redirect_guard;
mod safety;
mod settings;
mod subs;
mod sync;
mod sync_auth;
mod sync_envelope;
mod sync_identity;
#[allow(unsafe_code)]
mod sync_keystore;
mod sync_stores;
mod sync_vault;
mod tab_registry;
mod tabs;
#[cfg(test)]
mod test_support;
mod update;
mod vault;
mod vault_inject;
mod view;
mod webrtc_exempt;
#[cfg(any(desktop, target_os = "android", test))]
mod webrtc_shim;
mod zoom;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod zoom_mac;
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod zoom_win;

use serde_json::Value;
use tauri::{Emitter, Manager};

pub fn emit_event<R: tauri::Runtime, S: serde::Serialize + Clone>(
    app: &tauri::AppHandle<R>,
    name: &str,
    payload: S,
) {
    let _ = app.emit(&name.replace('.', ":"), payload);
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn ffi_guard<T>(f: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

#[cfg(target_os = "android")]
pub(crate) fn jni_string_or_empty(env: &mut jni::JNIEnv, text: &str) -> jni::sys::jstring {
    match env.new_string(text) {
        Ok(s) => s.into_raw(),
        Err(_) => env
            .new_string("")
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
    }
}

#[cfg(target_os = "android")]
static ANDROID_APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub(crate) fn set_android_app(app: &tauri::AppHandle) {
    let _ = ANDROID_APP.set(app.clone());
}

struct AppDataDir(std::path::PathBuf);

pub(crate) fn app_data_dir<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> tauri::Result<std::path::PathBuf> {
    match app.try_state::<AppDataDir>() {
        Some(dir) => Ok(dir.0.clone()),
        None => app.path().app_data_dir(),
    }
}

#[cfg(target_os = "android")]
pub(crate) fn android_app() -> Option<&'static tauri::AppHandle> {
    ANDROID_APP.get()
}

#[tauri::command]
fn ipc(app: tauri::AppHandle, channel: String, payload: Value) -> Result<Value, String> {
    if let Some(result) = nav::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = form::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = find::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = zoom::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = tabs::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = view::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = update::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = adblock::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = settings::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = places::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = history::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = customfilters::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = subs::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = picker::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = permissions::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = downloads::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = sync::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = data::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = safety::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = vault::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = farble::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = webrtc_exempt::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = proxy::dispatch(&app, &channel, &payload) {
        return result;
    }
    if let Some(result) = popover::dispatch(&app, &channel, &payload) {
        return result;
    }
    match channel.as_str() {
        "lists.updateNow" => {
            subs::update_now(&app);
            Ok(Value::Null)
        }

        _ => {
            #[cfg(debug_assertions)]
            eprintln!("[aegis] unrecognized IPC channel: {channel}");
            Err(format!("unknown IPC channel: {channel}"))
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
static ADBLOCK_INSTALLS_IN_FLIGHT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(all(test, target_os = "linux"))]
struct InstallInFlight;
#[cfg(all(test, target_os = "linux"))]
impl Drop for InstallInFlight {
    fn drop(&mut self) {
        ADBLOCK_INSTALLS_IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn wait_for_adblock_installs() {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while ADBLOCK_INSTALLS_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) > 0
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
pub fn install_adblock<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
    static INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let store_dir = app
        .path()
        .app_cache_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from("/tmp/aegis"))
        .join("content-filters");
    let custom = customfilters::load(&app);
    let subs_text = subs::enabled_text(&app);
    let allowlist = adblock::load_allowlist_hosts(&app);
    #[cfg(test)]
    ADBLOCK_INSTALLS_IN_FLIGHT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    std::thread::spawn(move || {
        #[cfg(test)]
        let _in_flight = InstallInFlight;
        let _serial = INSTALL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use std::hash::{Hash, Hasher};
        let bundled = adblock_lists::ALL;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for list in bundled {
            list.hash(&mut hasher);
        }
        custom.hash(&mut hasher);
        subs_text.hash(&mut hasher);
        allowlist.hash(&mut hasher);
        let marker = store_dir.join(format!("v{:x}.ready", hasher.finish()));
        let cached = adblock_webkit::prepare_store(&store_dir, &marker);
        let sources: Vec<&str> = bundled
            .iter()
            .copied()
            .chain([custom.as_str(), subs_text.as_str()])
            .collect();
        match adblock_convert::to_content_blocker_chunks(&sources, 25_000, &allowlist) {
            Ok(chunks) => {
                eprintln!(
                    "[aegis-cf] filter lists -> {} chunks (cached={cached})",
                    chunks.len()
                );
                if !cached {
                    adblock_webkit::arm_ready_marker(chunks.len(), marker.clone());
                }
                adblock_webkit::apply_filters(&app, chunks, store_dir.clone(), cached);
            }
            Err(e) => eprintln!("[aegis-cf] convert failed: {e}"),
        }
    });
}

#[cfg(all(desktop, not(target_os = "linux")))]
fn install_tab_menu(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let item = |id: &str, label: &str, accel: &str| {
        MenuItemBuilder::with_id(id, label)
            .accelerator(accel)
            .build(app)
    };
    let tabs_menu = SubmenuBuilder::new(app, "Tabs")
        .item(&item("tab_new", "New Tab", "CmdOrCtrl+T")?)
        .item(&item("tab_close", "Close Tab", "CmdOrCtrl+W")?)
        .item(&item(
            "tab_reopen",
            "Reopen Closed Tab",
            "CmdOrCtrl+Shift+T",
        )?)
        .item(&item("tab_next", "Next Tab", "Ctrl+Tab")?)
        .item(&item("tab_prev", "Previous Tab", "Ctrl+Shift+Tab")?)
        .build()?;
    let menu = MenuBuilder::new(app).item(&tabs_menu).build()?;
    app.set_menu(menu)?;
    #[cfg(target_os = "windows")]
    if let Some(w) = app.get_window("main") {
        let _ = w.hide_menu();
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn is_host_elf64(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 5];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok()
        && &b[0..4] == b"\x7fELF"
        && b[4] == 2
}

#[cfg(target_os = "linux")]
const GST_SCANNER_CANDIDATES: [&str; 4] = [
    "/usr/libexec/gstreamer-1.0/gst-plugin-scanner",
    "/usr/lib/gstreamer-1.0/gst-plugin-scanner",
    "/usr/bin/gst-plugin-scanner",
    "/usr/lib/x86_64-linux-gnu/gstreamer1.0/gstreamer-1.0/gst-plugin-scanner",
];

#[cfg(target_os = "linux")]
const HOST_GST_PLUGIN_DIRS: [&str; 3] = [
    "/usr/lib64/gstreamer-1.0",
    "/usr/lib/x86_64-linux-gnu/gstreamer-1.0",
    "/usr/lib/gstreamer-1.0",
];

#[cfg(target_os = "linux")]
fn is_gst_plugin_dir(dir: &std::path::Path) -> bool {
    dir.is_dir() && is_host_elf64(&dir.join("libgstcoreelements.so"))
}

#[cfg(target_os = "linux")]
fn choose_gst_plugin_dirs<F>(
    bundled: Option<&std::path::Path>,
    inherited: &str,
    usable: F,
) -> Vec<std::path::PathBuf>
where
    F: Fn(&std::path::Path) -> bool,
{
    if let Some(b) = bundled.filter(|b| usable(b)) {
        return vec![b.to_path_buf()];
    }
    let candidates = inherited
        .split(':')
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .chain(HOST_GST_PLUGIN_DIRS.iter().map(std::path::PathBuf::from));
    candidates
        .filter(|p| usable(p))
        .fold(Vec::new(), |mut acc: Vec<std::path::PathBuf>, p| {
            if !acc.contains(&p) {
                acc.push(p);
            }
            acc
        })
}

#[cfg(target_os = "linux")]
fn repoint_gst_plugin_scanner() -> bool {
    let honoured = std::env::var_os("GST_PLUGIN_SCANNER_1_0")
        .map(|s| std::path::Path::new(&s).exists())
        .unwrap_or(false);
    if honoured {
        std::env::set_var("GST_REGISTRY_REUSE_PLUGIN_SCANNER", "yes");
        return true;
    }
    for scanner in GST_SCANNER_CANDIDATES {
        if std::path::Path::new(scanner).exists() {
            std::env::set_var("GST_PLUGIN_SCANNER_1_0", scanner);
            std::env::set_var("GST_PLUGIN_SCANNER", scanner);
            std::env::set_var("GST_REGISTRY_REUSE_PLUGIN_SCANNER", "yes");
            return true;
        }
    }
    false
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
        if std::env::var_os("LIBGL_ALWAYS_SOFTWARE").is_none() {
            std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
        }
        if std::env::var_os("GTK_THEME").is_none() {
            std::env::set_var("GTK_THEME", "Adwaita:dark");
        }
        if std::env::var_os("GTK_USE_PORTAL").is_none() {
            std::env::set_var("GTK_USE_PORTAL", "0");
        }
        let nvidia = std::path::Path::new("/proc/driver/nvidia").exists()
            || std::path::Path::new("/dev/nvidia0").exists();
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE")
                .map(|v| v.eq_ignore_ascii_case("wayland"))
                .unwrap_or(false);
        if nvidia {
            if wayland && std::env::var_os("GDK_BACKEND").is_none() {
                std::env::set_var("GDK_BACKEND", "x11");
            }
            if std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
                std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
            }
        }
        {
            let bundled = std::env::var_os("LD_LIBRARY_PATH").and_then(|ld| {
                std::env::split_paths(&ld)
                    .map(|d| d.join("gstreamer-1.0"))
                    .find(|d| is_gst_plugin_dir(d))
            });
            let inherited = std::env::var("GST_PLUGIN_SYSTEM_PATH_1_0").unwrap_or_default();
            let dirs = choose_gst_plugin_dirs(bundled.as_deref(), &inherited, is_gst_plugin_dir);
            if !dirs.is_empty() {
                let joined = std::env::join_paths(&dirs).expect("no dir in the list has a ':'");
                if joined.as_os_str() != std::path::Path::new(&inherited) {
                    std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", &joined);
                }
            }
            std::env::remove_var("GST_PLUGIN_PATH_1_0");
            eprintln!(
                "[aegis] GStreamer plugin path -> {} ({} bundled)",
                dirs.iter()
                    .map(|d| d.display().to_string())
                    .collect::<Vec<_>>()
                    .join(":"),
                if bundled.is_some() { "1" } else { "0" },
            );
            repoint_gst_plugin_scanner();
        }
        if std::env::var_os("GIO_MODULE_DIR").is_none() {
            if let Some(ld) = std::env::var_os("LD_LIBRARY_PATH") {
                for dir in std::env::split_paths(&ld) {
                    if is_host_elf64(&dir.join("gio/modules/libgiognutls.so")) {
                        let mods = dir.join("gio/modules");
                        std::env::set_var("GIO_MODULE_DIR", &mods);
                        std::env::set_var("GIO_EXTRA_MODULES", &mods);
                        eprintln!(
                            "[aegis] GIO_MODULE_DIR -> {} (bundled TLS backend)",
                            mods.display()
                        );
                        break;
                    }
                }
            }
        }
    }

    match rustls::crypto::aws_lc_rs::default_provider().install_default() {
        Ok(()) => eprintln!("[aegis] rustls aws-lc-rs provider installed"),
        Err(_) => eprintln!("[aegis] rustls provider was already installed"),
    }

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(view::ContentInset::default())
        .manage(update::UpdateState::default())
        .manage(adblock::AdblockState::default())
        .manage(safety::SafetyState::default())
        .manage(sync::SyncState::default())
        .manage(redirect_guard::PendingNavs::default())
        .manage(redirect_guard::NavActions::default())
        .manage(redirect_guard::Chains::default())
        .manage(redirect_guard::RedirectBudget::default())
        .manage(zoom::ZoomStore::default())
        .manage(vault::VaultState::default())
        .manage(farble::FarbleState::default())
        .manage(proxy::ProxyState::default())
        .manage(settings::SettingsCache::default())
        .manage(history::HistoryStore::default())
        .manage(downloads::DownloadsStore::default())
        .manage(popover::Registry::default());

    #[cfg(desktop)]
    let builder = builder.on_menu_event(|app, event| {
        let s = match event.id().0.as_str() {
            "tab_new" => "new",
            "tab_close" => "close",
            "tab_reopen" => "reopen",
            "tab_next" => "next",
            "tab_prev" => "prev",
            _ => return,
        };
        crate::emit_event(app, "tabs.shortcut", s);
    });

    let builder = builder.setup(|app| {
        #[cfg(debug_assertions)]
        let t_setup = std::time::Instant::now();

        if cfg!(debug_assertions) {
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(log::LevelFilter::Info)
                    .build(),
            )?;
        }

        if let Ok(dir) = app.path().app_data_dir() {
            app.manage(AppDataDir(dir));
        }

        #[cfg(target_os = "android")]
        crate::webrtc_shim::note_policy(&crate::settings::webrtc_policy(app.handle()));

        #[cfg(any(target_os = "android", test))]
        {
            crate::settings::note_https_only(crate::settings::https_only(app.handle()));
        }

        crate::webrtc_exempt::seed_from_disk(app.handle());

        crate::farble::init_session_salt();

        crate::adblock::seed_from_disk(app.handle());

        crate::farble::seed_from_disk(app.handle());

        crate::sync_stores::seed_hlc_clock(app.handle());

        crate::subs::seed_defaults(app.handle());

        {
            let cfg =
                crate::proxy::ProxyConfig::from_value(&crate::settings::proxy_config(app.handle()));
            if let Some(st) = app.handle().try_state::<crate::proxy::ProxyState>() {
                *st.0.lock().unwrap_or_else(|e| e.into_inner()) = cfg;
            }
            crate::proxy::apply(app.handle());
        }

        #[cfg(debug_assertions)]
        let t_session = std::time::Instant::now();
        let home = crate::settings::home_url(app.handle()).to_string();
        let reg = match tabs::load_session(app.handle()) {
            Some(session) => crate::tab_registry::Registry::restore(session, home.clone()),
            None => crate::tab_registry::Registry::new(home.clone()),
        };
        app.manage(tabs::Tabs::from_registry(reg));
        let active = app
            .state::<tabs::Tabs>()
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_id();
        let active_url = app
            .state::<tabs::Tabs>()
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .url_of(active)
            .map(str::to_string);
        if let Some(url) = active_url {
            match nav::parse_navigable(&url) {
                Ok(u) => {
                    nav::spawn_tab(app.handle(), active, u, false)?;
                }
                Err(e) => {
                    log::warn!("[aegis] session restore refused persisted tab url: {e}");
                }
            }
        }
        #[cfg(debug_assertions)]
        log::info!(
            "[aegis-perf] setup: session restore + first tab took {}ms",
            t_session.elapsed().as_millis()
        );
        tabs::start_idle_sweep(app.handle());

        if let Err(e) = popover::create_surface(app.handle()) {
            log::warn!("[aegis] popover surface could not be created: {e}");
        }

        crate::sync::start(app.handle());

        history::start_flush(app.handle());
        #[cfg(target_os = "android")]
        set_android_app(app.handle());
        downloads::start_flush(app.handle());

        form::install_listener(app.handle());

        if let Some(window) = app.get_window("main") {
            let _ = window.set_min_size(Some(tauri::LogicalSize::new(420.0, 320.0)));
            let handle = app.handle().clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::Resized(size) = event {
                    view::on_window_resized(&handle, (size.width, size.height));
                }
            });
        }
        view::apply_inset(app.handle());

        crate::emit_event(app.handle(), "tabs.state", {
            let s = app
                .state::<tabs::Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .tabs_state();
            serde_json::to_value(s).unwrap_or(serde_json::Value::Null)
        });

        #[cfg(all(desktop, not(target_os = "linux")))]
        install_tab_menu(app.handle())?;

        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            if let Some(gset) = gtk::Settings::default() {
                gset.set_gtk_application_prefer_dark_theme(true);
                gset.set_gtk_theme_name(Some("Adwaita-dark"));
            }
            let css = gtk::CssProvider::new();
            let _ = css.load_from_data(
                b"#aegis-fs-exit{background-color:#1f1f1f;border:1px solid #3a3a3a;}\
                      #aegis-fs-exit:hover{background-color:#333333;}\
                      #aegis-fs-exit label{color:#eaeaea;font-size:15px;font-weight:700;}",
            );
            if let Some(screen) = gtk::gdk::Screen::default() {
                gtk::StyleContext::add_provider_for_screen(
                    &screen,
                    &css,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }
        }

        #[cfg(target_os = "linux")]
        install_adblock(app.handle().clone());
        #[cfg(debug_assertions)]
        let t_prewarm = std::time::Instant::now();
        webrtc_shim::prewarm();
        #[cfg(debug_assertions)]
        log::info!(
            "[aegis-perf] setup: shim prewarm took {}ms",
            t_prewarm.elapsed().as_millis()
        );
        #[cfg(desktop)]
        {
            #[cfg(debug_assertions)]
            let t_engine = std::time::Instant::now();
            std::thread::spawn(|| {
                let _ = adblock_engine::should_block(
                    "https://aegis.invalid/",
                    "https://aegis.invalid/",
                    "document",
                );
            });
            #[cfg(debug_assertions)]
            log::info!(
                "[aegis-perf] setup: ad-block engine warm-up dispatched in {}ms",
                t_engine.elapsed().as_millis()
            );
        }
        #[cfg(debug_assertions)]
        log::info!(
            "[aegis-perf] setup: total setup took {}ms",
            t_setup.elapsed().as_millis()
        );
        Ok(())
    });
    let builder = builder.invoke_handler(tauri::generate_handler![
        ipc,
        popover::popover_picked,
        popover::popover_ready
    ]);

    builder
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::ffi_guard;

    #[test]
    fn no_production_code_resolves_the_app_data_dir_past_the_cached_copy() {
        let sources: &[(&str, &str)] = &[
            ("customfilters.rs", include_str!("customfilters.rs")),
            ("data.rs", include_str!("data.rs")),
            ("downloads.rs", include_str!("downloads.rs")),
            ("history.rs", include_str!("history.rs")),
            ("jsonstore.rs", include_str!("jsonstore.rs")),
            ("permissions.rs", include_str!("permissions.rs")),
            ("redirect_guard.rs", include_str!("redirect_guard.rs")),
            ("settings.rs", include_str!("settings.rs")),
            ("sync.rs", include_str!("sync.rs")),
            ("sync_identity.rs", include_str!("sync_identity.rs")),
            ("sync_keystore.rs", include_str!("sync_keystore.rs")),
            ("sync_stores.rs", include_str!("sync_stores.rs")),
            ("sync_vault.rs", include_str!("sync_vault.rs")),
            ("tabs.rs", include_str!("tabs.rs")),
            ("vault.rs", include_str!("vault.rs")),
        ];
        let production = |src: &str| -> String {
            let head = src
                .split_once("\n#[cfg(test)]\nmod tests {")
                .map_or(src, |(h, _)| h);
            head.lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .flat_map(|l| l.chars())
                .filter(|c| !c.is_whitespace())
                .collect()
        };
        for (name, src) in sources {
            let prod = production(src);
            assert!(
                !prod.contains(".app_data_dir()"),
                "{name} resolves the app data dir directly; use crate::app_data_dir(app) — \
                 on Android the direct call deadlocks when a UI-thread JNI export reaches it"
            );
        }
        let lib = production(include_str!("lib.rs"));
        assert_eq!(
            lib.matches(".app_data_dir()").count(),
            2,
            "lib.rs: helper fallback + setup only"
        );
        assert!(
            lib.contains("ifletOk(dir)=app.path().app_data_dir(){app.manage(AppDataDir(dir));}"),
            "setup() must resolve and manage the app data dir"
        );
    }

    #[test]
    fn app_data_dir_serves_the_managed_copy() {
        use tauri::Manager;
        crate::test_support::with_tmp_app(|app| {
            let resolved = app.path().app_data_dir().expect("resolves");
            assert_eq!(super::app_data_dir(app).expect("fallback"), resolved);
            let pinned = resolved.join("pinned-by-setup");
            app.manage(super::AppDataDir(pinned.clone()));
            assert_eq!(super::app_data_dir(app).expect("managed"), pinned);
        });
    }

    #[cfg(target_os = "linux")]
    fn usable_only(usable: &[&str]) -> impl Fn(&std::path::Path) -> bool {
        let owned: Vec<std::path::PathBuf> = usable.iter().map(std::path::PathBuf::from).collect();
        move |p: &std::path::Path| owned.iter().any(|u| u == p)
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_usable_bundled_plugin_dir_is_used_alone() {
        let got = super::choose_gst_plugin_dirs(
            Some(std::path::Path::new("/app/usr/lib/gstreamer-1.0")),
            "",
            usable_only(&["/app/usr/lib/gstreamer-1.0", "/usr/lib64/gstreamer-1.0"]),
        );
        assert_eq!(
            got,
            vec![std::path::PathBuf::from("/app/usr/lib/gstreamer-1.0")],
            "a usable bundled dir must be used alone, with no host dir appended"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn an_unusable_inherited_plugin_dir_is_dropped_rather_than_kept() {
        let bundle = "/app/usr/lib/gstreamer-1.0";
        let host = "/usr/lib64/gstreamer-1.0";
        let got = super::choose_gst_plugin_dirs(None, &format!("{bundle}:"), usable_only(&[host]));
        assert!(
            !got.iter().any(|d| d.to_string_lossy() == bundle),
            "a dir this process cannot load must never reach the search path, got {got:?}"
        );
        assert_eq!(
            got,
            vec![std::path::PathBuf::from(host)],
            "the host's arch-correct dir must be what is left"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_usable_inherited_plugin_dir_is_kept_searched_first_and_never_repeated() {
        let mine = "/opt/mine/gstreamer-1.0";
        let got = super::choose_gst_plugin_dirs(
            None,
            &format!("{mine}:/usr/lib/gstreamer-1.0:{mine}"),
            usable_only(&[mine, "/usr/lib/gstreamer-1.0"]),
        );
        assert_eq!(
            got,
            vec![
                std::path::PathBuf::from(mine),
                std::path::PathBuf::from("/usr/lib/gstreamer-1.0"),
            ],
            "a usable inherited dir must survive once, ahead of the well-known ones"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn an_unusable_bundled_plugin_dir_falls_through_to_the_host() {
        let got = super::choose_gst_plugin_dirs(
            Some(std::path::Path::new("/app/usr/lib/gstreamer-1.0")),
            "",
            usable_only(&["/usr/lib64/gstreamer-1.0"]),
        );
        assert_eq!(
            got,
            vec![std::path::PathBuf::from("/usr/lib64/gstreamer-1.0")],
            "a wrong-architecture bundled dir must not win the search"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn no_unusable_or_duplicate_directory_reaches_the_real_search_path() {
        let got = super::choose_gst_plugin_dirs(None, "", super::is_gst_plugin_dir);
        for dir in &got {
            assert!(
                super::is_gst_plugin_dir(dir),
                "{dir:?} is on the search path but is not a host-arch plugin dir"
            );
        }
        let mut sorted = got.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), got.len(), "a dir is searched twice: {got:?}");
        let first_usable = super::HOST_GST_PLUGIN_DIRS
            .iter()
            .find(|d| super::is_gst_plugin_dir(std::path::Path::new(d)));
        if let Some(expected) = first_usable {
            assert_eq!(
                got.first().map(|d| d.to_string_lossy().into_owned()),
                Some((*expected).to_string()),
                "the first usable host dir must lead the search path, got {got:?}"
            );
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_honoured_scanner_name_is_never_left_pointing_at_a_missing_file() {
        let _guard = crate::test_support::lock();
        const K1: &str = concat!("GST_PLUGIN_SCANNER", "_1_0");
        const K2: &str = "GST_PLUGIN_SCANNER";
        let saved = (std::env::var_os(K1), std::env::var_os(K2));
        let any_scanner = super::GST_SCANNER_CANDIDATES
            .iter()
            .any(|p| std::path::Path::new(p).exists());

        std::env::set_var(K1, "/nonexistent/aegis-gst/no-such-scanner");
        super::repoint_gst_plugin_scanner();
        let after = std::env::var(K1).unwrap_or_default();
        let now_exists = std::path::Path::new(&after).exists();

        match saved {
            (Some(a), Some(b)) => {
                std::env::set_var(K1, a);
                std::env::set_var(K2, b);
            }
            (Some(a), None) => {
                std::env::set_var(K1, a);
                std::env::remove_var(K2);
            }
            (None, Some(b)) => {
                std::env::remove_var(K1);
                std::env::set_var(K2, b);
            }
            (None, None) => {
                std::env::remove_var(K1);
                std::env::remove_var(K2);
            }
        }

        assert_eq!(
            now_exists, any_scanner,
            "with a scanner present={any_scanner}, {K1} ended as {after:?} \
             (exists={now_exists}); it must be repointed at a real file"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_valid_scanner_path_is_left_untouched() {
        let _guard = crate::test_support::lock();
        const K1: &str = concat!("GST_PLUGIN_SCANNER", "_1_0");
        let saved = std::env::var_os(K1);
        let real = std::env::current_exe().expect("test binary path");
        std::env::set_var(K1, &real);
        super::repoint_gst_plugin_scanner();
        let after = std::env::var(K1).unwrap_or_default();
        match saved {
            Some(v) => std::env::set_var(K1, v),
            None => std::env::remove_var(K1),
        }
        assert_eq!(
            after,
            real.to_string_lossy().into_owned(),
            "an existing scanner path must not be rewritten"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn restoring_the_scanner_also_restores_the_registry_scanner_trust() {
        let _guard = crate::test_support::lock();
        const REUSE: &str = "GST_REGISTRY_REUSE_PLUGIN_SCANNER";
        const K1: &str = concat!("GST_PLUGIN_SCANNER", "_1_0");
        let saved = (
            std::env::var_os(REUSE),
            std::env::var_os(K1),
            std::env::var_os("GST_PLUGIN_SCANNER"),
        );
        let any_scanner = super::GST_SCANNER_CANDIDATES
            .iter()
            .any(|p| std::path::Path::new(p).exists());
        if !any_scanner {
            return;
        }

        std::env::set_var(REUSE, "no");
        std::env::set_var(K1, "/nonexistent/aegis-gst/no-such-scanner");
        let repaired = super::repoint_gst_plugin_scanner();
        let after_repaired = std::env::var(REUSE).unwrap_or_default();

        std::env::set_var(REUSE, "no");
        std::env::set_var(K1, std::env::current_exe().expect("test binary path"));
        let honoured = super::repoint_gst_plugin_scanner();
        let after_honoured = std::env::var(REUSE).unwrap_or_default();

        match saved {
            (Some(r), Some(a), Some(b)) => {
                std::env::set_var(REUSE, r);
                std::env::set_var(K1, a);
                std::env::set_var("GST_PLUGIN_SCANNER", b);
            }
            _ => {
                std::env::remove_var(REUSE);
                match saved.1 {
                    Some(a) => std::env::set_var(K1, a),
                    None => std::env::remove_var(K1),
                }
                match saved.2 {
                    Some(b) => std::env::set_var("GST_PLUGIN_SCANNER", b),
                    None => std::env::remove_var("GST_PLUGIN_SCANNER"),
                }
            }
        }

        assert!(
            repaired,
            "a scanner exists on this machine, so one must have been found"
        );
        assert!(
            honoured,
            "an already-resolvable scanner must count as resolved"
        );
        assert_ne!(
            after_repaired, "no",
            "a repaired scanner must stop GStreamer distrusting scanner output"
        );
        assert_ne!(
            after_honoured, "no",
            "an already-honoured scanner must clear it too — the hook set it on this launch"
        );
    }

    const MODULE_ALLOW_PREFIX: &str = concat!("#", "![allow(");

    #[test]
    fn the_renderer_capability_grants_only_what_the_renderer_calls() {
        let path = format!("{}/capabilities/default.json", env!("CARGO_MANIFEST_DIR"));
        let raw =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
        let v: serde_json::Value =
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{path} is not JSON: {e}"));
        let perms: Vec<&str> = v["permissions"]
            .as_array()
            .expect("capabilities/default.json must carry a `permissions` array")
            .iter()
            .map(|p| p.as_str().expect("every permission must be a string"))
            .collect();
        assert_eq!(
            perms,
            vec!["core:event:default", "allow-ipc"],
            "the renderer capability must name EXACTLY these two: `core:event:default` for \
             `listen`, and `allow-ipc` for the app's own command. Widen it here and in the \
             same commit add the code that needs the new permission, with a test."
        );
        assert_eq!(v["identifier"], "default", "the identifier must not change");
        assert_eq!(
            v["webviews"],
            serde_json::json!(["main"]),
            "the capability must stay bound to the CHROME webview alone. It is scoped by \
             `webviews` rather than `windows` because content webviews share the `main` \
             WINDOW: a `windows` list would hand every tab the chrome's full privileges."
        );
        assert!(
            v.get("windows").is_none(),
            "a `windows` entry in capabilities/default.json matches the `main` WINDOW, which \
             every content webview shares with the chrome — it would grant each tab everything \
             this file grants. Scope by `webviews`."
        );
    }

    #[test]
    fn no_dialog_plugin_is_registered_or_declared() {
        let manifest = format!("{}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
        let raw = std::fs::read_to_string(&manifest)
            .unwrap_or_else(|e| panic!("cannot read {manifest}: {e}"));
        let mut in_deps = false;
        let mut names: Vec<&str> = Vec::new();
        for line in raw.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_deps = line == "[dependencies]";
                continue;
            }
            if in_deps && !line.is_empty() && !line.starts_with('#') {
                if let Some((name, _)) = line.split_once('=') {
                    names.push(name.trim());
                }
            }
        }
        assert!(
            !names.contains(&"tauri-plugin-dialog"),
            "tauri-plugin-dialog is back in [dependencies] — if something now needs an OS \
             native file dialog, say so in the commit that adds it and grant the matching \
             `dialog:*` permission in capabilities/default.json at the same time"
        );

        let needle = ["tauri", "_plugin_", "dialog", "::"].concat();
        let realistic = ["tauri", "_plugin_", "dialog", "::init()"].concat();
        assert!(
            realistic.contains(&needle),
            "the needle no longer matches a realistic registration, so the scan below is vacuous"
        );

        let src_dir = format!("{}/src", env!("CARGO_MANIFEST_DIR"));
        let mut offenders: Vec<String> = Vec::new();
        for entry in std::fs::read_dir(&src_dir).expect("the crate's src/ directory is readable") {
            let path = entry.expect("readable directory entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("readable .rs source file");
            if text.contains(&needle) {
                offenders.push(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        assert!(
            offenders.is_empty(),
            "a dialog plugin is being registered again, in {offenders:?}"
        );
    }

    fn blanket_dead_code_allow_lines(text: &str) -> Vec<usize> {
        text.lines()
            .enumerate()
            .filter(|(_, line)| {
                let t = line.trim();
                t.starts_with(MODULE_ALLOW_PREFIX) && t.contains("dead_code")
            })
            .map(|(i, _)| i + 1)
            .collect()
    }

    #[test]
    fn no_module_carries_a_blanket_dead_code_allow() {
        let src_dir = format!("{}/src", env!("CARGO_MANIFEST_DIR"));
        let mut offenders: Vec<String> = Vec::new();
        let mut read = 0usize;
        for entry in std::fs::read_dir(&src_dir).expect("the crate's src/ directory is readable") {
            let path = entry.expect("readable directory entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            read += 1;
            let text = std::fs::read_to_string(&path).expect("readable .rs source file");
            if !blanket_dead_code_allow_lines(&text).is_empty() {
                offenders.push(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }

        offenders.sort();

        let crate_root = std::fs::read_to_string(format!("{src_dir}/lib.rs"))
            .expect("the crate root is readable");
        let declared = crate_root
            .lines()
            .filter(|l| {
                let t = l.trim();
                t.starts_with("mod ") && t.ends_with(';')
            })
            .count();
        assert!(
            read >= declared,
            "the scan read {read} .rs files but lib.rs declares {declared} modules, so the walk \
             is not finding every file and an offender list of {offenders:?} would prove nothing"
        );

        assert_eq!(
            offenders,
            Vec::<String>::new(),
            "a module gained a blanket dead-code allow. Give the module a cfg gate instead — and \
             keep a `test` arm on it so its unit tests still run on the platforms where it is \
             otherwise absent. A blanket allow hides dead code on the platform that DOES \
             compile the module, which is exactly where you want to hear about it. A module \
             declared PRIVATE never needs one at all: nothing inside it is exported, so \
             rustc already applies the dead-code cap on every crate type, `cdylib` included."
        );
    }

    #[test]
    fn the_blanket_allow_scan_separates_module_allows_from_scoped_and_commented_ones() {
        let sample = concat!(
            "#![allow(dead_code)]\n",
            "  #![allow(dead_code)]  // indented, still module level\n",
            "#![allow(unused_imports)]\n",
            "#[allow(dead_code)]\n",
            "#[cfg_attr(target_os = \"android\", allow(dead_code))]\n",
            "// #![allow(dead_code)]\n",
            "/* #![allow(dead_code)] */\n",
            "fn clean() {}\n",
        );
        assert_eq!(
            blanket_dead_code_allow_lines(sample),
            vec![1, 2],
            "only the two module-level allows count: the per-item attribute, the cfg_attr, the \
             line comment, the block comment and the unrelated module allow are all not one"
        );
    }

    #[test]
    fn the_resize_handler_does_not_re_run_the_layout_for_a_configure_that_only_moved() {
        let src = crate::test_support::rust_production_source(include_str!("lib.rs"));
        let handler = src
            .split("window.on_window_event")
            .nth(1)
            .and_then(|rest| rest.split("});").next())
            .expect("lib.rs still registers window.on_window_event");
        assert!(
            handler.contains("on_window_resized"),
            "the Resized arm still calls the layout unconditionally; tao sends Resized for EVERY \
             configure, so a pure window move re-runs layout() once per drag frame"
        );
        assert!(
            !handler.contains("view::apply_inset"),
            "the Resized arm bypasses the size-unchanged check (on_window_resized owns it)"
        );
    }

    #[test]
    fn adblock_convert_is_gated_at_its_mod_declaration() {
        let src = crate::test_support::rust_production_source(include_str!("lib.rs"));
        let lines: Vec<&str> = src.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.trim() == "mod adblock_convert;")
            .expect("lib.rs still declares the adblock_convert module");
        let gate = lines[..at]
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .expect("the declaration has a line above it");
        assert!(
            gate.trim().starts_with("#[cfg("),
            "adblock_convert is declared with no cfg attribute ({gate:?}). Its only caller is \
             `install_adblock`, which is `#[cfg(target_os = \"linux\")]`, so the module is dead \
             on every other platform and needs a gate on the declaration, not an allow"
        );
        assert!(
            gate.contains("linux") && gate.contains("test"),
            "the gate must compile the module where it has a caller AND under test, or its eight \
             conversion tests stop running off Linux ({gate:?})"
        );
    }

    #[test]
    fn adblock_convert_is_compiled_for_its_own_tests_off_linux() {
        assert_eq!(
            crate::adblock_convert::to_content_blocker_chunks(&[], 1, &[]).expect("no rules in"),
            Vec::<String>::new(),
            "an empty filter list converts to no chunks at all"
        );
    }

    #[test]
    fn ffi_guard_passes_a_normal_result_through() {
        assert_eq!(ffi_guard(|| 42u32), Some(42));
        assert_eq!(ffi_guard(|| "ok"), Some("ok"));
        assert_eq!(ffi_guard(Vec::<u8>::new), Some(Vec::new()));
    }

    #[test]
    fn ffi_guard_turns_a_panic_into_none() {
        assert_eq!(ffi_guard(|| panic!("boom")), None);
        assert_eq!(
            ffi_guard(|| -> u32 { panic!("boom") }),
            None,
            "a panicking closure with a non-() return type must still yield None"
        );
    }

    #[test]
    fn ffi_guard_catches_a_panic_from_a_nested_call() {
        fn inner() -> u8 {
            panic!("nested boom")
        }
        fn outer() -> u8 {
            inner()
        }
        assert_eq!(ffi_guard(outer), None);
    }
}
