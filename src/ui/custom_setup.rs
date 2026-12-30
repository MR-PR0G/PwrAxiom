use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Label, Orientation, PolicyType, Scale,
    ScrolledWindow, StringList, Switch, Window,
};

use crate::backend::{BackendManager, CustomConfig, GpuMode, Profile};

fn section_card(title: &str) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 10);
    card.add_css_class("theme-section-container");
    let lbl = Label::builder()
        .label(&title.to_uppercase())
        .css_classes(["cpu-brand"])
        .halign(Align::Start)
        .build();
    card.append(&lbl);
    card
}

fn labeled_row(title: &str, subtitle: Option<&str>, widget: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let left = GtkBox::new(Orientation::Vertical, 2);
    left.set_hexpand(true);
    let t = Label::builder()
        .label(title)
        .css_classes(["custom-row-title"])
        .halign(Align::Start)
        .build();
    left.append(&t);
    if let Some(sub) = subtitle {
        let s = Label::builder()
            .label(sub)
            .css_classes(["auth-sub"])
            .halign(Align::Start)
            .wrap(true)
            .build();
        left.append(&s);
    }
    row.append(&left);
    row.append(widget);
    row
}

pub fn open<F>(parent_win: Option<&Window>, on_apply: F)
where
    F: Fn() + 'static,
{
    let (caps, initial) = match BackendManager::global().lock() {
        Ok(m) => (m.hardware().probe(), m.custom_config()),
        Err(_) => return,
    };

    let dialog = Window::builder()
        .title("Custom Setup — Power Axiom")
        .modal(true)
        .default_width(560)
        .default_height(640)
        .resizable(true)
        .build();
    dialog.add_css_class("auth-win");
    if let Some(parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let root = GtkBox::new(Orientation::Vertical, 14);
    root.set_margin_top(22);
    root.set_margin_bottom(22);
    root.set_margin_start(22);
    root.set_margin_end(22);

    let title = Label::builder()
        .label("Custom Setup")
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();
    let subtitle = Label::builder()
        .label(&format!(
            "Driver: {}  •  Cores: {}  •  Safe hardware bounds enforced",
            caps.scaling_driver.as_deref().unwrap_or("generic"),
            caps.cpu_count
        ))
        .css_classes(["auth-sub"])
        .halign(Align::Center)
        .build();
    root.append(&title);
    root.append(&subtitle);

    let content = GtkBox::new(Orientation::Vertical, 12);

    // ---- 1. CPU & Frequency Card ----
    let cpu_card = section_card("CPU & Frequency");

    let mut gov_items = vec!["(Keep Current)"];
    for g in &caps.available_governors {
        gov_items.push(g.as_str());
    }
    let gov_model = StringList::new(&gov_items);
    let gov_dd = DropDown::new(Some(gov_model), gtk4::Expression::NONE);
    if let Some(ref g) = initial.governor {
        if let Some(pos) = caps.available_governors.iter().position(|x| x == g) {
            gov_dd.set_selected((pos + 1) as u32);
        }
    }
    cpu_card.append(&labeled_row("Scaling Governor", None, &gov_dd));

    let mut epp_items = vec!["(Keep Current)"];
    for e in &caps.available_epp {
        epp_items.push(e.as_str());
    }
    let epp_model = StringList::new(&epp_items);
    let epp_dd = DropDown::new(Some(epp_model), gtk4::Expression::NONE);
    if let Some(ref e) = initial.epp {
        if let Some(pos) = caps.available_epp.iter().position(|x| x == e) {
            epp_dd.set_selected((pos + 1) as u32);
        }
    }
    if caps.available_epp.is_empty() {
        epp_dd.set_sensitive(false);
    }
    cpu_card.append(&labeled_row(
        "Energy Performance Preference (EPP)",
        if caps.available_epp.is_empty() {
            Some("Not exposed by this CPU driver")
        } else {
            None
        },
        &epp_dd,
    ));

    let freq_scale = Scale::with_range(Orientation::Horizontal, 35.0, 100.0, 5.0);
    freq_scale.set_width_request(180);
    freq_scale.set_draw_value(true);
    freq_scale.set_value(initial.max_freq_pct as f64);
    cpu_card.append(&labeled_row(
        "Max CPU Frequency (%)",
        Some("Safe floor is 35% to keep system responsive"),
        &freq_scale,
    ));

    let turbo_sw = Switch::new();
    turbo_sw.set_active(initial.turbo_enabled);
    turbo_sw.set_valign(Align::Center);
    cpu_card.append(&labeled_row(
        "Turbo / Boost",
        Some("Disable for lower heat and longer battery life"),
        &turbo_sw,
    ));
    content.append(&cpu_card);

    // ---- 2. Core Parking & Voltage Safety Card ----
    let safety_card = section_card("Cores & Voltage (Safety Bounded)");

    let cores_scale =
        Scale::with_range(Orientation::Horizontal, 0.0, caps.cpu_count as f64, 1.0);
    cores_scale.set_width_request(180);
    cores_scale.set_draw_value(true);
    cores_scale.set_value(initial.max_online_cores as f64);
    safety_card.append(&labeled_row(
        "Max Online Cores (0 = All)",
        Some("Optional; deep C-states already save idle power safely"),
        &cores_scale,
    ));

    let uv_scale = Scale::with_range(Orientation::Horizontal, -50.0, 0.0, 5.0);
    uv_scale.set_width_request(180);
    uv_scale.set_draw_value(true);
    uv_scale.set_value(initial.undervolt_mv as f64);
    safety_card.append(&labeled_row(
        "Undervolt Offset (mV)",
        Some("Bounded to -50..0 mV; ignored if BIOS locks MSRs"),
        &uv_scale,
    ));
    content.append(&safety_card);

    // ---- 3. GPU Safe Control Card ----
    let gpu_card = section_card("Graphics (Display Protected)");
    let gpu_model = StringList::new(&["Low Power", "Balanced", "High Performance"]);
    let gpu_dd = DropDown::new(Some(gpu_model), gtk4::Expression::NONE);
    gpu_dd.set_selected(match initial.gpu_mode {
        GpuMode::LowPower => 0,
        GpuMode::Balanced => 1,
        GpuMode::HighPerformance => 2,
    });
    gpu_card.append(&labeled_row(
        "GPU Power Target",
        Some("Caps frequency/DPM safely — never disables active display"),
        &gpu_dd,
    ));
    content.append(&gpu_card);

    // ---- 4. Buses, I/O & Kernel Card ----
    let io_card = section_card("PCIe, Storage, Network & Kernel");

    let mut aspm_items = vec!["(Keep Current)"];
    for p in &caps.available_aspm_policies {
        aspm_items.push(p.as_str());
    }
    let aspm_model = StringList::new(&aspm_items);
    let aspm_dd = DropDown::new(Some(aspm_model), gtk4::Expression::NONE);
    if let Some(ref p) = initial.aspm_policy {
        if let Some(pos) = caps.available_aspm_policies.iter().position(|x| x == p) {
            aspm_dd.set_selected((pos + 1) as u32);
        }
    }
    io_card.append(&labeled_row("PCIe ASPM Policy", None, &aspm_dd));

    let sata_vals = ["min_power", "med_power_with_dipm", "max_performance"];
    let sata_model = StringList::new(&sata_vals);
    let sata_dd = DropDown::new(Some(sata_model), gtk4::Expression::NONE);
    let sata_idx = sata_vals
        .iter()
        .position(|&s| s == initial.sata_alpm.as_str())
        .unwrap_or(1);
    sata_dd.set_selected(sata_idx as u32);
    io_card.append(&labeled_row("SATA ALPM", None, &sata_dd));

    let usb_sw = Switch::new();
    usb_sw.set_active(initial.usb_autosuspend);
    usb_sw.set_valign(Align::Center);
    io_card.append(&labeled_row(
        "USB Autosuspend",
        Some("Keyboards & mice (HID) are always excluded"),
        &usb_sw,
    ));

    let audio_sw = Switch::new();
    audio_sw.set_active(initial.audio_power_save);
    audio_sw.set_valign(Align::Center);
    io_card.append(&labeled_row("Audio Codec Power Save", None, &audio_sw));

    let wifi_sw = Switch::new();
    wifi_sw.set_active(initial.wifi_power_save);
    wifi_sw.set_valign(Align::Center);
    io_card.append(&labeled_row("Wi-Fi Power Save", None, &wifi_sw));

    let wb_scale = Scale::with_range(Orientation::Horizontal, 500.0, 6000.0, 500.0);
    wb_scale.set_width_request(180);
    wb_scale.set_draw_value(true);
    wb_scale.set_value(initial.dirty_writeback_cs as f64);
    io_card.append(&labeled_row("VM Writeback (centisecs)", None, &wb_scale));

    let nmi_sw = Switch::new();
    nmi_sw.set_active(initial.nmi_watchdog);
    nmi_sw.set_valign(Align::Center);
    io_card.append(&labeled_row("NMI Watchdog", None, &nmi_sw));

    content.append(&io_card);

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .child(&content)
        .build();
    root.append(&scroll);

    // ---- Footer Buttons ----
    let footer = GtkBox::new(Orientation::Horizontal, 12);
    footer.set_halign(Align::End);

    let cancel_btn = Button::with_label("Cancel");
    cancel_btn.add_css_class("git-btn");
    cancel_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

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

    let save_apply_btn = Button::with_label("Preview & Apply");
    save_apply_btn.add_css_class("boost-btn-style");

    let govs_owned = caps.available_governors.clone();
    let epps_owned = caps.available_epp.clone();
    let aspms_owned = caps.available_aspm_policies.clone();
    let cpu_count = caps.cpu_count;

    save_apply_btn.connect_clicked(clone!(@weak dialog => move |_| {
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
        dialog.close();
        let _ = Profile::Custom;
        on_apply();
    }));

    footer.append(&reset_btn);
    footer.append(&cancel_btn);
    footer.append(&save_apply_btn);
    root.append(&footer);

    dialog.set_child(Some(&root));
    dialog.present();
}
