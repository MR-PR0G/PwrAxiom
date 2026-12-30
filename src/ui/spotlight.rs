use gtk4::prelude::*;
use gtk4::{Button, CssProvider, EventControllerMotion};
use std::rc::Rc;

/// Adds a gentle magnetic cursor-reactive spotlight and directional 3D shadow
/// using GTK4-native CSS (`@primary_color` and `alpha(...)`).
pub fn apply(btn: &Button, is_active_fn: Box<dyn Fn() -> bool>) {
    let provider = CssProvider::new();
    btn.style_context()
        .add_provider(&provider, gtk4::STYLE_PROVIDER_PRIORITY_USER);

    let motion = EventControllerMotion::new();
    let is_active_shared: Rc<dyn Fn() -> bool> = Rc::from(is_active_fn);
    let btn_weak = btn.downgrade();

    let provider_motion = provider.clone();
    let is_active_motion = is_active_shared.clone();
    motion.connect_motion(move |_, x, y| {
        let (w, h) = btn_weak
            .upgrade()
            .map(|b| (b.width().max(1) as f64, b.height().max(1) as f64))
            .unwrap_or((190.0, 58.0));

        // Gentle magnetic shadow pull toward the pointer (max ±4px X, ±2px Y).
        let dx = ((x - w * 0.5) / (w * 0.5)).clamp(-1.0, 1.0);
        let dy = ((y - h * 0.5) / (h * 0.5)).clamp(-1.0, 1.0);
        let sx = dx * 4.0;
        let sy = 5.0 + dy * 2.0;

        let active = is_active_motion();
        let border = if active {
            "1.5px solid @primary_color"
        } else {
            "1px solid alpha(@primary_color, 0.45)"
        };

        let css = format!(
            "button {{
                border: {};
                background-image: radial-gradient(circle 140px at {:.1}px {:.1}px, alpha(@primary_color, 0.22) 0%, alpha(@primary_color, 0.04) 55%, transparent 100%);
                box-shadow: {:.1}px {:.1}px 18px rgba(0, 0, 0, 0.52), 0 0 20px alpha(@primary_color, 0.28), inset 0 1px 0 rgba(255, 255, 255, 0.18);
            }}",
            border, x, y, sx, sy
        );
        provider_motion.load_from_data(&css);
    });

    let provider_leave = provider.clone();
    let is_active_leave = is_active_shared;
    motion.connect_leave(move |_| {
        let active = is_active_leave();
        let css = if active {
            "button {
                border: 1.5px solid @primary_color;
                background-image: linear-gradient(180deg, alpha(@primary_color, 0.26) 0%, alpha(@primary_color, 0.10) 100%);
                box-shadow: 0 6px 18px rgba(0, 0, 0, 0.5), 0 0 24px @secondary_color, inset 0 1px 0 rgba(255, 255, 255, 0.22);
            }"
        } else {
            "button {
                border: 1px solid rgba(255, 255, 255, 0.08);
                border-top-color: rgba(255, 255, 255, 0.18);
                border-bottom-color: rgba(0, 0, 0, 0.65);
                background-image: linear-gradient(180deg, rgba(36, 40, 52, 0.92) 0%, rgba(19, 21, 28, 0.96) 100%);
                box-shadow: 0 6px 14px rgba(0, 0, 0, 0.45), inset 0 1px 0 rgba(255, 255, 255, 0.10);
            }"
        };
        provider_leave.load_from_data(css);
    });

    btn.add_controller(motion);
}
