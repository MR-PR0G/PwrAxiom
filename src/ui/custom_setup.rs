use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Label, Orientation, Scale, StringList, Switch,
};

use crate::backend::{BackendManager, CustomConfig, GpuMode};

fn col_card(title: &str) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 5);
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

/// Builds the always-visible, compact 2-column Custom Setup panel embedded directly
/// beneath the 4 profile buttons (no popup required to tune settings).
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

    let panel = GtkBox::new(Orientation::Vertical, 12);
    panel.add_css_class("custom-inline-panel");
    if is_custom_active {
        panel.add_css_class("custom-inline-panel-active");
    }
    panel.set_hexpand(true);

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
        .label(format!(
            "{}  •  {} cores",
            caps.scaling_driver.as_deref().unwrap_or("generic"),
            caps.cpu_count
        ))
        .css_classes(["auth-sub"])
        .halign(Align::End)
        .valign(Align::Center)
        .hexpand(true)
        .build();
    header.append(&title);
    header.append(&active_badge);
    header.append(&hw_info);
    panel.append(&header);

    // ---- 2-Column Grid ----
    let cols = GtkBox::new(Orientation::Horizontal, 12);
    cols.set_homogeneous(true);

    // Left column: CPU & Safety
    let left_col = col_card("CPU & Safety");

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
    freq_scale.set_width_request(145);
    freq_scale.set_draw_value(true);
    freq_scale.set_value(initial.max_freq_pct as f64);
    left_col.append(&compact_row("Max Freq (%)", &freq_scale));

    let turbo_sw = Switch::new();
    turbo_sw.set_active(initial.turbo_enabled);
    turbo_sw.set_valign(Align::Center);
    left_col.append(&compact_row("Turbo / Boost", &turbo_sw));

    let cores_scale = Scale::with_range(Orientation::Horizontal, 0.0, caps.cpu_count as f64, 1.0);
    cores_scale.set_width_request(145);
    cores_scale.set_draw_value(true);
    cores_scale.set_value(initial.max_online_cores as f64);
    cores_scale.set_tooltip_text(Some(
        "0 keeps all cores online (recommended — idle cores enter deep C-states automatically). Non-zero drains idle cores safely before parking.",
    ));
    left_col.append(&compact_row("Active Cores (0=All)", &cores_scale));

    let uv_scale = Scale::with_range(Orientation::Horizontal, -50.0, 0.0, 5.0);
    uv_scale.set_width_request(145);
    uv_scale.set_draw_value(true);
    uv_scale.set_value(initial.undervolt_mv as f64);
    left_col.append(&compact_row("Undervolt (mV)", &uv_scale));

    // Right column: Graphics, Buses & Kernel
    let right_col = col_card("GPU, Buses & Kernel");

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
    wb_scale.set_width_request(145);
    wb_scale.set_draw_value(true);
    wb_scale.set_value(initial.dirty_writeback_cs as f64);
    right_col.append(&compact_row("Writeback (cs)", &wb_scale));

    let nmi_sw = Switch::new();
    nmi_sw.set_active(initial.nmi_watchdog);
    nmi_sw.set_valign(Align::Center);
    right_col.append(&compact_row("NMI Watchdog", &nmi_sw));

    cols.append(&left_col);
    cols.append(&right_col);
    panel.append(&cols);

    // ---- Footer Actions (Quick Presets + Reset + Apply) ----
    let footer = GtkBox::new(Orientation::Horizontal, 8);

    let max_bat_btn = Button::with_label("Max Battery Preset");
    max_bat_btn.add_css_class("git-btn");
    max_bat_btn.connect_clicked(clone!(
        @weak freq_scale, @weak turbo_sw, @weak gpu_dd, @weak usb_sw,
        @weak audio_sw, @weak wifi_sw, @weak wb_scale, @weak nmi_sw => move |_| {
            freq_scale.set_value(45.0);
            turbo_sw.set_active(false);
            gpu_dd.set_selected(0);
            usb_sw.set_active(true);
            audio_sw.set_active(true);
            wifi_sw.set_active(true);
            wb_scale.set_value(6000.0);
            nmi_sw.set_active(false);
        }
    ));

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);

    let reset_btn = Button::with_label("Reset Defaults");
    reset_btn.add_css_class("git-btn");
    reset_btn.connect_clicked(clone!(
        @weak gov_dd, @weak epp_dd, @weak freq_scale, @weak turbo_sw,
        @weak cores_scale, @weak uv_scale, @weak gpu_dd, @weak aspm_dd,
        @weak sata_dd, @weak usb_sw, @weak audio_sw, @weak wifi_sw,
        @weak wb_scale, @weak nmi_sw => move |_| {
            gov_dd.set_selected(0);
            epp_dd.set_selected(0);
            freq_scale.set_value(100.0);
            turbo_sw.set_active(true);
            cores_scale.set_value(0.0);
            uv_scale.set_value(0.0);
            gpu_dd.set_selected(1);
            aspm_dd.set_selected(0);
            sata_dd.set_selected(1);
            usb_sw.set_active(false);
            audio_sw.set_active(true);
            wifi_sw.set_active(false);
            wb_scale.set_value(1500.0);
            nmi_sw.set_active(true);
        }
    ));

    let apply_btn = Button::with_label("Apply");
    apply_btn.add_css_class("boost-btn-style");

    let govs_owned = caps.available_governors.clone();
    let epps_owned = caps.available_epp.clone();
    let aspms_owned = caps.available_aspm_policies.clone();
    let cpu_count = caps.cpu_count;

    apply_btn.connect_clicked(move |_| {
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

        let cfg = CustomConfig {
            governor,
            epp,
            max_freq_pct: freq_scale.value().round() as u8,
            turbo_enabled: turbo_sw.is_active(),
            max_online_cores: cores_scale.value().round() as usize,
            undervolt_mv: uv_scale.value().round() as i32,
            gpu_mode,
            aspm_policy,
            sata_alpm,
            usb_autosuspend: usb_sw.is_active(),
            audio_power_save: audio_sw.is_active(),
            wifi_power_save: wifi_sw.is_active(),
            dirty_writeback_cs: wb_scale.value().round() as u32,
            nmi_watchdog: nmi_sw.is_active(),
        }
        .clamped(cpu_count);

        if let Ok(mut mgr) = BackendManager::global().lock() {
            mgr.set_custom_config(cfg);
        }
        on_apply();
    });

    footer.append(&max_bat_btn);
    footer.append(&spacer);
    footer.append(&reset_btn);
    footer.append(&apply_btn);
    panel.append(&footer);

    (panel, active_badge)
}
