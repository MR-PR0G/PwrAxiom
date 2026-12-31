use gtk4::cairo;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, DrawingArea, EventControllerKey, EventControllerMotion, GestureDrag,
    Label, Orientation, Switch,
};
use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;

thread_local! {
    static SLIDER_AREAS: RefCell<Vec<glib::WeakRef<DrawingArea>>> = const { RefCell::new(Vec::new()) };
}

/// Redraws every custom-drawn slider after the accent color or theme changes.
pub fn redraw_all_sliders() {
    SLIDER_AREAS.with(|cell| {
        cell.borrow_mut().retain(|weak| {
            if let Some(area) = weak.upgrade() {
                area.queue_draw();
                true
            } else {
                false
            }
        });
    });
}

struct SliderData {
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    labels: Option<Vec<String>>,
    format: Rc<dyn Fn(f64) -> String>,
    badge_override: Option<String>,
    enabled: bool,
    hover: bool,
    dragging: bool,
    drag_start_x: f64,
}

type SliderCallbacks = Rc<RefCell<Vec<Rc<dyn Fn(f64)>>>>;

#[derive(Clone)]
pub struct AxiomSlider {
    root: GtkBox,
    area: DrawingArea,
    value_label: Label,
    data: Rc<RefCell<SliderData>>,
    callbacks: SliderCallbacks,
}

/// Alias emphasizing the discrete choice-track variant.
pub type ChoiceSlider = AxiomSlider;

impl AxiomSlider {
    pub fn new(
        title: &str,
        min: f64,
        max: f64,
        step: f64,
        initial: f64,
        format: impl Fn(f64) -> String + 'static,
    ) -> Self {
        Self::build(title, min, max, step, initial, None, Rc::new(format))
    }

    pub fn choice(title: &str, options: &[&str], initial_index: usize) -> Self {
        let labels: Vec<String> = options.iter().map(|s| s.to_string()).collect();
        let max = labels.len().saturating_sub(1) as f64;
        let initial = initial_index.min(labels.len().saturating_sub(1)) as f64;
        Self::build(
            title,
            0.0,
            max.max(0.0),
            1.0,
            initial,
            Some(labels),
            Rc::new(|v| format!("{:.0}", v)),
        )
    }

    fn build(
        title: &str,
        min: f64,
        max: f64,
        step: f64,
        initial: f64,
        labels: Option<Vec<String>>,
        format: Rc<dyn Fn(f64) -> String>,
    ) -> Self {
        let root = GtkBox::new(Orientation::Vertical, 1);
        root.add_css_class("axiom-control-tile");
        root.set_hexpand(true);

        let header = GtkBox::new(Orientation::Horizontal, 6);
        let title_lbl = Label::builder()
            .label(title)
            .css_classes(["axiom-control-title"])
            .halign(Align::Start)
            .hexpand(true)
            .build();
        let value_label = Label::builder()
            .label("")
            .css_classes(["axiom-value-badge"])
            .halign(Align::End)
            .build();
        header.append(&title_lbl);
        header.append(&value_label);

        let area = DrawingArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        area.set_content_height(20);
        area.set_height_request(20);
        area.set_valign(Align::Fill);
        area.set_focusable(true);
        area.set_can_focus(true);
        area.add_css_class("axiom-slider-area");

        root.append(&header);
        root.append(&area);

        let data = Rc::new(RefCell::new(SliderData {
            min,
            max: max.max(min),
            step: step.max(0.0001),
            value: initial,
            labels,
            format,
            badge_override: None,
            enabled: true,
            hover: false,
            dragging: false,
            drag_start_x: 0.0,
        }));
        {
            let mut d = data.borrow_mut();
            d.value = snap_value(&d, initial);
        }
        update_value_label(&data, &value_label);

        let callbacks: SliderCallbacks = Rc::new(RefCell::new(Vec::new()));

        let data_draw = data.clone();
        area.set_draw_func(move |_, cr, width, height| {
            draw_slider(cr, width, height, &data_draw.borrow());
        });

        let motion = EventControllerMotion::new();
        let d_hover = data.clone();
        let a_hover = area.clone();
        motion.connect_motion(move |_, _, _| {
            let mut d = d_hover.borrow_mut();
            if !d.hover {
                d.hover = true;
                a_hover.queue_draw();
            }
        });
        let d_leave = data.clone();
        let a_leave = area.clone();
        motion.connect_leave(move |_| {
            let mut d = d_leave.borrow_mut();
            if d.hover {
                d.hover = false;
                a_leave.queue_draw();
            }
        });
        area.add_controller(motion);

        let drag = GestureDrag::new();
        let d_begin = data.clone();
        let c_begin = callbacks.clone();
        let v_begin = value_label.clone();
        let a_begin = area.clone();
        drag.connect_drag_begin(move |_, start_x, _| {
            if !d_begin.borrow().enabled {
                return;
            }
            let _ = a_begin.grab_focus();
            {
                let mut d = d_begin.borrow_mut();
                d.dragging = true;
                d.drag_start_x = start_x;
            }
            a_begin.queue_draw();
            apply_pointer_x(&d_begin, &c_begin, &v_begin, &a_begin, start_x);
        });
        let d_update = data.clone();
        let c_update = callbacks.clone();
        let v_update = value_label.clone();
        let a_update = area.clone();
        drag.connect_drag_update(move |_, offset_x, _| {
            if !d_update.borrow().enabled {
                return;
            }
            let start = d_update.borrow().drag_start_x;
            apply_pointer_x(&d_update, &c_update, &v_update, &a_update, start + offset_x);
        });
        let d_end = data.clone();
        let a_end = area.clone();
        drag.connect_drag_end(move |_, _, _| {
            d_end.borrow_mut().dragging = false;
            a_end.queue_draw();
        });
        area.add_controller(drag);

        let key = EventControllerKey::new();
        let d_key = data.clone();
        let c_key = callbacks.clone();
        let v_key = value_label.clone();
        let a_key = area.clone();
        key.connect_key_pressed(move |_, keyval, _, _| {
            let (enabled, min, max, step, value) = {
                let d = d_key.borrow();
                (d.enabled, d.min, d.max, d.step, d.value)
            };
            if !enabled {
                return glib::Propagation::Proceed;
            }
            let target = match keyval {
                gdk::Key::Left | gdk::Key::Down => Some(value - step),
                gdk::Key::Right | gdk::Key::Up => Some(value + step),
                gdk::Key::Page_Down => Some(value - step * 5.0),
                gdk::Key::Page_Up => Some(value + step * 5.0),
                gdk::Key::Home => Some(min),
                gdk::Key::End => Some(max),
                _ => None,
            };
            if let Some(target) = target {
                set_value_impl(&d_key, &c_key, &v_key, &a_key, target);
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        area.add_controller(key);

        SLIDER_AREAS.with(|cell| cell.borrow_mut().push(area.downgrade()));

        Self {
            root,
            area,
            value_label,
            data,
            callbacks,
        }
    }

    pub fn root(&self) -> &GtkBox {
        &self.root
    }

    pub fn value(&self) -> f64 {
        self.data.borrow().value
    }

    pub fn index(&self) -> usize {
        self.data.borrow().value.round().max(0.0) as usize
    }

    pub fn set_value(&self, raw: f64) {
        set_value_impl(
            &self.data,
            &self.callbacks,
            &self.value_label,
            &self.area,
            raw,
        );
    }

    pub fn connect_changed<F: Fn(f64) + 'static>(&self, callback: F) {
        self.callbacks.borrow_mut().push(Rc::new(callback));
    }

    pub fn set_enabled(&self, enabled: bool, tooltip: Option<&str>) {
        self.data.borrow_mut().enabled = enabled;
        self.area.set_can_focus(enabled);
        self.area.set_focusable(enabled);
        self.root.set_opacity(if enabled { 1.0 } else { 0.55 });
        match tooltip {
            Some(text) if !text.is_empty() => self.root.set_tooltip_text(Some(text)),
            _ => {
                if enabled {
                    self.root.set_tooltip_text(None);
                }
            }
        }
        self.area.queue_draw();
    }

    pub fn set_tooltip(&self, text: &str) {
        self.root.set_tooltip_text(Some(text));
    }

    /// Shows a short status word (e.g. "BIOS locked") in the value badge while
    /// the control is unavailable, instead of a misleading numeric value.
    pub fn set_badge_override(&self, text: Option<&str>) {
        self.data.borrow_mut().badge_override = text.map(|s| s.to_string());
        update_value_label(&self.data, &self.value_label);
    }
}

fn snap_value(data: &SliderData, raw: f64) -> f64 {
    let span = data.max - data.min;
    if span <= 0.0 {
        return data.min;
    }
    let clamped = raw.clamp(data.min, data.max);
    let steps = ((clamped - data.min) / data.step).round();
    let snapped = (data.min + steps * data.step).clamp(data.min, data.max);
    (snapped * 10_000.0).round() / 10_000.0
}

fn format_display(data: &SliderData, value: f64) -> String {
    if let Some(text) = &data.badge_override {
        return text.clone();
    }
    if let Some(labels) = &data.labels {
        let idx = value.round().max(0.0) as usize;
        labels.get(idx).cloned().unwrap_or_default()
    } else {
        (data.format)(value)
    }
}

fn update_value_label(data: &Rc<RefCell<SliderData>>, label: &Label) {
    let text = {
        let d = data.borrow();
        format_display(&d, d.value)
    };
    label.set_label(&text);
}

fn set_value_impl(
    data: &Rc<RefCell<SliderData>>,
    callbacks: &SliderCallbacks,
    value_label: &Label,
    area: &DrawingArea,
    raw: f64,
) -> bool {
    let (changed, value) = {
        let mut d = data.borrow_mut();
        let snapped = snap_value(&d, raw);
        if (snapped - d.value).abs() > 1e-6 {
            d.value = snapped;
            (true, snapped)
        } else {
            (false, d.value)
        }
    };
    if changed {
        update_value_label(data, value_label);
        area.queue_draw();
        let cbs = callbacks.borrow();
        for cb in cbs.iter() {
            cb(value);
        }
    }
    changed
}

fn apply_pointer_x(
    data: &Rc<RefCell<SliderData>>,
    callbacks: &SliderCallbacks,
    value_label: &Label,
    area: &DrawingArea,
    x: f64,
) {
    let width = area.width().max(1) as f64;
    let pad = 11.0;
    let x0 = pad;
    let x1 = (width - pad).max(x0 + 1.0);
    let frac = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
    let (min, max) = {
        let d = data.borrow();
        (d.min, d.max)
    };
    let raw = min + frac * (max - min);
    set_value_impl(data, callbacks, value_label, area, raw);
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
    cr.close_path();
}

fn draw_slider(cr: &cairo::Context, width: i32, height: i32, data: &SliderData) {
    let w = width as f64;
    let h = height as f64;
    if w < 2.0 || h < 2.0 {
        return;
    }
    let (r, g, b) = crate::config::parse_hex_rgb(&crate::config::load_theme());
    let rf = r as f64 / 255.0;
    let gf = g as f64 / 255.0;
    let bf = b as f64 / 255.0;

    let pad = 11.0;
    let x0 = pad;
    let x1 = (w - pad).max(x0 + 1.0);
    let span = (x1 - x0).max(1.0);
    let cy = h / 2.0;
    let track_h = 6.0;
    let knob_r = 7.0;
    let frac = ((data.value - data.min) / (data.max - data.min).max(1e-9)).clamp(0.0, 1.0);
    let knob_x = x0 + frac * span;
    let alpha = if data.enabled { 1.0 } else { 0.45 };

    rounded_rect(cr, x0, cy - track_h / 2.0, span, track_h, track_h / 2.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.12 * alpha);
    let _ = cr.fill();

    // Fill extends all the way to the knob's right edge (fixes the classic GTK
    // highlight stopping at the knob center/left edge).
    let fill_end = (knob_x + knob_r).min(x1);
    let fill_w = (fill_end - x0).max(track_h).min(span);
    rounded_rect(cr, x0, cy - track_h / 2.0, fill_w, track_h, track_h / 2.0);
    if data.enabled {
        cr.set_source_rgba(rf, gf, bf, 0.95);
    } else {
        cr.set_source_rgba(rf, gf, bf, 0.4);
    }
    let _ = cr.fill();

    if let Some(labels) = &data.labels {
        let n = labels.len();
        if n > 1 {
            for i in 0..n {
                let tx = x0 + span * (i as f64 / (n - 1) as f64);
                let active = (i as f64 - data.value).abs() < 0.5;
                let tick_r = if active { 2.4 } else { 1.4 };
                cr.arc(tx, cy, tick_r, 0.0, TAU);
                if active {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95 * alpha);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.35 * alpha);
                }
                let _ = cr.fill();
            }
        }
    }

    if data.enabled && (data.hover || data.dragging) {
        cr.arc(knob_x, cy, knob_r + 5.0, 0.0, TAU);
        cr.set_source_rgba(rf, gf, bf, 0.22);
        let _ = cr.fill();
    }

    cr.arc(knob_x, cy, knob_r, 0.0, TAU);
    cr.set_source_rgba(1.0, 1.0, 1.0, if data.enabled { 1.0 } else { 0.62 });
    let _ = cr.fill_preserve();
    cr.set_source_rgba(rf, gf, bf, if data.enabled { 1.0 } else { 0.42 });
    cr.set_line_width(2.0);
    let _ = cr.stroke();
}

type ToggleCallbacks = Rc<RefCell<Vec<Rc<dyn Fn(bool)>>>>;

#[derive(Clone)]
pub struct ToggleTile {
    root: GtkBox,
    switch: Switch,
    callbacks: ToggleCallbacks,
    enabled: Rc<Cell<bool>>,
}

impl ToggleTile {
    pub fn new(title: &str, initial: bool) -> Self {
        let root = GtkBox::new(Orientation::Vertical, 1);
        root.add_css_class("axiom-control-tile");
        root.set_hexpand(true);

        let header = GtkBox::new(Orientation::Horizontal, 6);
        let title_lbl = Label::builder()
            .label(title)
            .css_classes(["axiom-control-title"])
            .halign(Align::Start)
            .hexpand(true)
            .build();
        let value_label = Label::builder()
            .label(if initial { "On" } else { "Off" })
            .css_classes(["axiom-value-badge"])
            .halign(Align::End)
            .build();
        header.append(&title_lbl);
        header.append(&value_label);

        let switch = Switch::new();
        switch.set_active(initial);
        switch.set_valign(Align::Center);
        switch.set_halign(Align::Start);
        switch.set_vexpand(true);
        switch.set_margin_top(2);
        switch.set_margin_bottom(2);

        root.append(&header);
        root.append(&switch);

        let callbacks: ToggleCallbacks = Rc::new(RefCell::new(Vec::new()));
        let enabled = Rc::new(Cell::new(true));

        let vl = value_label.clone();
        let cbs = callbacks.clone();
        let en = enabled.clone();
        switch.connect_active_notify(move |sw| {
            let active = sw.is_active();
            vl.set_label(if active { "On" } else { "Off" });
            if en.get() {
                let cbs = cbs.borrow();
                for cb in cbs.iter() {
                    cb(active);
                }
            }
        });

        Self {
            root,
            switch,
            callbacks,
            enabled,
        }
    }

    pub fn root(&self) -> &GtkBox {
        &self.root
    }

    pub fn is_active(&self) -> bool {
        self.switch.is_active()
    }

    pub fn set_active(&self, active: bool) {
        self.switch.set_active(active);
    }

    pub fn connect_changed<F: Fn(bool) + 'static>(&self, callback: F) {
        self.callbacks.borrow_mut().push(Rc::new(callback));
    }

    pub fn set_enabled(&self, enabled: bool, tooltip: Option<&str>) {
        self.enabled.set(enabled);
        self.switch.set_sensitive(enabled);
        self.root.set_opacity(if enabled { 1.0 } else { 0.55 });
        match tooltip {
            Some(text) if !text.is_empty() => self.root.set_tooltip_text(Some(text)),
            _ => {
                if enabled {
                    self.root.set_tooltip_text(None);
                }
            }
        }
    }

    pub fn set_tooltip(&self, text: &str) {
        self.root.set_tooltip_text(Some(text));
    }
}
