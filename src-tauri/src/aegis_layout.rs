// Design notes: src-tauri/DESIGN-NOTES.md § src/aegis_layout.rs
pub const PARK_X: i32 = -10000;
pub const PARK_Y: i32 = -10000;

const _: () = assert!(
    PARK_X + 8192 < 0 && PARK_Y + 8192 < 0,
    "a park coordinate of -10000 does not clear an 8k window; the parked webview's far edge \
     would still be on screen and it would paint over the chrome"
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Chrome,
    Content { shown: bool },
    Passthrough,
    Surface { rect: Option<Rect> },
}

pub type Insets = (i32, i32, i32);

pub fn rect_for(role: Role, size: (i32, i32), insets: Insets) -> Option<Rect> {
    let (fw, fh) = (size.0.max(0), size.1.max(0));
    let (left, top, right) = insets;
    match role {
        Role::Chrome => Some(Rect::new(0, 0, fw, fh)),
        Role::Content { shown: true } => Some(Rect::new(
            left,
            top,
            (fw - left - right).max(0),
            (fh - top).max(0),
        )),
        Role::Content { shown: false } => Some(Rect::new(
            PARK_X,
            PARK_Y,
            (fw - left - right).max(0),
            (fh - top).max(0),
        )),
        Role::Passthrough => None,
        Role::Surface { rect: Some(r) } => Some(r),
        Role::Surface { rect: None } => Some(Rect::new(PARK_X, PARK_Y, fw, fh)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: (i32, i32) = (1280, 800);
    const INSETS: Insets = (0, 164, 0);

    #[test]
    fn the_chrome_webview_fills_the_window_and_not_the_inset_area() {
        assert_eq!(
            rect_for(Role::Chrome, WIN, INSETS),
            Some(Rect::new(0, 0, 1280, 800))
        );
    }

    #[test]
    fn a_shown_content_webview_sits_at_the_inset_and_fills_the_rest() {
        assert_eq!(
            rect_for(Role::Content { shown: true }, WIN, INSETS),
            Some(Rect::new(0, 164, 1280, 636))
        );
    }

    #[test]
    fn left_and_right_insets_both_narrow_the_content_webview() {
        assert_eq!(
            rect_for(Role::Content { shown: true }, WIN, (360, 164, 40)),
            Some(Rect::new(360, 164, 880, 636))
        );
    }

    #[test]
    fn an_open_surface_is_placed_where_the_chrome_measured_it() {
        let r = Rect::new(120, 44, 640, 312);
        assert_eq!(
            rect_for(Role::Surface { rect: Some(r) }, WIN, INSETS),
            Some(r)
        );
        assert_eq!(
            rect_for(Role::Surface { rect: Some(r) }, WIN, (360, 900, 40)),
            Some(r)
        );
    }

    #[test]
    fn a_surface_rect_that_overhangs_the_window_is_passed_through_not_clipped() {
        let r = Rect::new(-40, 44, 5000, 312);
        assert_eq!(
            rect_for(Role::Surface { rect: Some(r) }, WIN, INSETS),
            Some(r)
        );
    }

    #[test]
    fn a_closed_surface_is_parked_offscreen_at_the_window_size() {
        let parked = rect_for(Role::Surface { rect: None }, WIN, INSETS)
            .expect("a parked surface is still SIZED, only moved");
        assert_eq!((parked.x, parked.y), (PARK_X, PARK_Y));
        assert_eq!(
            (parked.w, parked.h),
            (1280, 800),
            "parking must not resize it: showing a popover again is then a pure move"
        );
    }

    #[test]
    fn a_zero_sized_window_park_stays_offscreen() {
        let parked = rect_for(Role::Surface { rect: None }, (0, 0), INSETS).expect("sized");
        assert_eq!((parked.x, parked.y), (PARK_X, PARK_Y));
        assert_eq!((parked.w, parked.h), (0, 0));
    }

    #[test]
    fn a_parked_content_webview_is_offscreen_but_keeps_its_size() {
        let parked = rect_for(Role::Content { shown: false }, WIN, INSETS)
            .expect("a parked webview is still SIZED, only moved");
        assert_eq!((parked.x, parked.y), (PARK_X, PARK_Y));
        assert_eq!((parked.w, parked.h), (1280, 636));
    }

    #[test]
    fn parking_does_not_change_the_size_a_shown_webview_would_have() {
        let shown = rect_for(Role::Content { shown: true }, WIN, INSETS).unwrap();
        let parked = rect_for(Role::Content { shown: false }, WIN, INSETS).unwrap();
        assert_eq!((shown.w, shown.h), (parked.w, parked.h));
    }

    #[test]
    fn a_pass_through_child_is_left_to_gtk() {
        assert_eq!(rect_for(Role::Passthrough, WIN, INSETS), None);
        assert_eq!(rect_for(Role::Passthrough, (0, 0), (0, 0, 0)), None);
    }

    #[test]
    fn a_window_narrower_than_its_own_insets_clamps_at_zero_rather_than_going_negative() {
        assert_eq!(
            rect_for(Role::Content { shown: true }, (200, 800), (360, 164, 40)),
            Some(Rect::new(360, 164, 0, 636))
        );
        assert_eq!(
            rect_for(Role::Chrome, (-50, -50), INSETS),
            Some(Rect::new(0, 0, 0, 0))
        );
    }

    #[test]
    fn fullscreen_is_inside_ordinary_geometry_and_needs_no_special_case() {
        assert_eq!(
            rect_for(Role::Content { shown: true }, WIN, (0, 0, 0)),
            Some(Rect::new(0, 0, 1280, 800))
        );
    }

    #[test]
    fn a_parked_webview_stays_entirely_offscreen_at_every_window_size() {
        for (fw, fh) in [(320, 240), (1280, 800), (3840, 2160), (7680, 4320)] {
            let parked = rect_for(Role::Content { shown: false }, (fw, fh), INSETS)
                .expect("a parked webview is still sized");
            assert!(
                parked.x + parked.w < 0 && parked.y + parked.h < 0,
                "a {fw}x{fh} window parks its content at {:?}..x{:?}, which still overlaps the \
                 screen origin",
                parked.x,
                parked.x + parked.w
            );
        }
    }
}
