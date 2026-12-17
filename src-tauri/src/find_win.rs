// Design notes: src-tauri/DESIGN-NOTES.md § src/find_win.rs
use tauri::{AppHandle, Manager, Runtime};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Environment15, ICoreWebView2Find, ICoreWebView2_28,
};
use webview2_com::{
    FindActiveMatchIndexChangedEventHandler, FindMatchCountChangedEventHandler,
    FindStartCompletedHandler,
};
use windows::core::{Interface, HSTRING};

fn handler_query(id: u32) -> String {
    crate::find::live_query(id)
}

unsafe fn get_find(pw: &tauri::webview::PlatformWebview) -> Option<ICoreWebView2Find> {
    let core = pw.controller().CoreWebView2().ok()?;
    core.cast::<ICoreWebView2_28>().ok()?.Find().ok()
}

pub fn install(pw: &tauri::webview::PlatformWebview, app: AppHandle, id: u32) {
    unsafe {
        let Some(find) = get_find(pw) else { return };

        let app_mc = app.clone();
        let find_mc = find.clone();
        let mc_handler =
            FindMatchCountChangedEventHandler::create(Box::new(move |_sender, _args| {
                let mut count: i32 = 0;
                let _ = find_mc.MatchCount(&mut count);
                let mut active: i32 = 0;
                let _ = find_mc.ActiveMatchIndex(&mut active);
                crate::find::emit_state(
                    &app_mc,
                    id,
                    &handler_query(id),
                    count.max(0) as u32,
                    active.max(0) as u32,
                );
                Ok(())
            }));
        let mut token_mc: i64 = 0;
        let _ = find.add_MatchCountChanged(&mc_handler, &mut token_mc);

        let app_ai = app.clone();
        let find_ai = find.clone();
        let ai_handler =
            FindActiveMatchIndexChangedEventHandler::create(Box::new(move |_sender, _args| {
                let mut count: i32 = 0;
                let _ = find_ai.MatchCount(&mut count);
                let mut active: i32 = 0;
                let _ = find_ai.ActiveMatchIndex(&mut active);
                crate::find::emit_state(
                    &app_ai,
                    id,
                    &handler_query(id),
                    count.max(0) as u32,
                    active.max(0) as u32,
                );
                Ok(())
            }));
        let mut token_ai: i64 = 0;
        let _ = find.add_ActiveMatchIndexChanged(&ai_handler, &mut token_ai);
    }
}

pub fn start<R: Runtime>(app: &AppHandle<R>, id: u32, query: &str, case_sensitive: bool) {
    let Some(content) = app.get_webview(&crate::nav::content_label(id)) else {
        return;
    };
    let q = query.to_string();
    crate::find::note_query(id, &q);
    let cs = case_sensitive;
    let app_clone = app.clone();
    let _ = content.with_webview(move |pw| unsafe {
        let Some(find) = get_find(&pw) else { return };

        if q.is_empty() {
            let _ = find.Stop();
            crate::find::forget_query(id);
            crate::find::emit_state(&app_clone, id, "", 0, 0);
            return;
        }

        let env = pw.environment();
        let Ok(env15) = env.cast::<ICoreWebView2Environment15>() else {
            return;
        };
        let Ok(opts) = env15.CreateFindOptions() else {
            return;
        };
        let _ = opts.SetFindTerm(&HSTRING::from(q.as_str()));
        let _ = opts.SetIsCaseSensitive(cs);
        let _ = opts.SetShouldHighlightAllMatches(true);
        let _ = opts.SetSuppressDefaultFindDialog(true);

        let completed = FindStartCompletedHandler::create(Box::new(|_hr| Ok(())));
        let _ = find.Start(&opts, &completed);
    });
}

pub fn next<R: Runtime>(app: &AppHandle<R>, id: u32) {
    with_find(app, id, |find| unsafe {
        let _ = find.FindNext();
    });
}

pub fn prev<R: Runtime>(app: &AppHandle<R>, id: u32) {
    with_find(app, id, |find| unsafe {
        let _ = find.FindPrevious();
    });
}

pub fn close<R: Runtime>(app: &AppHandle<R>, id: u32) {
    with_find(app, id, |find| unsafe {
        let _ = find.Stop();
    });
    crate::find::forget_query(id);
    crate::find::emit_state(app, id, "", 0, 0);
}

fn with_find<G, R: Runtime>(app: &AppHandle<R>, id: u32, g: G)
where
    G: FnOnce(&ICoreWebView2Find) + Send + 'static,
{
    let Some(content) = app.get_webview(&crate::nav::content_label(id)) else {
        return;
    };
    let _ = content.with_webview(move |pw| unsafe {
        if let Some(find) = get_find(&pw) {
            g(&find);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::handler_query;

    #[test]
    fn a_match_count_change_reports_the_live_query_not_an_empty_one() {
        crate::find::note_query(7, "needle");
        let reported = handler_query(7);
        crate::find::forget_query(7);
        assert_eq!(
            reported, "needle",
            "the renderer REPLACES its whole find.state, so a hardcoded empty \
             query clears the text the user is typing"
        );
    }

    #[test]
    fn a_change_event_for_a_tab_with_no_find_session_reports_an_empty_query() {
        crate::find::forget_query(7);
        assert_eq!(handler_query(7), "");
    }
}
