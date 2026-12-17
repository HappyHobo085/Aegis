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
mod tests;
