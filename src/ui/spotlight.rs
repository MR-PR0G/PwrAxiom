use gtk4::prelude::*;
use gtk4::{Button, CssProvider, EventControllerMotion};
use std::rc::Rc;

/// Adds a subtle cursor-following radial spotlight highlight using
/// GTK4-compatible CSS (`@primary_color` and `alpha(...)`).
pub fn apply(btn: &Button, is_active_fn: Box<dyn Fn() -> bool>) {
    let provider = CssProvider::new();
    btn.style_context()
        .add_provider(&provider, gtk4::STYLE_PROVIDER_PRIORITY_USER);

    let motion = EventControllerMotion::new();
    let is_active_shared: Rc<dyn Fn() -> bool> = Rc::from(is_active_fn);

    let provider_motion = provider.clone();
    let is_active_motion = is_active_shared.clone();
    motion.connect_motion(move |_, x, y| {
        let active = is_active_motion();
        let border = if active {
            "2px solid @primary_color"
        } else {
            "1.5px solid rgba(255, 255, 255, 0.14)"
        };

        let css = format!(
            "button {{
                border: {};
                background-image: radial-gradient(circle 130px at {:.1}px {:.1}px, alpha(@primary_color, 0.16) 0%, alpha(@primary_color, 0.03) 55%, transparent 100%);
            }}",
            border, x, y
        );
        provider_motion.load_from_data(&css);
    });

    let provider_leave = provider.clone();
    let is_active_leave = is_active_shared.clone();
    motion.connect_leave(move |_| {
        let active = is_active_leave();
        let border = if active {
            "2px solid @primary_color"
        } else {
            "1.5px solid rgba(255, 255, 255, 0.08)"
        };

        let css = format!(
            "button {{
                border: {};
                background-image: none;
            }}",
            border
        );
        provider_leave.load_from_data(&css);
    });

    let provider_sync = provider.clone();
    let is_active_sync = is_active_shared;
    btn.connect_local("state-flags-changed", false, move |_args| {
        let active = is_active_sync();
        let border = if active {
            "2px solid @primary_color"
        } else {
            "1.5px solid rgba(255, 255, 255, 0.08)"
        };

        let css = format!("button {{ border: {}; }}", border);
        provider_sync.load_from_data(&css);
        None
    });

    btn.add_controller(motion);
}
