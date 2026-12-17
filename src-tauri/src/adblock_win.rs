// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock_win.rs
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Environment, ICoreWebView2WebResourceRequestedEventArgs,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
};
use webview2_com::WebResourceRequestedEventHandler;
use windows::core::{Result, HSTRING, PWSTR};

pub fn install(pw: &tauri::webview::PlatformWebview, app: tauri::AppHandle, id: u32) {
    let controller = pw.controller();
    let environment = pw.environment();
    unsafe {
        let core = match controller.CoreWebView2() {
            Ok(c) => c,
            Err(_) => return,
        };
        if core
            .AddWebResourceRequestedFilter(
                &HSTRING::from("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            )
            .is_err()
        {
            return;
        }
        let env = environment.clone();
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |core, args| {
            if let Some(args) = args {
                if handle(&env, core.as_ref(), &args).unwrap_or(false) {
                    crate::adblock::note_blocked(&app, id);
                }
            }
            Ok(())
        }));
        let mut token: i64 = 0;
        let _ = core.add_WebResourceRequested(&handler, &mut token);
    }
}

unsafe fn page_url(core: Option<&ICoreWebView2>) -> String {
    let Some(core) = core else {
        return String::new();
    };
    let mut src = PWSTR::null();
    if core.Source(&mut src).is_err() || src.is_null() {
        return String::new();
    }
    webview2_com::take_pwstr(src)
}

unsafe fn handle(
    env: &ICoreWebView2Environment,
    core: Option<&ICoreWebView2>,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> Result<bool> {
    let request = args.Request()?;
    let mut uri = PWSTR::null();
    request.Uri(&mut uri)?;
    if uri.is_null() {
        return Ok(false);
    }
    let url = webview2_com::take_pwstr(uri);
    if !url.starts_with("http") {
        return Ok(false);
    }
    let page = page_url(core);
    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
    let _ = args.ResourceContext(&mut context);
    if crate::adblock_engine::should_block(
        &url,
        &page,
        crate::adblock::win_resource_type(context.0),
    ) {
        let response = env.CreateWebResourceResponse(
            None,
            204,
            &HSTRING::from("Blocked by Aegis"),
            &HSTRING::from(""),
        )?;
        args.SetResponse(&response)?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MANIFEST,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SIGNED_EXCHANGE,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
    };

    #[test]
    fn the_type_table_is_keyed_on_the_real_webview2_values() {
        let mapped = [
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT.0, "document"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET.0, "stylesheet"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE.0, "image"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA.0, "media"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT.0, "font"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT.0, "script"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST.0, "xhr"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH.0, "xhr"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET.0, "websocket"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MANIFEST.0, "web_manifest"),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING.0, "ping"),
            (
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT.0,
                "csp_report",
            ),
        ];
        for (context, expected) in mapped {
            assert_eq!(
                crate::adblock::win_resource_type(context),
                expected,
                "WebView2 context {context} must reach the engine as a filter type \
                 EasyList's type options can actually match"
            );
        }
        for context in [
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SIGNED_EXCHANGE.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER.0,
        ] {
            assert_eq!(
                crate::adblock::win_resource_type(context),
                "other",
                "no filter type option targets this context, so it is honestly 'other'"
            );
        }
    }

    #[test]
    fn no_context_a_filter_can_target_is_typed_other() {
        for context in [
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MANIFEST.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING.0,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT.0,
        ] {
            assert_ne!(
                crate::adblock::win_resource_type(context),
                "other",
                "a request of this kind must not be flattened to 'other' — that is what made \
                 every type option in the filter lists inert on Windows"
            );
        }
    }
}
