use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Entry, Label, Orientation, Overlay, PolicyType,
    Revealer, RevealerTransitionType, Scale, ScrolledWindow, Stack, StackTransitionType,
    StringList, Switch, Window,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::backend::{BackendManager, CustomConfig, GpuMode};
use crate::config::{self, SavedPreset};

fn col_card(title: &str) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 4);
    card.add_css_class("custom-col-card");
    card.set_hexpand(true);
    let lbl = Label::builder()
        .label(title.to_uppercase())
        .css_classes(["cpu-brand"])
        .halign(Align::Start)
        .build();
    card.append(&lbl);
    card
}

fn compact_row(title: &str, widget: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let t = Label::builder()
        .label(title)
        .css_classes(["custom-row-title"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    row.append(&t);
    row.append(widget);
    row
}

/// Always-visible collapsible & scrollable 2-column Custom Setup panel.
/// Expands cleanly into extra vertical space when open, and collapses on
/// half-height split-screen windows.
pub fn build_inline_panel<F>(is_custom_active: bool, on_apply: F) -> (GtkBox, Label)
where
    F: Fn() + 'static,
{
    let (caps, initial) = match BackendManager::global().lock() {
        Ok(m) => (m.hardware().probe(), m.custom_config()),
        Err(_) => {
            return (GtkBox::new(Orientation::Vertical, 0), Label::new(None));
        }
    };

    let panel = GtkBox::new(Orientation::Vertical, 6);
    panel.add_css_class("custom-inline-panel");
    if is_custom_active {
        panel.add_css_class("custom-inline-panel-active");
    }
    panel.set_hexpand(true);
    panel.set_vexpand(true);

    let header = GtkBox::new(Orientation::Horizontal, 10);
    header.set_valign(Align::Center);
    let title = Label::builder()
        .label("CUSTOM SETUP")
        .css_classes(["cpu-brand"])
        .halign(Align::Start)
        .valign(Align::Center)
        .build();
    let active_badge = Label::builder()
        .label("● ACTIVE")
        .css_classes(["custom-active-badge"])
        .halign(Align::Start)
        .valign(Align::Center)
        .visible(is_custom_active)
        .build();
    let hw_info = Label::builder()
        .label("Advanced — use presets above if unsure")
        .css_classes(["auth-sub"])
        .halign(Align::End)
        .valign(Align::Center)
        .hexpand(true)
        .build();

    let collapse_btn = Button::builder()
        .label("▾")
        .tooltip_text("Collapse / Expand Custom Setup")
        .css_classes(["custom-collapse-btn"])
        .valign(Align::Center)
        .focusable(false)
        .build();

    header.append(&title);
    header.append(&active_badge);
    header.append(&hw_info);
    header.append(&collapse_btn);
    panel.append(&header);

    let body_revealer = Revealer::builder()
        .transition_type(RevealerTransitionType::SlideDown)
        .transition_duration(200)
        .reveal_child(true)
        .vexpand(true)
        .build();

    let body = GtkBox::new(Orientation::Vertical, 0);
    body.set_vexpand(true);

    // ---- 2-Column Scrollable Grid ----
    let cols = GtkBox::new(Orientation::Horizontal, 10);
    cols.set_homogeneous(true);
    // Reserve space at the bottom so the last control scrolls cleanly above the floating buttons.
    cols.set_margin_bottom(52);

    // Left column: CPU, Power & Safety
    let left_col = col_card("CPU, Power & Safety");

    let mut gov_items = vec!["(Keep)"];
    for g in &caps.available_governors {
        gov_items.push(g.as_str());
    }
    let gov_dd = DropDown::new(Some(StringList::new(&gov_items)), gtk4::Expression::NONE);
    if let Some(ref g) = initial.governor {
        if let Some(pos) = caps.available_governors.iter().position(|x| x == g) {
            gov_dd.set_selected((pos + 1) as u32);
        }
    }
    left_col.append(&compact_row("Governor", &gov_dd));

    let mut epp_items = vec!["(Keep)"];
    for e in &caps.available_epp {
        epp_items.push(e.as_str());
    }
    let epp_dd = DropDown::new(Some(StringList::new(&epp_items)), gtk4::Expression::NONE);
    if let Some(ref e) = initial.epp {
        if let Some(pos) = caps.available_epp.iter().position(|x| x == e) {
            epp_dd.set_selected((pos + 1) as u32);
        }
    }
    if caps.available_epp.is_empty() {
        epp_dd.set_sensitive(false);
    }
    left_col.append(&compact_row("EPP", &epp_dd));

    let freq_scale = Scale::with_range(Orientation::Horizontal, 35.0, 100.0, 5.0);
    freq_scale.set_width_request(135);
    freq_scale.set_draw_value(true);
    freq_scale.set_value(initial.max_freq_pct as f64);
    left_col.append(&compact_row("Max Freq (%)", &freq_scale));

    let min_freq_scale = Scale::with_range(Orientation::Horizontal, 10.0, 100.0, 5.0);
    min_freq_scale.set_width_request(135);
    min_freq_scale.set_draw_value(true);
    min_freq_scale.set_value(initial.min_freq_pct as f64);
    left_col.append(&compact_row("Min Freq Floor (%)", &min_freq_scale));

    let turbo_sw = Switch::new();
    turbo_sw.set_active(initial.turbo_enabled);
    turbo_sw.set_valign(Align::Center);
    left_col.append(&compact_row("Turbo / Boost", &turbo_sw));

    let cores_min = caps.cpu_count.min(2) as f64;
    let cores_max = caps.cpu_count.max(1) as f64;
    let initial_cores = if initial.max_online_cores == 0 {
        caps.cpu_count
    } else {
        initial
            .max_online_cores
            .clamp(caps.cpu_count.min(2), caps.cpu_count.max(1))
    };
    let cores_scale = Scale::with_range(Orientation::Horizontal, cores_min, cores_max, 1.0);
    cores_scale.set_width_request(135);
    cores_scale.set_draw_value(true);
    cores_scale.set_value(initial_cores as f64);
    left_col.append(&compact_row(
        &format!("Cores Enabled (of {})", caps.cpu_count),
        &cores_scale,
    ));

    let uv_scale = Scale::with_range(Orientation::Horizontal, -50.0, 0.0, 5.0);
    uv_scale.set_width_request(135);
    uv_scale.set_draw_value(true);
    uv_scale.set_value(initial.undervolt_mv as f64);
    left_col.append(&compact_row("Undervolt (mV)", &uv_scale));

    // Intel RAPL PL1 (W)
    let rapl_max = caps.rapl_pl1_max_w.unwrap_or(65).max(10) as f64;
    let rapl_scale = Scale::with_range(Orientation::Horizontal, 5.0, rapl_max, 5.0);
    rapl_scale.set_width_request(135);
    rapl_scale.set_draw_value(true);
    rapl_scale.set_value(initial.rapl_pl1_w.map(|v| v as f64).unwrap_or(rapl_max));
    rapl_scale.set_sensitive(caps.has_rapl_pl1);
    left_col.append(&compact_row("CPU PL1 Limit (W)", &rapl_scale));

    // Intel EPB (0..15)
    let epb_scale = Scale::with_range(Orientation::Horizontal, 0.0, 15.0, 1.0);
    epb_scale.set_width_request(135);
    epb_scale.set_draw_value(true);
    epb_scale.set_value(initial.intel_epb.unwrap_or(6) as f64);
    epb_scale.set_sensitive(caps.has_intel_epb);
    left_col.append(&compact_row("Intel EPB (0–15)", &epb_scale));

    // Right column: GPU, Battery, Buses & Kernel
    let right_col = col_card("GPU, Battery, Buses & I/O");

    let gpu_dd = DropDown::new(
        Some(StringList::new(&["Low Power", "Balanced", "High Perf"])),
        gtk4::Expression::NONE,
    );
    gpu_dd.set_selected(match initial.gpu_mode {
        GpuMode::LowPower => 0,
        GpuMode::Balanced => 1,
        GpuMode::HighPerformance => 2,
    });
    right_col.append(&compact_row("GPU Target", &gpu_dd));

    // NVIDIA Power Limit (W)
    let nv_min = caps.nvidia_min_w.unwrap_or(15) as f64;
    let nv_max = caps.nvidia_max_w.unwrap_or(50).max(caps.nvidia_min_w.unwrap_or(15)) as f64;
    let nv_scale = Scale::with_range(Orientation::Horizontal, nv_min, nv_max.max(nv_min + 1.0), 1.0);
    nv_scale.set_width_request(135);
    nv_scale.set_draw_value(true);
    nv_scale.set_value(initial.nvidia_pl_w.map(|v| v as f64).unwrap_or(nv_max));
    nv_scale.set_sensitive(caps.nvidia_min_w.is_some() && caps.nvidia_max_w.is_some());
    right_col.append(&compact_row("NVIDIA Limit (W)", &nv_scale));

    // Battery Charge Limit (%)
    let bat_dd = DropDown::new(
        Some(StringList::new(&["(Default)", "60%", "80%", "100%"])),
        gtk4::Expression::NONE,
    );
    bat_dd.set_selected(match initial.battery_charge_limit_pct {
        Some(60) => 1,
        Some(80) => 2,
        Some(100) => 3,
        _ => 0,
    });
    bat_dd.set_sensitive(caps.has_charge_limit);
    right_col.append(&compact_row("Battery Charge Limit", &bat_dd));

    let mut aspm_items = vec!["(Keep)"];
    for p in &caps.available_aspm_policies {
        aspm_items.push(p.as_str());
    }
    let aspm_dd = DropDown::new(Some(StringList::new(&aspm_items)), gtk4::Expression::NONE);
    if let Some(ref p) = initial.aspm_policy {
        if let Some(pos) = caps.available_aspm_policies.iter().position(|x| x == p) {
            aspm_dd.set_selected((pos + 1) as u32);
        }
    }
    right_col.append(&compact_row("PCIe ASPM", &aspm_dd));

    let sata_vals = ["min_power", "med_power_with_dipm", "max_performance"];
    let sata_dd = DropDown::new(Some(StringList::new(&sata_vals)), gtk4::Expression::NONE);
    let sata_idx = sata_vals
        .iter()
        .position(|&s| s == initial.sata_alpm.as_str())
        .unwrap_or(1);
    sata_dd.set_selected(sata_idx as u32);
    right_col.append(&compact_row("SATA ALPM", &sata_dd));

    // Disk I/O Scheduler
    let mut sched_items = vec!["(Keep)"];
    for s in &caps.available_io_schedulers {
        sched_items.push(s.as_str());
    }
    let sched_dd = DropDown::new(Some(StringList::new(&sched_items)), gtk4::Expression::NONE);
    if let Some(ref s) = initial.io_scheduler {
        if let Some(pos) = caps.available_io_schedulers.iter().position(|x| x == s) {
            sched_dd.set_selected((pos + 1) as u32);
        }
    }
    sched_dd.set_sensitive(!caps.available_io_schedulers.is_empty());
    right_col.append(&compact_row("Disk I/O Scheduler", &sched_dd));

    let usb_sw = Switch::new();
    usb_sw.set_active(initial.usb_autosuspend);
    usb_sw.set_valign(Align::Center);
    right_col.append(&compact_row("USB Save (No HID)", &usb_sw));

    let audio_sw = Switch::new();
    audio_sw.set_active(initial.audio_power_save);
    audio_sw.set_valign(Align::Center);
    right_col.append(&compact_row("Audio Save", &audio_sw));

    let wifi_sw = Switch::new();
    wifi_sw.set_active(initial.wifi_power_save);
    wifi_sw.set_valign(Align::Center);
    right_col.append(&compact_row("Wi-Fi Save", &wifi_sw));

    let wb_scale = Scale::with_range(Orientation::Horizontal, 500.0, 6000.0, 500.0);
    wb_scale.set_width_request(135);
    wb_scale.set_draw_value(true);
    wb_scale.set_value(initial.dirty_writeback_cs as f64);
    right_col.append(&compact_row("Writeback (cs)", &wb_scale));

    let swap_scale = Scale::with_range(Orientation::Horizontal, 10.0, 100.0, 10.0);
    swap_scale.set_width_request(135);
    swap_scale.set_draw_value(true);
    swap_scale.set_value(initial.swappiness as f64);
    right_col.append(&compact_row("VM Swappiness", &swap_scale));

    let nmi_sw = Switch::new();
    nmi_sw.set_active(initial.nmi_watchdog);
    nmi_sw.set_valign(Align::Center);
    right_col.append(&compact_row("NMI Watchdog", &nmi_sw));

    cols.append(&left_col);
    cols.append(&right_col);

    // Scrollable 2-col area with hidden scrollbar, soft bottom fade, and floating action buttons.
    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .min_content_height(155)
        .propagate_natural_height(true)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&cols)
        .build();

    let overlay = Overlay::new();
    overlay.set_vexpand(true);
    overlay.set_child(Some(&scroll));
    let fade = GtkBox::new(Orientation::Vertical, 0);
    fade.add_css_class("scroll-fade-bottom");
    fade.set_height_request(44);
    fade.set_valign(Align::End);
    fade.set_can_target(false);
    overlay.add_overlay(&fade);
    body.append(&overlay);

    // ---- Floating Overlay Actions (Presets + Reset + Apply) ----
    let footer = GtkBox::new(Orientation::Horizontal, 8);
    footer.set_halign(Align::Fill);
    footer.set_valign(Align::End);
    footer.set_hexpand(true);
    footer.set_margin_start(8);
    footer.set_margin_end(8);
    footer.set_margin_bottom(6);

    let presets_state: Rc<RefCell<Vec<SavedPreset>>> =
        Rc::new(RefCell::new(config::load_presets()));

    let build_preset_model = |list: &[SavedPreset]| -> StringList {
        let mut names = vec!["Presets...".to_string()];
        for p in list {
            names.push(p.name.clone());
        }
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        StringList::new(&refs)
    };

    let preset_dd = DropDown::new(
        Some(build_preset_model(&presets_state.borrow())),
        gtk4::Expression::NONE,
    );
    preset_dd.set_tooltip_text(Some("Load a saved Custom Setup preset"));

    let save_preset_btn = Button::with_label("Save");
    save_preset_btn.add_css_class("git-btn");
    save_preset_btn.set_tooltip_text(Some("Save current Custom Setup as a named preset"));

    let del_preset_btn = Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text("Delete selected preset")
        .css_classes(["git-btn", "icon-btn-compact"])
        .build();

    let preset_action_stack = Stack::builder()
        .transition_type(StackTransitionType::Crossfade)
        .transition_duration(180)
        .build();
    preset_action_stack.add_named(&save_preset_btn, Some("save"));
    preset_action_stack.add_named(&del_preset_btn, Some("delete"));
    preset_action_stack.set_visible_child_name("save");

    let suppress_preset_reset = Rc::new(Cell::new(false));

    let footer_spacer = GtkBox::new(Orientation::Horizontal, 0);
    footer_spacer.set_hexpand(true);

    let reset_btn = Button::with_label("Reset Defaults");
    reset_btn.add_css_class("git-btn");
    reset_btn.connect_clicked(clone!(
        @strong suppress_preset_reset,
        @weak gov_dd, @weak epp_dd, @weak freq_scale, @weak min_freq_scale, @weak turbo_sw,
        @weak cores_scale, @weak uv_scale, @weak rapl_scale, @weak epb_scale, @weak gpu_dd,
        @weak nv_scale, @weak bat_dd, @weak aspm_dd, @weak sata_dd, @weak sched_dd,
        @weak usb_sw, @weak audio_sw, @weak wifi_sw, @weak wb_scale, @weak swap_scale,
        @weak nmi_sw, @weak preset_dd => move |_| {
            suppress_preset_reset.set(true);
            preset_dd.set_selected(0);
            gov_dd.set_selected(0);
            epp_dd.set_selected(0);
            freq_scale.set_value(100.0);
            min_freq_scale.set_value(20.0);
            turbo_sw.set_active(true);
            cores_scale.set_value(cores_max);
            uv_scale.set_value(0.0);
            rapl_scale.set_value(rapl_max);
            epb_scale.set_value(6.0);
            gpu_dd.set_selected(1);
            nv_scale.set_value(nv_max);
            bat_dd.set_selected(0);
            aspm_dd.set_selected(0);
            sata_dd.set_selected(1);
            sched_dd.set_selected(0);
            usb_sw.set_active(false);
            audio_sw.set_active(true);
            wifi_sw.set_active(false);
            wb_scale.set_value(1500.0);
            swap_scale.set_value(60.0);
            nmi_sw.set_active(true);
            suppress_preset_reset.set(false);
        }
    ));

    let apply_btn = Button::with_label("Apply");
    apply_btn.add_css_class("boost-btn-style");

    let govs_owned = caps.available_governors.clone();
    let epps_owned = caps.available_epp.clone();
    let aspms_owned = caps.available_aspm_policies.clone();
    let scheds_owned = caps.available_io_schedulers.clone();
    let has_rapl = caps.has_rapl_pl1;
    let has_epb = caps.has_intel_epb;
    let has_nv = caps.nvidia_min_w.is_some() && caps.nvidia_max_w.is_some();
    let has_bat_lim = caps.has_charge_limit;
    let cpu_count = caps.cpu_count;

    let read_cfg = Rc::new(clone!(
        @weak gov_dd, @weak epp_dd, @weak freq_scale, @weak min_freq_scale, @weak turbo_sw,
        @weak cores_scale, @weak uv_scale, @weak rapl_scale, @weak epb_scale, @weak gpu_dd,
        @weak nv_scale, @weak bat_dd, @weak aspm_dd, @weak sata_dd, @weak sched_dd,
        @weak usb_sw, @weak audio_sw, @weak wifi_sw, @weak wb_scale, @weak swap_scale,
        @weak nmi_sw,
        @strong govs_owned, @strong epps_owned, @strong aspms_owned, @strong scheds_owned =>
        @default-return CustomConfig::default(),
        move || {
            let governor = match gov_dd.selected() {
                0 => None,
                i => govs_owned.get((i - 1) as usize).cloned(),
            };
            let epp = match epp_dd.selected() {
                0 => None,
                i => epps_owned.get((i - 1) as usize).cloned(),
            };
            let aspm_policy = match aspm_dd.selected() {
                0 => None,
                i => aspms_owned.get((i - 1) as usize).cloned(),
            };
            let io_scheduler = match sched_dd.selected() {
                0 => None,
                i => scheds_owned.get((i - 1) as usize).cloned(),
            };
            let gpu_mode = match gpu_dd.selected() {
                0 => GpuMode::LowPower,
                2 => GpuMode::HighPerformance,
                _ => GpuMode::Balanced,
            };
            let sata_alpm = sata_vals
                .get(sata_dd.selected() as usize)
                .copied()
                .unwrap_or("med_power_with_dipm")
                .to_string();
            let battery_charge_limit_pct = if has_bat_lim {
                match bat_dd.selected() {
                    1 => Some(60),
                    2 => Some(80),
                    3 => Some(100),
                    _ => None,
                }
            } else {
                None
            };

            let selected_cores = cores_scale.value().round() as usize;
            let max_online_cores = if selected_cores >= cpu_count {
                0
            } else {
                selected_cores
            };

            CustomConfig {
                governor,
                epp,
                max_freq_pct: freq_scale.value().round() as u8,
                min_freq_pct: min_freq_scale.value().round() as u8,
                turbo_enabled: turbo_sw.is_active(),
                max_online_cores,
                undervolt_mv: uv_scale.value().round() as i32,
                gpu_mode,
                aspm_policy,
                sata_alpm,
                usb_autosuspend: usb_sw.is_active(),
                audio_power_save: audio_sw.is_active(),
                wifi_power_save: wifi_sw.is_active(),
                dirty_writeback_cs: wb_scale.value().round() as u32,
                nmi_watchdog: nmi_sw.is_active(),
                swappiness: swap_scale.value().round() as u8,
                rapl_pl1_w: has_rapl.then(|| rapl_scale.value().round() as u32),
                nvidia_pl_w: has_nv.then(|| nv_scale.value().round() as u32),
                battery_charge_limit_pct,
                intel_epb: has_epb.then(|| epb_scale.value().round() as u8),
                io_scheduler,
            }
            .clamped(cpu_count)
        }
    ));

    // Selecting a saved preset loads all its fields into the UI widgets.
    preset_dd.connect_selected_notify(clone!(
        @strong presets_state,
        @strong suppress_preset_reset,
        @weak preset_action_stack,
        @weak gov_dd, @weak epp_dd, @weak freq_scale, @weak min_freq_scale, @weak turbo_sw,
        @weak cores_scale, @weak uv_scale, @weak rapl_scale, @weak epb_scale, @weak gpu_dd,
        @weak nv_scale, @weak bat_dd, @weak aspm_dd, @weak sata_dd, @weak sched_dd,
        @weak usb_sw, @weak audio_sw, @weak wifi_sw, @weak wb_scale, @weak swap_scale,
        @weak nmi_sw,
        @strong govs_owned, @strong epps_owned, @strong aspms_owned, @strong scheds_owned =>
        move |dd| {
            let sel = dd.selected();
            preset_action_stack.set_visible_child_name(if sel > 0 { "delete" } else { "save" });
            if sel == 0 {
                return;
            }
            let list = presets_state.borrow();
            let Some(preset) = list.get((sel - 1) as usize) else {
                return;
            };
            let cfg = &preset.config;

            suppress_preset_reset.set(true);
            gov_dd.set_selected(
                cfg.governor
                    .as_ref()
                    .and_then(|g| govs_owned.iter().position(|x| x == g))
                    .map(|p| (p + 1) as u32)
                    .unwrap_or(0),
            );
            epp_dd.set_selected(
                cfg.epp
                    .as_ref()
                    .and_then(|e| epps_owned.iter().position(|x| x == e))
                    .map(|p| (p + 1) as u32)
                    .unwrap_or(0),
            );
            freq_scale.set_value(cfg.max_freq_pct as f64);
            min_freq_scale.set_value(cfg.min_freq_pct as f64);
            turbo_sw.set_active(cfg.turbo_enabled);
            let target_cores = if cfg.max_online_cores == 0 {
                cpu_count
            } else {
                cfg.max_online_cores.clamp(cpu_count.min(2), cpu_count.max(1))
            };
            cores_scale.set_value(target_cores as f64);
            uv_scale.set_value(cfg.undervolt_mv as f64);
            rapl_scale.set_value(cfg.rapl_pl1_w.map(|v| v as f64).unwrap_or(rapl_max));
            epb_scale.set_value(cfg.intel_epb.unwrap_or(6) as f64);
            gpu_dd.set_selected(match cfg.gpu_mode {
                GpuMode::LowPower => 0,
                GpuMode::Balanced => 1,
                GpuMode::HighPerformance => 2,
            });
            nv_scale.set_value(cfg.nvidia_pl_w.map(|v| v as f64).unwrap_or(nv_max));
            bat_dd.set_selected(match cfg.battery_charge_limit_pct {
                Some(60) => 1,
                Some(80) => 2,
                Some(100) => 3,
                _ => 0,
            });
            aspm_dd.set_selected(
                cfg.aspm_policy
                    .as_ref()
                    .and_then(|p| aspms_owned.iter().position(|x| x == p))
                    .map(|p| (p + 1) as u32)
                    .unwrap_or(0),
            );
            sata_dd.set_selected(
                sata_vals
                    .iter()
                    .position(|&s| s == cfg.sata_alpm.as_str())
                    .unwrap_or(1) as u32,
            );
            sched_dd.set_selected(
                cfg.io_scheduler
                    .as_ref()
                    .and_then(|s| scheds_owned.iter().position(|x| x == s))
                    .map(|p| (p + 1) as u32)
                    .unwrap_or(0),
            );
            usb_sw.set_active(cfg.usb_autosuspend);
            audio_sw.set_active(cfg.audio_power_save);
            wifi_sw.set_active(cfg.wifi_power_save);
            wb_scale.set_value(cfg.dirty_writeback_cs as f64);
            swap_scale.set_value(cfg.swappiness as f64);
            nmi_sw.set_active(cfg.nmi_watchdog);
            suppress_preset_reset.set(false);
        }
    ));

    // Auto-clear selected preset back to "Presets..." whenever the user manually edits any control.
    let mark_dirty = {
        let sup = suppress_preset_reset.clone();
        let dd_w = preset_dd.downgrade();
        Rc::new(move || {
            if !sup.get() {
                if let Some(dd) = dd_w.upgrade() {
                    if dd.selected() != 0 {
                        dd.set_selected(0);
                    }
                }
            }
        })
    };
    for dd in [&gov_dd, &epp_dd, &gpu_dd, &bat_dd, &aspm_dd, &sata_dd, &sched_dd] {
        let md = mark_dirty.clone();
        dd.connect_selected_notify(move |_| md());
    }
    for sc in [
        &freq_scale,
        &min_freq_scale,
        &cores_scale,
        &uv_scale,
        &rapl_scale,
        &epb_scale,
        &nv_scale,
        &wb_scale,
        &swap_scale,
    ] {
        let md = mark_dirty.clone();
        sc.connect_value_changed(move |_| md());
    }
    for sw in [&turbo_sw, &usb_sw, &audio_sw, &wifi_sw, &nmi_sw] {
        let md = mark_dirty.clone();
        sw.connect_active_notify(move |_| md());
    }

    // Save current settings as a named preset.
    save_preset_btn.connect_clicked(clone!(
        @strong read_cfg, @strong presets_state, @weak preset_dd => move |btn| {
            let cfg = read_cfg();
            let dialog = Window::builder()
                .title("Save Preset")
                .modal(true)
                .default_width(340)
                .default_height(150)
                .resizable(false)
                .build();
            dialog.add_css_class("auth-win");
            if let Some(root) = btn.root().and_then(|r| r.downcast::<Window>().ok()) {
                dialog.set_transient_for(Some(&root));
            }

            let vbox = GtkBox::new(Orientation::Vertical, 12);
            vbox.set_margin_top(20);
            vbox.set_margin_bottom(20);
            vbox.set_margin_start(20);
            vbox.set_margin_end(20);

            vbox.append(
                &Label::builder()
                    .label("Save Custom Preset")
                    .css_classes(["auth-title"])
                    .halign(Align::Center)
                    .build(),
            );
            let entry = Entry::builder()
                .placeholder_text("Preset name (e.g. Gaming, Travel)")
                .css_classes(["auth-entry"])
                .build();

            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.set_halign(Align::End);
            let cancel = Button::with_label("Cancel");
            cancel.add_css_class("git-btn");
            cancel.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));
            let ok = Button::with_label("Save");
            ok.add_css_class("boost-btn-style");

            let do_save = clone!(
                @weak dialog, @weak entry, @weak preset_dd, @strong presets_state, @strong cfg =>
                move || {
                    let name = entry.text().trim().to_string();
                    if name.is_empty() {
                        return;
                    }
                    let updated = config::upsert_preset(&name, cfg.clone());
                    let idx = updated
                        .iter()
                        .position(|p| p.name.eq_ignore_ascii_case(&name))
                        .map(|i| (i + 1) as u32)
                        .unwrap_or(0);
                    *presets_state.borrow_mut() = updated;
                    let mut names = vec!["Presets...".to_string()];
                    for p in presets_state.borrow().iter() {
                        names.push(p.name.clone());
                    }
                    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
                    preset_dd.set_model(Some(&StringList::new(&refs)));
                    preset_dd.set_selected(idx);
                    dialog.close();
                }
            );

            let do_save_enter = do_save.clone();
            entry.connect_activate(move |_| do_save_enter());
            ok.connect_clicked(move |_| do_save());

            row.append(&cancel);
            row.append(&ok);
            vbox.append(&entry);
            vbox.append(&row);
            dialog.set_child(Some(&vbox));
            dialog.present();
            entry.grab_focus();
        }
    ));

    // Delete currently selected preset.
    del_preset_btn.connect_clicked(clone!(
        @strong presets_state, @weak preset_dd => move |_| {
            let sel = preset_dd.selected();
            if sel == 0 {
                return;
            }
            let target_name = presets_state
                .borrow()
                .get((sel - 1) as usize)
                .map(|p| p.name.clone());
            if let Some(name) = target_name {
                let updated = config::delete_preset(&name);
                *presets_state.borrow_mut() = updated;
                let mut names = vec!["Presets...".to_string()];
                for p in presets_state.borrow().iter() {
                    names.push(p.name.clone());
                }
                let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
                preset_dd.set_model(Some(&StringList::new(&refs)));
                preset_dd.set_selected(0);
            }
        }
    ));

    apply_btn.connect_clicked(move |_| {
        let cfg = read_cfg();
        if let Ok(mut mgr) = BackendManager::global().lock() {
            mgr.set_custom_config(cfg);
        }
        on_apply();
    });

    footer.append(&preset_dd);
    footer.append(&preset_action_stack);
    footer.append(&footer_spacer);
    footer.append(&reset_btn);
    footer.append(&apply_btn);
    overlay.add_overlay(&footer);

    body_revealer.set_child(Some(&body));
    panel.append(&body_revealer);

    collapse_btn.connect_clicked(clone!(@weak panel, @weak body_revealer, @weak collapse_btn => move |_| {
        let next = !body_revealer.reveals_child();
        body_revealer.set_reveal_child(next);
        panel.set_vexpand(next);
        collapse_btn.set_label(if next { "▾" } else { "▸" });
    }));

    (panel, active_badge)
}
