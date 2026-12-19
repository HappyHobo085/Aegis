// Design notes: src-tauri/DESIGN-NOTES.md § src/aegis_container.rs
use crate::aegis_layout::{Insets, Rect, Role};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::{Insets, Role};
    use crate::aegis_layout::rect_for;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct AegisFixed {
        pub roles: RefCell<Vec<(gtk::Widget, Role)>>,
        pub insets: RefCell<Insets>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AegisFixed {
        const NAME: &'static str = "AegisFixed";
        type Type = super::AegisFixed;
        type ParentType = gtk::Fixed;
    }

    impl ObjectImpl for AegisFixed {}

    impl ContainerImpl for AegisFixed {}

    impl FixedImpl for AegisFixed {}

    impl WidgetImpl for AegisFixed {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn preferred_width(&self) -> (i32, i32) {
            (0, 0)
        }

        fn preferred_height(&self) -> (i32, i32) {
            (0, 0)
        }

        fn size_allocate(&self, allocation: &gtk::Rectangle) {
            let size = (allocation.width(), allocation.height());
            let insets = *self.insets.borrow();
            let registered: Vec<(gtk::Widget, Role)> =
                self.roles.borrow().iter().cloned().collect();

            for (child, role) in &registered {
                if let Some(r) = rect_for(*role, size, insets) {
                    child.set_size_request(r.w, r.h);
                }
            }

            self.parent_size_allocate(allocation);

            for (child, role) in registered {
                match rect_for(role, size, insets) {
                    Some(r) => child.size_allocate(&gtk::Rectangle::new(r.x, r.y, r.w, r.h)),
                    None => {
                        let a = child.allocation();
                        let (_, natural) = child.preferred_size();
                        child.size_allocate(&gtk::Rectangle::new(
                            a.x(),
                            a.y(),
                            natural.width,
                            natural.height,
                        ));
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct AegisFixed(ObjectSubclass<imp::AegisFixed>)
        @extends gtk::Fixed, gtk::Container, gtk::Widget;
}

impl AegisFixed {
    pub fn new() -> Self {
        let f: Self = glib::Object::new();
        f.set_has_window(false);
        f
    }

    pub fn set_insets(&self, insets: Insets) {
        *self.imp().insets.borrow_mut() = insets;
    }

    pub fn set_role(&self, child: &gtk::Widget, role: Role) {
        {
            let mut roles = self.imp().roles.borrow_mut();
            match roles.iter_mut().find(|(w, _)| w == child) {
                Some((_, r)) => *r = role,
                None => roles.push((child.clone(), role)),
            }
        }
        child.queue_resize();
    }

    pub fn park(&self, child: &gtk::Widget) {
        self.set_role(child, Role::Content { shown: false });
    }

    pub fn forget(&self, child: &gtk::Widget) {
        self.imp().roles.borrow_mut().retain(|(w, _)| w != child);
    }

    pub fn registered_role(&self, child: &gtk::Widget) -> Option<Role> {
        self.imp()
            .roles
            .borrow()
            .iter()
            .find(|(w, _)| w == child)
            .map(|(_, r)| *r)
    }
}

pub fn register_surface(widget: &gtk::Widget, rect: Option<Rect>) {
    let Some(fixed) = widget
        .parent()
        .and_then(|p| p.downcast::<AegisFixed>().ok())
    else {
        return;
    };
    fixed.remove(widget);
    fixed.put(widget, 0, 0);
    widget.set_size_request(0, 0);
    widget.show();
    fixed.set_role(widget, Role::Surface { rect });
}

impl Default for AegisFixed {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    fn production() -> String {
        crate::test_support::rust_production_source(include_str!("aegis_container.rs"))
    }

    #[test]
    fn the_container_reports_its_own_zero_minimum_not_a_childs() {
        let src = production();
        for axis in ["width", "height"] {
            let vfunc = format!("fn preferred_{axis}(&self) -> (i32, i32)");
            let start = src
                .find(&vfunc)
                .unwrap_or_else(|| panic!("preferred_{axis} vfunc is gone"));
            let body = &src[start..start + 120];
            assert!(
                body.contains("(0, 0)"),
                "preferred_{axis} must return (0, 0). Anything derived from a child makes the \
                 window's minimum that child's, and the window can then only grow."
            );
            assert!(
                !body.contains("parent_preferred"),
                "preferred_{axis} delegates to the parent, which is GtkFixed's own \
                 request-deriving implementation — that is the behaviour being replaced."
            );
        }
    }

    #[test]
    fn the_container_asks_for_no_size_at_all() {
        let src = production();
        assert!(
            src.contains("gtk::SizeRequestMode::ConstantSize"),
            "request_mode is no longer ConstantSize; GTK may again ask the container to derive \
             a size from a for_size allocation."
        );
    }

    #[test]
    fn size_allocate_writes_the_role_rect_into_each_childs_request_and_never_reads_one() {
        let src = production();
        let start = src
            .find("fn size_allocate(&self, allocation: &gtk::Rectangle)")
            .expect("size_allocate vfunc is gone");
        let body = &src[start..];
        let body = &body[..body.find("\n    }\n").unwrap_or(body.len())];

        assert!(
            body.contains("set_size_request"),
            "size_allocate no longer writes each child's size request before delegating. Without \
             it `parent_size_allocate` allocates every child to its SIZE REQUEST, which is 1x1 \
             for a WebKit webview — MEASURED as native=(0,0 1x1) on every pass — so the toolbar \
             eats its own clicks and every webview resizes through 1x1 (the flicker)."
        );

        for forbidden in [
            ".size_request()",
            ".requested_width()",
            ".requested_height()",
            ".minimum_width()",
            ".minimum_height()",
        ] {
            assert!(
                !body.contains(forbidden),
                "size_allocate consults `{forbidden}` to size a child. A WebKit webview's \
                 request is GTK's default 1x1, so that reintroduces the 1x1 collapse — the \
                 amplifier behind the measured ~57 Hz layout loop."
            );
        }

        let write = body
            .find("set_size_request")
            .expect("the write is required, so it must be locatable");
        let delegate = body.find("parent_size_allocate").expect(
            "size_allocate no longer delegates to GtkFixed, so the container never \
                     records its own allocation and nothing paints",
        );
        assert!(
            write < delegate,
            "the size-request write must come BEFORE `parent_size_allocate`. After it, GtkFixed \
             has already collapsed every child to 1x1 and the write lands too late to prevent \
             anything."
        );

        assert!(
            body.contains("rect_for"),
            "size_allocate no longer resolves roles through `rect_for`; the geometry rules in \
             aegis_layout have stopped driving the allocation."
        );
    }

    #[test]
    fn size_allocate_does_not_re_enter_the_geometry_entry_point() {
        let src = production();
        let start = src
            .find("fn size_allocate(&self, allocation: &gtk::Rectangle)")
            .expect("size_allocate vfunc is gone");
        let body = &src[start..];
        let body = &body[..body.find("\n    }\n").unwrap_or(body.len())];
        for forbidden in ["set_role", "queue_resize", "set_insets"] {
            assert!(
                !body.contains(forbidden),
                "size_allocate calls `{forbidden}`, which queues a resize and re-enters \
                 allocation. Geometry must only change through `set_role`, from outside."
            );
        }
    }

    #[test]
    fn the_subclass_is_a_fixed_so_put_can_parent_children() {
        let src = production();
        assert!(
            src.contains("type ParentType = gtk::Fixed"),
            "the container's parent is no longer GtkFixed. Subclassing gtk::Container looks \
             equivalent and is not: `gtk_fixed_put` parents a child by calling \
             `gtk_widget_set_parent` directly, while `ContainerImpl::add` forwards to \
             GtkContainer's abstract `add`, so every child is silently refused."
        );
        assert!(
            src.contains("impl FixedImpl for AegisFixed"),
            "FixedImpl is missing. It is the trait whose IsSubclassable impl installs the \
             GtkFixed vtable entries this container relies on."
        );
    }

    #[test]
    fn no_signal_handler_can_return_none() {
        let src = production();
        assert!(
            !src.contains("connect_local"),
            "a GTK signal handler appeared in the container. A handler on a `gboolean`-returning \
             signal must return Some(glib::Value::from(false)); returning None ABORTS the process."
        );
    }
}
