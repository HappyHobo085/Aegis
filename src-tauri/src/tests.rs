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
        ("sync/mod.rs", include_str!("sync/mod.rs")),
        ("sync/device.rs", include_str!("sync/device.rs")),
        ("sync/dispatch.rs", include_str!("sync/dispatch.rs")),
        ("sync/pass.rs", include_str!("sync/pass.rs")),
        ("sync/transport.rs", include_str!("sync/transport.rs")),
        ("sync_identity.rs", include_str!("sync_identity.rs")),
        ("sync_keystore.rs", include_str!("sync_keystore.rs")),
        ("sync_stores.rs", include_str!("sync_stores.rs")),
        ("sync_vault.rs", include_str!("sync_vault.rs")),
        ("tabs.rs", include_str!("tabs.rs")),
        ("vault/mod.rs", include_str!("vault/mod.rs")),
        ("vault/backoff.rs", include_str!("vault/backoff.rs")),
        ("vault/dispatch.rs", include_str!("vault/dispatch.rs")),
        ("vault/seal.rs", include_str!("vault/seal.rs")),
        ("vault/sync_bridge.rs", include_str!("vault/sync_bridge.rs")),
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
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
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
    for path in crate_rs_files(&src_dir) {
        let text = std::fs::read_to_string(&path).expect("readable .rs source file");
        if text.contains(&needle) {
            offenders.push(
                path.strip_prefix(&src_dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    assert!(
        offenders.is_empty(),
        "a dialog plugin is being registered again, in {offenders:?}"
    );
}

fn crate_rs_files(src_dir: &str) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(src_dir)];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("a crate source directory is readable") {
            let path = entry.expect("readable directory entry").path();
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
            {
                continue;
            }
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    out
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
    for path in crate_rs_files(&src_dir) {
        read += 1;
        let text = std::fs::read_to_string(&path).expect("readable .rs source file");
        if !blanket_dead_code_allow_lines(&text).is_empty() {
            offenders.push(
                path.strip_prefix(&src_dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }

    offenders.sort();

    let crate_root =
        std::fs::read_to_string(format!("{src_dir}/lib.rs")).expect("the crate root is readable");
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
