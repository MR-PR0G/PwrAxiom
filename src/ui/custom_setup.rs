use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Entry, Grid, Label, Orientation, PolicyType,
    ScrolledWindow, Stack, StackTransitionType, StringList, Window,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::backend::{BackendManager, CustomConfig, GpuMode, Profile};
use crate::config::{self, SavedPreset};
use crate::ui::widgets::{AxiomSlider, ChoiceSlider, ToggleTile};

const SATA_VALS: [&str; 3] = ["min_power", "med_power_with_dipm", "max_performance"];

fn tab_button(label: &str) -> Button {
    Button::builder()
        .label(label)
        .css_classes(["custom-tab-btn"])
        .focusable(false)
        .hexpand(true)
        .build()
}

fn tab_grid(_cols: i32) -> Grid {
    Grid::builder()
        .column_homogeneous(true)
        .row_homogeneous(true)
        .column_spacing(8)
        .row_spacing(6)
        .hexpand(true)
        .vexpand(false)
        .build()
}

fn prepare_tile(widget: &impl IsA<gtk4::Widget>) {
    let w: &gtk4::Widget = widget.upcast_ref();
    w.set_hexpand(true);
    w.set_vexpand(false);
}

fn as_widget(widget: &impl IsA<gtk4::Widget>) -> &gtk4::Widget {
    widget.upcast_ref()
}

/// Orders the hardware's available choices from lowest power / most saving
/// (left) to highest performance (right); unknown values keep their order at
/// the end.
fn order_available(available: &[String], preference: &[&str]) -> Vec<String> {
    let mut ordered: Vec<String> = Vec::new();
    for pref in preference {
        if let Some(v) = available.iter().find(|a| a.as_str() == *pref) {
            ordered.push(v.clone());
        }
    }
    for v in available {
        if !ordered.iter().any(|o| o == v) {
            ordered.push(v.clone());
        }
    }
    ordered
}

/// Default/balanced selection for a choice track: the named balanced value
/// when available, otherwise the middle of the ordered list.
fn default_choice_index(ordered: &[String], preferred: &str) -> usize {
    ordered
        .iter()
        .position(|v| v == preferred)
        .unwrap_or_else(|| {
            if ordered.is_empty() {
                0
            } else {
                (ordered.len() - 1) / 2
            }
        })
}

fn choice_index(ordered: &[String], value: Option<&str>, default_idx: usize) -> usize {
    value
        .and_then(|v| ordered.iter().position(|x| x.as_str() == v))
        .unwrap_or(default_idx)
}

fn battery_option_index(
    limit: Option<u8>,
    options: &[(Option<u8>, String)],
    default_idx: usize,
) -> usize {
    match limit {
        None => options
            .iter()
            .position(|(v, _)| v.is_none())
            .unwrap_or(default_idx),
        Some(pct) => options
            .iter()
            .position(|(v, _)| *v == Some(pct))
            .or_else(|| {
                options
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (v, _))| {
                        v.map(|x| (i, (x as i32 - pct as i32).abs()))
                    })
                    .min_by_key(|(_, diff)| *diff)
                    .map(|(i, _)| i)
            })
            .unwrap_or(default_idx),
    }
}

fn custom_gpu_target_mhz(mode: GpuMode, min_mhz: u32, max_mhz: u32) -> u32 {
    let pct = match mode {
        GpuMode::LowPower => 65,
        GpuMode::Balanced => 90,
        GpuMode::HighPerformance => 100,
    };
    (min_mhz + ((max_mhz.saturating_sub(min_mhz)) * pct) / 100).clamp(min_mhz, max_mhz)
}

fn set_preset_tooltip(dd: &DropDown, text: &str) {
    dd.set_tooltip_text(Some(text));
    let mut child = dd.first_child();
    while let Some(widget) = child {
        if widget.downcast_ref::<gtk4::Popover>().is_none() {
            widget.set_tooltip_text(Some(text));
        }
        child = widget.next_sibling();
    }
}

fn describe_preset(name: &str, cfg: &CustomConfig) -> String {
    let mut parts = vec![
        format!("Max {}%", cfg.max_freq_pct),
        format!("Turbo {}", if cfg.turbo_enabled { "on" } else { "off" }),
    ];
    if let Some(gov) = &cfg.governor {
        parts.push(format!("Governor {}", gov));
    }
    if let Some(epp) = &cfg.epp {
        parts.push(format!("EPP {}", epp));
    }
    parts.push(format!(
        "GPU {}",
        match cfg.gpu_mode {
            GpuMode::LowPower => "Low Power",
            GpuMode::Balanced => "Balanced",
            GpuMode::HighPerformance => "High Performance",
        }
    ));
    if let Some(pl1) = cfg.rapl_pl1_w {
        parts.push(format!("PL1 {} W", pl1));
    }
    if let Some(pl2) = cfg.rapl_pl2_w {
        parts.push(format!("PL2 {} W", pl2));
    }
    if cfg.undervolt_mv < 0 {
        parts.push(format!("Undervolt {} mV", cfg.undervolt_mv));
    }
    if let Some(limit) = cfg.battery_charge_limit_pct {
        parts.push(format!("Battery {}%", limit));
    }
    if cfg.hwp_dynamic_boost == Some(true) {
        parts.push("HWP boost on".to_string());
    }
    if cfg.intel_energy_efficiency == Some(true) {
        parts.push("Efficiency on".to_string());
    }
    format!("{} — {}", name, parts.join(" · "))
}

fn open_verify_dialog(parent: Option<Window>) {
    let hw = crate::backend::HardwareManager::new();
    let caps = hw.probe();
    let profile = config::load_profile();
    let custom = config::load_custom_config();
    let ppd_active = caps
        .active_daemons
        .iter()
        .any(|d| d == "power-profiles-daemon");
    let daemon_applied =
        ppd_active && caps.has_powerprofilesctl && profile != Profile::Custom;
    let items =
        crate::backend::profiles::verify_profile(profile, &caps, &custom, daemon_applied);

    let dialog = Window::builder()
        .title("Verify Saved Profile")
        .modal(true)
        .default_width(520)
        .default_height(340)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(p) = parent {
        dialog.set_transient_for(Some(&p));
    }

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let header = GtkBox::new(Orientation::Horizontal, 8);
    let title = Label::builder()
        .label(format!("VERIFY — {:?}", profile))
        .css_classes(["auth-title"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("git-btn");
    close_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));
    header.append(&title);
    header.append(&close_btn);

    let mut ok = 0usize;
    let mut bad = 0usize;
    let mut skip = 0usize;
    let list = GtkBox::new(Orientation::Vertical, 6);
    if items.is_empty() {
        list.append(
            &Label::builder()
                .label("No verifiable controls were found on this hardware.")
                .css_classes(["auth-sub"])
                .halign(Align::Start)
                .wrap(true)
                .build(),
        );
    }
    for item in &items {
        let (icon, icon_css, detail) = match &item.status {
            crate::backend::profiles::VerifyStatus::Ok => {
                ok += 1;
                ("✓", "verify-ok", item.actual.clone())
            }
            crate::backend::profiles::VerifyStatus::Mismatch(detail) => {
                bad += 1;
                let suffix = if detail.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", detail)
                };
                (
                    "✗",
                    "verify-bad",
                    format!(
                        "expected {}, got {}{}",
                        item.expected, item.actual, suffix
                    ),
                )
            }
            crate::backend::profiles::VerifyStatus::Skipped(reason) => {
                skip += 1;
                ("–", "verify-skip", format!("skipped ({})", reason))
            }
        };
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.add_css_class("verify-row");
        let icon_lbl = Label::builder()
            .label(icon)
            .css_classes([icon_css])
            .valign(Align::Start)
            .width_request(16)
            .build();
        let text_box = GtkBox::new(Orientation::Vertical, 1);
        text_box.set_hexpand(true);
        let name = Label::builder()
            .label(&item.subsystem)
            .css_classes(["verify-name"])
            .halign(Align::Start)
            .build();
        let detail_lbl = Label::builder()
            .label(&detail)
            .css_classes(["verify-detail"])
            .halign(Align::Start)
            .wrap(true)
            .selectable(true)
            .xalign(0.0)
            .build();
        text_box.append(&name);
        text_box.append(&detail_lbl);
        row.append(&icon_lbl);
        row.append(&text_box);
        list.append(&row);
    }

    let summary = Label::builder()
        .label(format!(
            "{} verified · {} mismatch(es) · {} skipped",
            ok, bad, skip
        ))
        .css_classes(if bad > 0 {
            ["error-count-label", "error-count-alert"].as_ref()
        } else {
            ["error-count-label", "verify-ok"].as_ref()
        })
        .halign(Align::Start)
        .build();

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&list)
        .build();

    root.append(&header);
    root.append(&summary);
    root.append(&scroll);
    dialog.set_child(Some(&root));
    dialog.present();
}

/// Modern 3-tab Custom Setup panel with full-width tabs, custom sliders/choice
/// tracks, capability-aware dimming + precise tooltips, fixed footer and no
/// inner scrolling.
pub fn build_inline_panel<F, C>(is_custom_active: bool, on_apply: F, on_collapse: C) -> (ScrolledWindow, Label)
where
    F: Fn() + 'static,
    C: Fn() + 'static,
{
    let (caps, initial) = match BackendManager::global().lock() {
        Ok(m) => (m.hardware().probe(), m.custom_config()),
        Err(_) => {
            let empty = ScrolledWindow::new();
            return (empty, Label::new(None));
        }
    };
    let msr_status = config::load_msr_status();
    let msr_ok = caps.has_msr_undervolt
        && !matches!(msr_status.as_deref(), Some("locked") | Some("unsupported"));
    let msr_badge = if msr_ok {
        None
    } else if !caps.has_msr_undervolt {
        Some("Unavailable")
    } else {
        match msr_status.as_deref() {
            Some("locked") => Some("BIOS locked"),
            Some("unsupported") => Some("Unsupported"),
            _ => Some("Unavailable"),
        }
    };
    let msr_tooltip = match msr_status.as_deref() {
        Some("locked") => {
            "MSR 0x150 is locked by BIOS/Plundervolt protection on this system; undervolting is unavailable.".to_string()
        }
        Some("unsupported") => {
            "Intel MSR undervolting is not available (msr device/module missing or unsupported).".to_string()
        }
        _ if !caps.has_msr_undervolt => {
            "Intel MSR undervolting is only available on Intel CPUs with /dev/cpu/0/msr.".to_string()
        }
        Some("available") => {
            "Intel MSR undervolting is verified available: applies -5..-70 mV to CPU core + cache and checks readback.".to_string()
        }
        _ => {
            "Applies -5..-70 mV to Intel CPU core + cache via MSR 0x150 (requires root; BIOS lock is detected and verified on apply).".to_string()
        }
    };
    let aspm_unsupported = config::load_aspm_status().as_deref() == Some("unsupported");

    let panel = GtkBox::new(Orientation::Vertical, 2);
    panel.add_css_class("custom-inline-panel-content");
    panel.set_hexpand(true);
    panel.set_vexpand(false);

    // ---- Sleek Unified Action Header (No redundant title — Presets fills left!) ----
    let header = GtkBox::new(Orientation::Horizontal, 6);
    header.add_css_class("custom-action-header");
    header.set_valign(Align::Center);
    let active_badge = Label::builder()
        .label("")
        .visible(false)
        .build();
    let collapse_btn = Button::builder()
        .icon_name("go-up-symbolic")
        .css_classes(["custom-hdr-icon"])
        .focusable(false)
        .valign(Align::Center)
        .tooltip_text("Collapse Custom Setup")
        .build();
    collapse_btn.connect_clicked(move |_| on_collapse());

    let body = GtkBox::new(Orientation::Vertical, 8);
    body.set_vexpand(false);

    // ---- 3-Tab Equal Pill Segmented Bar (each tab is 3×3 = 9 controls) ----
    let tabs_bar = GtkBox::new(Orientation::Horizontal, 4);
    tabs_bar.add_css_class("custom-tabs-bar");
    tabs_bar.set_homogeneous(true);
    tabs_bar.set_hexpand(true);
    let tab_specs = [
        (
            "CPU & Limits",
            "cpu",
            "Governor, EPP, frequency limits, active cores, turbo boost, RAPL PL1/PL2, and undervolt.",
        ),
        (
            "GPU & Power",
            "gpu",
            "GPU power/clock targets, NVIDIA cap, battery limit, EPB, HWP boost, and energy efficiency.",
        ),
        (
            "Kernel & I/O",
            "storage",
            "PCIe ASPM, SATA ALPM, I/O scheduler, writeback, swappiness, NMI, USB, audio, and Wi-Fi.",
        ),
    ];
    let tab_buttons = [
        tab_button(tab_specs[0].0),
        tab_button(tab_specs[1].0),
        tab_button(tab_specs[2].0),
    ];
    for (i, b) in tab_buttons.iter().enumerate() {
        b.set_tooltip_text(Some(tab_specs[i].2));
        tabs_bar.append(b);
    }
    let tab_desc = Label::builder()
        .label(tab_specs[0].2)
        .css_classes(["custom-tab-desc"])
        .visible(false)
        .build();

    let stack = Stack::builder()
        .transition_type(StackTransitionType::Crossfade)
        .transition_duration(180)
        .hhomogeneous(true)
        .vhomogeneous(true)
        .hexpand(true)
        .vexpand(false)
        .build();

    // ---- Shared controls ----
    // Choice tracks are ordered left = lowest power / most saving, middle =
    // balanced/default, right = highest performance.
    let gov_opts = order_available(
        &caps.available_governors,
        &[
            "powersave",
            "conservative",
            "ondemand",
            "schedutil",
            "performance",
            "userspace",
        ],
    );
    let gov_refs: Vec<&str> = gov_opts.iter().map(|s| s.as_str()).collect();
    let gov_default = default_choice_index(&gov_opts, "powersave");
    let gov_idx = choice_index(&gov_opts, initial.governor.as_deref(), gov_default);
    let gov = ChoiceSlider::choice("CPU Governor", &gov_refs, gov_idx);
    gov.set_enabled(
        !gov_opts.is_empty(),
        Some(if gov_opts.is_empty() {
            "No cpufreq governor interface found."
        } else {
            "Kernel CPU frequency scaling policy, left (powersave / efficiency) → right (performance / max clocks)."
        }),
    );

    let epp_opts = order_available(
        &caps.available_epp,
        &[
            "power",
            "balance_power",
            "default",
            "balance_performance",
            "performance",
        ],
    );
    let epp_refs: Vec<&str> = epp_opts.iter().map(|s| s.as_str()).collect();
    let epp_default = default_choice_index(&epp_opts, "default");
    let epp_idx = choice_index(&epp_opts, initial.epp.as_deref(), epp_default);
    let epp = ChoiceSlider::choice("CPU EPP", &epp_refs, epp_idx);
    epp.set_enabled(
        !epp_opts.is_empty(),
        Some(if epp_opts.is_empty() {
            "Energy Performance Preference (EPP) is not exposed by this CPU driver."
        } else {
            "Energy Performance Preference hint, left (power saving) → right (performance); default is the hardware-balanced hint."
        }),
    );

    let has_freq_control = caps.has_max_perf_pct
        || (caps.cpu_min_freq_khz.is_some() && caps.cpu_max_freq_khz.is_some());
    let freq = AxiomSlider::new(
        "Max Freq %",
        35.0,
        100.0,
        5.0,
        initial.max_freq_pct as f64,
        |v| format!("{:.0}%", v),
    );
    freq.set_enabled(
        has_freq_control,
        Some(if has_freq_control {
            "Upper bound for CPU frequency as a percentage of maximum turbo/boost clock (35–100%)."
        } else {
            "CPU frequency scaling controls are not available on this system."
        }),
    );

    let min_freq = AxiomSlider::new(
        "Min Freq Floor %",
        10.0,
        100.0,
        5.0,
        initial.min_freq_pct as f64,
        |v| format!("{:.0}%", v),
    );
    let has_min_freq = crate::backend::hardware::min_perf_pct_path().is_some();
    min_freq.set_enabled(
        has_min_freq,
        Some(if has_min_freq {
            "Lower bound for CPU frequency as a percentage of minimum clock; higher keeps the CPU responsive at the cost of idle power."
        } else {
            "Minimum performance floor requires intel_pstate or amd_pstate."
        }),
    );

    let turbo = ToggleTile::new("Turbo / Boost", initial.turbo_enabled);
    let has_turbo = caps.has_intel_no_turbo || caps.has_cpufreq_boost;
    turbo.set_enabled(
        has_turbo,
        Some(if has_turbo {
            "Enables or disables Intel Turbo Boost / AMD Core Performance Boost."
        } else {
            "Turbo/boost control is not available on this CPU."
        }),
    );

    let cores_floor = caps.cpu_count.clamp(1, 2);
    let cores_ceiling = caps.cpu_count.max(1);
    let initial_cores = if initial.max_online_cores == 0 {
        caps.cpu_count
    } else {
        initial
            .max_online_cores
            .clamp(cores_floor, cores_ceiling)
    };
    let cores_fmt_total = caps.cpu_count;
    let cores = AxiomSlider::new(
        &format!("Cores Enabled (of {})", caps.cpu_count),
        cores_floor as f64,
        cores_ceiling as f64,
        1.0,
        initial_cores as f64,
        move |v| format!("{:.0} / {}", v, cores_fmt_total),
    );
    let has_cores = caps.has_cores_online && caps.cpu_count > 1;
    cores.set_enabled(
        has_cores,
        Some(if has_cores {
            "Number of logical CPUs kept online. Offlining cores saves power; cpu0 always stays online."
        } else {
            "CPU hotplug is not available on this system (cpu1/online missing)."
        }),
    );

    let uv_magnitude = (-initial.undervolt_mv)
        .clamp(0, -crate::backend::undervolt::MIN_UNDERVOLT_MV) as f64;
    let uv = AxiomSlider::new(
        "Undervolt (MSR 0x150)",
        0.0,
        (-crate::backend::undervolt::MIN_UNDERVOLT_MV) as f64,
        5.0,
        if msr_ok { uv_magnitude } else { 0.0 },
        |v| format!("{} mV", -(v.round() as i32)),
    );
    uv.set_enabled(msr_ok, Some(&msr_tooltip));
    uv.set_badge_override(msr_badge);

    let has_epb = caps.has_intel_epb;
    let epb = AxiomSlider::new(
        "Intel EPB (0–15)",
        0.0,
        15.0,
        1.0,
        (15 - initial.intel_epb.unwrap_or(6).min(15)) as f64,
        |v| format!("{:.0}", 15.0 - v),
    );
    epb.set_enabled(
        has_epb,
        Some(if has_epb {
            "Intel Energy Performance Bias: left (15) = maximum power savings, right (0) = maximum performance; 6 is balanced."
        } else {
            "Intel Energy Performance Bias is not exposed on this CPU."
        }),
    );

    let has_hwp_boost = caps.has_hwp_dynamic_boost;
    let hwp_initial = initial.hwp_dynamic_boost.unwrap_or_else(|| {
        crate::backend::hardware::read_intel_pstate_toggle("hwp_dynamic_boost").unwrap_or(false)
    });
    let hwp = ToggleTile::new("HWP Dynamic Boost", hwp_initial);
    hwp.set_enabled(
        has_hwp_boost,
        Some(if has_hwp_boost {
            "Intel HWP dynamic boost: lets intel_pstate raise clocks above the normal HWP range when there is headroom. Off saves power; On favors burst performance."
        } else {
            "HWP dynamic boost is not exposed by intel_pstate on this CPU."
        }),
    );

    let has_energy_efficiency = caps.has_intel_energy_efficiency;
    let ee_initial = initial.intel_energy_efficiency.unwrap_or_else(|| {
        crate::backend::hardware::read_intel_pstate_toggle("energy_efficiency").unwrap_or(false)
    });
    let ee = ToggleTile::new("Energy Efficiency", ee_initial);
    ee.set_enabled(
        has_energy_efficiency,
        Some(if has_energy_efficiency {
            "Intel energy efficiency mode (intel_pstate energy_efficiency): favors efficiency over peak frequency when On; Off uses the standard performance-oriented P-state selection."
        } else {
            "Intel energy efficiency mode is not exposed by intel_pstate on this CPU."
        }),
    );

    let rapl_max = caps.rapl_pl1_max_w.unwrap_or(65).max(10) as f64;
    let rapl = AxiomSlider::new(
        "CPU PL1 (W)",
        5.0,
        rapl_max,
        5.0,
        initial.rapl_pl1_w.map(|v| v as f64).unwrap_or(rapl_max),
        |v| format!("{:.0} W", v),
    );
    let has_rapl = caps.has_rapl_pl1 && caps.rapl_pl1_max_w.is_some();
    rapl.set_enabled(
        has_rapl,
        Some(if has_rapl {
            "Long-term package power limit (RAPL constraint_0). Lower values reduce sustained heat and fan noise; capped at the hardware maximum."
        } else {
            "RAPL package power limit (constraint_0) is not available on this system."
        }),
    );

    let pl2_max = caps.rapl_pl2_max_w.unwrap_or(90).max(5) as f64;
    let pl2 = AxiomSlider::new(
        "CPU PL2 (W)",
        5.0,
        pl2_max,
        5.0,
        initial.rapl_pl2_w.map(|v| v as f64).unwrap_or(pl2_max),
        |v| format!("{:.0} W", v),
    );
    let has_pl2 = caps.has_rapl_pl2 && caps.rapl_pl2_max_w.is_some();
    pl2.set_enabled(
        has_pl2,
        Some(if has_pl2 {
            "Short-term burst package power limit (RAPL constraint_1 / PL2). Lower values reduce burst heat and fan noise; 90 W is the typical laptop default."
        } else {
            "Short-term RAPL PL2 limit (constraint_1) is not available on this system."
        }),
    );

    // GPU & Battery controls
    let gpu_available = caps.has_intel_gpu_freq
        || caps.has_amd_gpu_dpm
        || (caps.nvidia_min_w.is_some() && caps.nvidia_max_w.is_some());
    let gpu = ChoiceSlider::choice(
        "GPU Target",
        &["Low Power", "Balanced", "High Performance"],
        match initial.gpu_mode {
            GpuMode::LowPower => 0,
            GpuMode::Balanced => 1,
            GpuMode::HighPerformance => 2,
        },
    );
    gpu.set_enabled(
        gpu_available,
        Some(if gpu_available {
            "Coarse GPU power/clock preset: Low Power caps iGPU and dGPU; Balanced is everyday; High Performance unlocks maximum clocks and power."
        } else {
            "No controllable GPU was detected on this system."
        }),
    );

    let igpu_min = caps.intel_gpu_min_mhz.unwrap_or(350);
    let igpu_max = caps.intel_gpu_max_mhz.unwrap_or(1150).max(igpu_min);
    let has_igpu = caps.has_intel_gpu_freq
        && caps.intel_gpu_min_mhz.is_some()
        && caps.intel_gpu_max_mhz.is_some();
    let igpu_initial = initial
        .intel_gpu_max_mhz
        .map(|v| v.clamp(igpu_min, igpu_max))
        .unwrap_or_else(|| custom_gpu_target_mhz(initial.gpu_mode, igpu_min, igpu_max));
    let igpu = AxiomSlider::new(
        "iGPU Max Freq (MHz)",
        igpu_min as f64,
        igpu_max as f64,
        10.0,
        igpu_initial as f64,
        |v| format!("{:.0} MHz", v),
    );
    igpu.set_enabled(
        has_igpu,
        Some(if has_igpu {
            "Intel integrated GPU maximum frequency (gt_max_freq_mhz). Left (lower) saves battery; right (higher) unlocks peak GPU performance; the kernel rounds to the nearest achievable clock."
        } else {
            "Intel iGPU frequency control is only available on Intel integrated graphics."
        }),
    );

    let igpu_floor_initial = initial
        .intel_gpu_min_mhz
        .map(|v| v.clamp(igpu_min, igpu_max))
        .unwrap_or(igpu_min);
    let igpu_min_s = AxiomSlider::new(
        "iGPU Min Freq (MHz)",
        igpu_min as f64,
        igpu_max as f64,
        10.0,
        igpu_floor_initial as f64,
        |v| format!("{:.0} MHz", v),
    );
    igpu_min_s.set_enabled(
        has_igpu,
        Some(if has_igpu {
            "Intel integrated GPU minimum frequency (gt_min_freq_mhz). Left (lower) saves battery; right (higher) keeps the GPU responsive; clamped to the current max frequency."
        } else {
            "Intel iGPU frequency control is only available on Intel integrated graphics."
        }),
    );

    let nv_min = caps.nvidia_min_w.unwrap_or(15) as f64;
    let nv_max = caps.nvidia_max_w
        .unwrap_or(50)
        .max(caps.nvidia_min_w.unwrap_or(15)) as f64;
    let has_nv = caps.nvidia_min_w.is_some() && caps.nvidia_max_w.is_some();
    let nv = AxiomSlider::new(
        "NVIDIA Limit (W)",
        nv_min,
        nv_max.max(nv_min + 1.0),
        1.0,
        initial.nvidia_pl_w.map(|v| v as f64).unwrap_or(nv_max),
        |v| format!("{:.0} W", v),
    );
    nv.set_enabled(
        has_nv,
        Some(if has_nv {
            "NVIDIA GPU power cap applied with `nvidia-smi -pl`. Lower values cut heat and fan noise; clamped to the GPU's min–max limits."
        } else {
            "NVIDIA GPU power limit control requires nvidia-smi and a supported GPU."
        }),
    );

    let bat_opts: Vec<(Option<u8>, String)> = if caps.charge_limit_conservation {
        vec![
            (Some(60), "60% (Conservation)".to_string()),
            (None, "(Default)".to_string()),
            (Some(100), "100%".to_string()),
        ]
    } else {
        vec![
            (Some(60), "60%".to_string()),
            (Some(80), "80%".to_string()),
            (None, "(Default)".to_string()),
            (Some(100), "100%".to_string()),
        ]
    };
    let bat_refs: Vec<&str> = bat_opts.iter().map(|(_, s)| s.as_str()).collect();
    let bat_default = bat_opts
        .iter()
        .position(|(v, _)| v.is_none())
        .unwrap_or(0);
    let bat_idx = battery_option_index(
        initial.battery_charge_limit_pct,
        &bat_opts,
        bat_default,
    );
    let bat = ChoiceSlider::choice("Battery Charge Limit", &bat_refs, bat_idx);
    bat.set_enabled(
        caps.has_charge_limit,
        Some(if !caps.has_charge_limit {
            "Battery charge limit is not exposed by this battery/firmware."
        } else if caps.charge_limit_conservation {
            "Lenovo Conservation Mode (≈60% cap). Left = 60% (battery longevity), middle = firmware default, right = 100% full capacity."
        } else {
            "Stops charging at the selected percentage. Left = 60% (longevity) → right = 100% (full runtime); (Default) leaves firmware control."
        }),
    );

    let has_nvidia_pm = caps.has_nvidia_runtime_pm;
    let dgpu_auto_initial = initial
        .nvidia_autosuspend
        .unwrap_or_else(|| crate::backend::hardware::read_nvidia_autosuspend().unwrap_or(false));
    let dgpu_auto = ToggleTile::new("dGPU Autosuspend", dgpu_auto_initial);
    dgpu_auto.set_enabled(
        has_nvidia_pm,
        Some(if has_nvidia_pm {
            "Allows the NVIDIA GPU to suspend when idle (power/control=auto); saves battery. Off keeps the dGPU always on for lowest latency."
        } else {
            "No NVIDIA PCI runtime power control was detected on this system."
        }),
    );

    // Storage & Kernel controls
    let aspm_opts = order_available(
        &caps.available_aspm_policies,
        &["powersupersave", "powersave", "default", "performance"],
    );
    let aspm_refs: Vec<&str> = aspm_opts.iter().map(|s| s.as_str()).collect();
    let aspm_default = default_choice_index(&aspm_opts, "default");
    let aspm_idx = choice_index(&aspm_opts, initial.aspm_policy.as_deref(), aspm_default);
    let aspm = ChoiceSlider::choice("PCIe ASPM", &aspm_refs, aspm_idx);
    let aspm_available = caps.has_pcie_aspm && !aspm_opts.is_empty() && !aspm_unsupported;
    aspm.set_enabled(
        aspm_available,
        Some(if aspm_unsupported {
            "Firmware/kernel rejected PCIe ASPM policy changes (I/O error); this control is disabled on this system."
        } else if aspm_available {
            "PCIe Active State Power Management, left (powersupersave / most saving) → right (performance / lowest latency); default is balanced."
        } else {
            "PCIe ASPM policy control is not available on this system."
        }),
    );
    if !aspm_available {
        aspm.set_badge_override(Some(if aspm_unsupported {
            "Firmware N/A"
        } else {
            "Unavailable"
        }));
    }

    let sata_opts: Vec<String> = SATA_VALS.iter().map(|s| s.to_string()).collect();
    let sata_refs: Vec<&str> = sata_opts.iter().map(|s| s.as_str()).collect();
    let sata_idx = SATA_VALS
        .iter()
        .position(|&s| s == initial.sata_alpm.as_str())
        .unwrap_or(1);
    let sata = ChoiceSlider::choice("SATA ALPM", &sata_refs, sata_idx);
    sata.set_enabled(
        caps.has_sata_storage,
        Some(if caps.has_sata_storage {
            "SATA link power management, left (min_power / most saving) → right (max_performance / lowest latency); med_power_with_dipm is balanced. Empty AHCI ports may ignore changes."
        } else {
            "No SATA storage host was detected on this system."
        }),
    );

    let sched_opts = order_available(
        &caps.available_io_schedulers,
        &["bfq", "mq-deadline", "kyber", "none"],
    );
    let sched_refs: Vec<&str> = sched_opts.iter().map(|s| s.as_str()).collect();
    let sched_default = default_choice_index(&sched_opts, "mq-deadline");
    let sched_idx = choice_index(&sched_opts, initial.io_scheduler.as_deref(), sched_default);
    let sched = ChoiceSlider::choice("I/O Scheduler", &sched_refs, sched_idx);
    sched.set_enabled(
        !sched_opts.is_empty(),
        Some(if sched_opts.is_empty() {
            "No block device scheduler interface was found."
        } else {
            "Block device I/O scheduler, left (fair / low power) → right (lowest overhead / max performance)."
        }),
    );

    let usb = ToggleTile::new("USB Save (No HID)", initial.usb_autosuspend);
    usb.set_enabled(
        caps.has_usb_buses,
        Some(if caps.has_usb_buses {
            "Enables USB autosuspend on non-HID devices; keyboards and mice are never suspended."
        } else {
            "No USB buses were detected on this system."
        }),
    );

    let audio = ToggleTile::new("Audio Save", initial.audio_power_save);
    audio.set_enabled(
        caps.has_intel_hda_audio,
        Some(if caps.has_intel_hda_audio {
            "Enables Intel HDA audio power_save so the codec sleeps when idle."
        } else {
            "Intel HDA audio power_save control is not available."
        }),
    );

    let wifi = ToggleTile::new("Wi-Fi Save", initial.wifi_power_save);
    let wifi_available = caps.has_iw && caps.has_wifi_device;
    wifi.set_enabled(
        wifi_available,
        Some(if !caps.has_wifi_device {
            "No Wi-Fi device was detected on this system."
        } else if !caps.has_iw {
            "Install the `iw` tool to control Wi-Fi power save."
        } else {
            "Turns on Wi-Fi power_save via `iw`; reduces idle radio power."
        }),
    );

    let wb = AxiomSlider::new(
        "VM Writeback (cs)",
        500.0,
        6000.0,
        500.0,
        (6500.0 - initial.dirty_writeback_cs as f64).clamp(500.0, 6000.0),
        |v| format!("{:.0} cs", 6500.0 - v),
    );
    wb.set_enabled(
        caps.has_writeback,
        Some(if caps.has_writeback {
            "Dirty page writeback interval in centiseconds (1500 = 15s). Left (longer interval) saves power; right (shorter interval) writes back faster for performance and data safety."
        } else {
            "VM dirty writeback sysctl is not available."
        }),
    );

    let swap = AxiomSlider::new(
        "VM Swappiness",
        1.0,
        100.0,
        1.0,
        (101.0 - initial.swappiness as f64).clamp(1.0, 100.0),
        |v| format!("{:.0}", 101.0 - v),
    );
    swap.set_enabled(
        caps.has_swappiness,
        Some(if caps.has_swappiness {
            "How aggressively the kernel swaps anonymous memory (1–100). Left (higher swappiness) frees RAM earlier; right (lower swappiness) keeps apps in RAM for performance."
        } else {
            "VM swappiness sysctl is not available."
        }),
    );

    let nmi = ToggleTile::new("NMI Watchdog", initial.nmi_watchdog);
    nmi.set_enabled(
        caps.has_nmi_watchdog,
        Some(if caps.has_nmi_watchdog {
            "Kernel NMI watchdog for detecting hard lockups; disabling saves a tiny amount of power and reduces wakeups."
        } else {
            "NMI watchdog sysctl is not available."
        }),
    );

    // ---- Tab 1: CPU & Limits (3 columns × 3 rows — uniform size) ----
    let cpu_page = GtkBox::new(Orientation::Vertical, 0);
    cpu_page.set_hexpand(true);
    cpu_page.set_vexpand(false);
    let cpu_grid = tab_grid(3);
    for (col, w) in [
        as_widget(gov.root()),
        as_widget(epp.root()),
        as_widget(freq.root()),
        as_widget(min_freq.root()),
        as_widget(cores.root()),
        as_widget(turbo.root()),
        as_widget(rapl.root()),
        as_widget(pl2.root()),
        as_widget(uv.root()),
    ]
    .into_iter()
    .enumerate()
    {
        prepare_tile(w);
        cpu_grid.attach(w, (col % 3) as i32, (col / 3) as i32, 1, 1);
    }
    cpu_page.append(&cpu_grid);

    // ---- Tab 2: GPU & Power (3 columns × 3 rows — uniform size) ----
    let gpu_page = GtkBox::new(Orientation::Vertical, 0);
    gpu_page.set_hexpand(true);
    gpu_page.set_vexpand(false);
    let gpu_grid = tab_grid(3);
    for (col, w) in [
        as_widget(gpu.root()),
        as_widget(igpu_min_s.root()),
        as_widget(igpu.root()),
        as_widget(nv.root()),
        as_widget(bat.root()),
        as_widget(dgpu_auto.root()),
        as_widget(epb.root()),
        as_widget(hwp.root()),
        as_widget(ee.root()),
    ]
    .into_iter()
    .enumerate()
    {
        prepare_tile(w);
        gpu_grid.attach(w, (col % 3) as i32, (col / 3) as i32, 1, 1);
    }
    gpu_page.append(&gpu_grid);

    // ---- Tab 3: Kernel & I/O (3 columns × 3 rows — uniform size) ----
    let storage_page = GtkBox::new(Orientation::Vertical, 0);
    storage_page.set_hexpand(true);
    storage_page.set_vexpand(false);
    let storage_grid = tab_grid(3);
    for (col, w) in [
        as_widget(aspm.root()),
        as_widget(sata.root()),
        as_widget(sched.root()),
        as_widget(wb.root()),
        as_widget(swap.root()),
        as_widget(nmi.root()),
        as_widget(usb.root()),
        as_widget(audio.root()),
        as_widget(wifi.root()),
    ]
    .into_iter()
    .enumerate()
    {
        prepare_tile(w);
        storage_grid.attach(w, (col % 3) as i32, (col / 3) as i32, 1, 1);
    }
    storage_page.append(&storage_grid);

    stack.add_named(&cpu_page, Some("cpu"));
    stack.add_named(&gpu_page, Some("gpu"));
    stack.add_named(&storage_page, Some("storage"));
    stack.set_visible_child_name("cpu");

    for (idx, btn) in tab_buttons.iter().enumerate() {
        let name = tab_specs[idx].1;
        let desc = tab_specs[idx].2;
        if idx == 0 {
            btn.add_css_class("custom-tab-active");
        }
        let stack_c = stack.clone();
        let buttons_c = tab_buttons.clone();
        let desc_c = tab_desc.clone();
        btn.connect_clicked(move |_| {
            stack_c.set_visible_child_name(name);
            desc_c.set_label(desc);
            for (i, b) in buttons_c.iter().enumerate() {
                if i == idx {
                    b.add_css_class("custom-tab-active");
                } else {
                    b.remove_css_class("custom-tab-active");
                }
            }
        });
    }

    body.append(&tabs_bar);
    body.append(&stack);

    // ---- Fixed footer: presets on the left, actions on the right ----
    let footer = GtkBox::new(Orientation::Horizontal, 8);
    footer.add_css_class("custom-footer");
    footer.set_halign(Align::Fill);
    footer.set_hexpand(true);
    footer.set_valign(Align::Center);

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
    set_preset_tooltip(&preset_dd, "Load a saved Custom Setup preset");
    preset_dd.add_css_class("preset-selector");
    preset_dd.set_hexpand(true);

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

    let reset_btn = Button::with_label("Reset");
    reset_btn.add_css_class("git-btn");
    reset_btn.set_tooltip_text(Some("Reset all Custom Setup controls to defaults"));
    let verify_btn = Button::with_label("Verify");
    verify_btn.add_css_class("git-btn");
    verify_btn.set_tooltip_text(Some(
        "Read back the saved profile from sysfs/MSR and verify every applied control",
    ));

    let footer_left = GtkBox::new(Orientation::Horizontal, 6);
    footer_left.set_hexpand(true);
    footer_left.set_valign(Align::Center);
    let footer_right = GtkBox::new(Orientation::Horizontal, 6);
    footer_right.set_valign(Align::Center);

    {
        let suppress = suppress_preset_reset.clone();
        let preset_dd = preset_dd.clone();
        let gov = gov.clone();
        let epp = epp.clone();
        let freq = freq.clone();
        let min_freq = min_freq.clone();
        let turbo = turbo.clone();
        let cores = cores.clone();
        let uv = uv.clone();
        let rapl = rapl.clone();
        let pl2 = pl2.clone();
        let epb = epb.clone();
        let hwp = hwp.clone();
        let ee = ee.clone();
        let gpu = gpu.clone();
        let igpu = igpu.clone();
        let igpu_min_s = igpu_min_s.clone();
        let nv = nv.clone();
        let bat = bat.clone();
        let dgpu_auto = dgpu_auto.clone();
        let aspm = aspm.clone();
        let sata = sata.clone();
        let sched = sched.clone();
        let usb = usb.clone();
        let audio = audio.clone();
        let wifi = wifi.clone();
        let wb = wb.clone();
        let swap = swap.clone();
        let nmi = nmi.clone();
        reset_btn.connect_clicked(move |_| {
            suppress.set(true);
            preset_dd.set_selected(0);
            gov.set_value(gov_default as f64);
            epp.set_value(epp_default as f64);
            freq.set_value(100.0);
            min_freq.set_value(20.0);
            turbo.set_active(true);
            cores.set_value(cores_ceiling as f64);
            uv.set_value(0.0);
            rapl.set_value(rapl_max);
            pl2.set_value(pl2_max);
            epb.set_value(9.0);
            hwp.set_active(false);
            ee.set_active(false);
            gpu.set_value(1.0);
            igpu.set_value(custom_gpu_target_mhz(
                GpuMode::Balanced,
                igpu_min,
                igpu_max,
            ) as f64);
            igpu_min_s.set_value(igpu_min as f64);
            nv.set_value(nv_max);
            bat.set_value(bat_default as f64);
            dgpu_auto.set_active(false);
            aspm.set_value(aspm_default as f64);
            sata.set_value(1.0);
            sched.set_value(sched_default as f64);
            usb.set_active(false);
            audio.set_active(true);
            wifi.set_active(false);
            wb.set_value(5000.0);
            swap.set_value(41.0);
            nmi.set_active(true);
            suppress.set(false);
        });
    }

    let apply_btn = Button::with_label("Apply");
    apply_btn.add_css_class("boost-btn-style");
    apply_btn.set_width_request(118);

    let govs_owned = gov_opts.clone();
    let epps_owned = epp_opts.clone();
    let aspms_owned = aspm_opts.clone();
    let scheds_owned = sched_opts.clone();
    let bat_opts_owned = bat_opts.clone();
    let has_nv_cfg = has_nv;
    let has_bat_lim = caps.has_charge_limit;
    let has_igpu_cfg = has_igpu;
    let has_pl2_cfg = has_pl2;
    let cpu_count = caps.cpu_count;

    let read_cfg: Rc<dyn Fn() -> CustomConfig> = Rc::new({
        let govs_owned = govs_owned.clone();
        let epps_owned = epps_owned.clone();
        let aspms_owned = aspms_owned.clone();
        let scheds_owned = scheds_owned.clone();
        let bat_opts_owned = bat_opts_owned.clone();
        let gov = gov.clone();
        let epp = epp.clone();
        let freq = freq.clone();
        let min_freq = min_freq.clone();
        let turbo = turbo.clone();
        let cores = cores.clone();
        let uv = uv.clone();
        let rapl = rapl.clone();
        let pl2 = pl2.clone();
        let epb = epb.clone();
        let hwp = hwp.clone();
        let ee = ee.clone();
        let gpu = gpu.clone();
        let igpu = igpu.clone();
        let igpu_min_s = igpu_min_s.clone();
        let nv = nv.clone();
        let bat = bat.clone();
        let dgpu_auto = dgpu_auto.clone();
        let aspm = aspm.clone();
        let sata = sata.clone();
        let sched = sched.clone();
        let usb = usb.clone();
        let audio = audio.clone();
        let wifi = wifi.clone();
        let wb = wb.clone();
        let swap = swap.clone();
        let nmi = nmi.clone();
        move || {
            let governor = if govs_owned.is_empty() {
                None
            } else {
                govs_owned.get(gov.index()).cloned()
            };
            let epp_val = if epps_owned.is_empty() {
                None
            } else {
                epps_owned.get(epp.index()).cloned()
            };
            let aspm_policy = if !aspm_available {
                None
            } else {
                aspms_owned.get(aspm.index()).cloned()
            };
            let io_scheduler = if scheds_owned.is_empty() {
                None
            } else {
                scheds_owned.get(sched.index()).cloned()
            };
            let gpu_mode = match gpu.index() {
                0 => GpuMode::LowPower,
                2 => GpuMode::HighPerformance,
                _ => GpuMode::Balanced,
            };
            let sata_alpm = SATA_VALS
                .get(sata.index())
                .copied()
                .unwrap_or("med_power_with_dipm")
                .to_string();
            let battery_charge_limit_pct = if has_bat_lim {
                bat_opts_owned
                    .get(bat.index())
                    .and_then(|(value, _)| *value)
            } else {
                None
            };
            let selected_cores = cores.value().round() as usize;
            let max_online_cores = if selected_cores >= cpu_count {
                0
            } else {
                selected_cores
            };
            CustomConfig {
                governor,
                epp: epp_val,
                max_freq_pct: freq.value().round() as u8,
                min_freq_pct: min_freq.value().round() as u8,
                turbo_enabled: turbo.is_active(),
                max_online_cores,
                undervolt_mv: if msr_ok {
                    -(uv.value().round() as i32)
                } else {
                    0
                },
                gpu_mode,
                aspm_policy,
                sata_alpm,
                usb_autosuspend: usb.is_active(),
                audio_power_save: audio.is_active(),
                wifi_power_save: wifi.is_active(),
                dirty_writeback_cs: (6500.0 - wb.value()).round().clamp(500.0, 6000.0) as u32,
                nmi_watchdog: nmi.is_active(),
                swappiness: (101.0 - swap.value()).round().clamp(1.0, 100.0) as u8,
                rapl_pl1_w: has_rapl.then(|| rapl.value().round() as u32),
                rapl_pl2_w: has_pl2_cfg.then(|| pl2.value().round() as u32),
                intel_gpu_max_mhz: has_igpu_cfg.then(|| igpu.value().round() as u32),
                intel_gpu_min_mhz: has_igpu_cfg.then(|| {
                    (igpu_min_s.value().round() as u32)
                        .min(igpu.value().round() as u32)
                        .clamp(igpu_min, igpu_max)
                }),
                nvidia_autosuspend: has_nvidia_pm.then(|| dgpu_auto.is_active()),
                nvidia_pl_w: has_nv_cfg.then(|| nv.value().round() as u32),
                battery_charge_limit_pct,
                intel_epb: has_epb.then(|| (15.0 - epb.value()).round().clamp(0.0, 15.0) as u8),
                io_scheduler,
                hwp_dynamic_boost: has_hwp_boost.then(|| hwp.is_active()),
                intel_energy_efficiency: has_energy_efficiency.then(|| ee.is_active()),
            }
            .clamped(cpu_count)
        }
    });

    // GPU Target presets also drive the fine-grained iGPU frequency slider.
    {
        let igpu = igpu.clone();
        gpu.connect_changed(move |idx| {
            if !has_igpu_cfg {
                return;
            }
            let mode = match idx.round() as i32 {
                0 => GpuMode::LowPower,
                2 => GpuMode::HighPerformance,
                _ => GpuMode::Balanced,
            };
            igpu.set_value(custom_gpu_target_mhz(mode, igpu_min, igpu_max) as f64);
        });
    }
    {
        let min_s = igpu_min_s.clone();
        igpu.connect_changed(move |maxv| {
            if min_s.value() > maxv {
                min_s.set_value(maxv);
            }
        });
    }
    {
        let max_s = igpu.clone();
        igpu_min_s.connect_changed(move |minv| {
            if minv > max_s.value() {
                max_s.set_value(minv);
            }
        });
    }

    // Selecting a saved preset loads all its fields into the UI widgets.
    {
        let presets_state = presets_state.clone();
        let suppress = suppress_preset_reset.clone();
        let preset_action_stack = preset_action_stack.clone();
        let gov = gov.clone();
        let epp = epp.clone();
        let freq = freq.clone();
        let min_freq = min_freq.clone();
        let turbo = turbo.clone();
        let cores = cores.clone();
        let uv = uv.clone();
        let rapl = rapl.clone();
        let pl2 = pl2.clone();
        let epb = epb.clone();
        let hwp = hwp.clone();
        let ee = ee.clone();
        let gpu = gpu.clone();
        let igpu = igpu.clone();
        let igpu_min_s = igpu_min_s.clone();
        let nv = nv.clone();
        let bat = bat.clone();
        let dgpu_auto = dgpu_auto.clone();
        let aspm = aspm.clone();
        let sata = sata.clone();
        let sched = sched.clone();
        let usb = usb.clone();
        let audio = audio.clone();
        let wifi = wifi.clone();
        let wb = wb.clone();
        let swap = swap.clone();
        let nmi = nmi.clone();
        let govs_owned = govs_owned.clone();
        let epps_owned = epps_owned.clone();
        let aspms_owned = aspms_owned.clone();
        let scheds_owned = scheds_owned.clone();
        let bat_opts_owned = bat_opts_owned.clone();
        preset_dd.connect_selected_notify(move |dd| {
            let sel = dd.selected();
            preset_action_stack.set_visible_child_name(if sel > 0 { "delete" } else { "save" });
            if sel == 0 {
                set_preset_tooltip(dd, "Load a saved Custom Setup preset");
                return;
            }
            let list = presets_state.borrow();
            let Some(preset) = list.get((sel - 1) as usize) else {
                return;
            };
            set_preset_tooltip(dd, &describe_preset(&preset.name, &preset.config));
            let cfg = &preset.config;

            suppress.set(true);
            gov.set_value(choice_index(&govs_owned, cfg.governor.as_deref(), gov_default) as f64);
            epp.set_value(choice_index(&epps_owned, cfg.epp.as_deref(), epp_default) as f64);
            freq.set_value(cfg.max_freq_pct as f64);
            min_freq.set_value(cfg.min_freq_pct as f64);
            turbo.set_active(cfg.turbo_enabled);
            let target_cores = if cfg.max_online_cores == 0 {
                cpu_count
            } else {
                let floor = cpu_count.clamp(1, 2);
                cfg.max_online_cores.clamp(floor, cpu_count.max(1))
            };
            cores.set_value(target_cores as f64);
            uv.set_value(
                (-cfg.undervolt_mv)
                    .clamp(0, -crate::backend::undervolt::MIN_UNDERVOLT_MV)
                    as f64,
            );
            rapl.set_value(cfg.rapl_pl1_w.map(|v| v as f64).unwrap_or(rapl_max));
            pl2.set_value(cfg.rapl_pl2_w.map(|v| v as f64).unwrap_or(pl2_max));
            epb.set_value((15 - cfg.intel_epb.unwrap_or(6).min(15)) as f64);
            hwp.set_active(cfg.hwp_dynamic_boost.unwrap_or(false));
            ee.set_active(cfg.intel_energy_efficiency.unwrap_or(false));
            gpu.set_value(match cfg.gpu_mode {
                GpuMode::LowPower => 0.0,
                GpuMode::Balanced => 1.0,
                GpuMode::HighPerformance => 2.0,
            });
            igpu.set_value(
                cfg.intel_gpu_max_mhz
                    .map(|v| v.clamp(igpu_min, igpu_max))
                    .unwrap_or_else(|| custom_gpu_target_mhz(cfg.gpu_mode, igpu_min, igpu_max))
                    as f64,
            );
            igpu_min_s.set_value(
                cfg.intel_gpu_min_mhz
                    .map(|v| v.clamp(igpu_min, igpu_max))
                    .unwrap_or(igpu_min) as f64,
            );
            nv.set_value(cfg.nvidia_pl_w.map(|v| v as f64).unwrap_or(nv_max));
            bat.set_value(
                battery_option_index(
                    cfg.battery_charge_limit_pct,
                    &bat_opts_owned,
                    bat_default,
                ) as f64,
            );
            dgpu_auto.set_active(cfg.nvidia_autosuspend.unwrap_or(false));
            aspm.set_value(choice_index(&aspms_owned, cfg.aspm_policy.as_deref(), aspm_default) as f64);
            sata.set_value(
                SATA_VALS
                    .iter()
                    .position(|&s| s == cfg.sata_alpm.as_str())
                    .unwrap_or(1) as f64,
            );
            sched.set_value(choice_index(&scheds_owned, cfg.io_scheduler.as_deref(), sched_default) as f64);
            usb.set_active(cfg.usb_autosuspend);
            audio.set_active(cfg.audio_power_save);
            wifi.set_active(cfg.wifi_power_save);
            wb.set_value((6500.0 - cfg.dirty_writeback_cs as f64).clamp(500.0, 6000.0));
            swap.set_value((101.0 - cfg.swappiness as f64).clamp(1.0, 100.0));
            nmi.set_active(cfg.nmi_watchdog);
            suppress.set(false);
        });
    }

    // Auto-clear selected preset back to "Presets..." whenever the user edits any control.
    let mark_dirty = {
        let sup = suppress_preset_reset.clone();
        let dd_w = preset_dd.downgrade();
        Rc::new(move || {
            if !sup.get() {
                if let Some(dd) = dd_w.upgrade() {
                    if dd.selected() != 0 {
                        dd.set_selected(0);
                    }
                    set_preset_tooltip(&dd, "Load a saved Custom Setup preset");
                }
            }
        })
    };
    for ctrl in [
        &gov, &epp, &freq, &min_freq, &cores, &uv, &epb, &rapl, &pl2, &gpu, &igpu, &igpu_min_s,
        &nv, &bat, &aspm, &sata, &sched, &wb, &swap,
    ] {
        let md = mark_dirty.clone();
        ctrl.connect_changed(move |_| md());
    }
    for ctrl in [&turbo, &hwp, &ee, &usb, &audio, &wifi, &nmi, &dgpu_auto] {
        let md = mark_dirty.clone();
        ctrl.connect_changed(move |_| md());
    }

    // Save current settings as a named preset.
    {
        let read_cfg = read_cfg.clone();
        let presets_state = presets_state.clone();
        let preset_dd = preset_dd.clone();
        save_preset_btn.connect_clicked(clone!(
            @weak preset_dd, @strong read_cfg, @strong presets_state => move |btn| {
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
    }

    // Delete currently selected preset.
    {
        let presets_state = presets_state.clone();
        let preset_dd = preset_dd.clone();
        del_preset_btn.connect_clicked(move |_| {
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
        });
    }

    {
        let read_cfg = read_cfg.clone();
        apply_btn.connect_clicked(move |_| {
            let cfg = read_cfg();
            if let Ok(mut mgr) = BackendManager::global().lock() {
                mgr.set_custom_config(cfg);
            }
            on_apply();
        });
    }

    verify_btn.connect_clicked(clone!(@weak verify_btn => move |_| {
        let parent = verify_btn.root().and_then(|r| r.downcast::<Window>().ok());
        open_verify_dialog(parent);
    }));

    // Unified compact top action row: Presets (fills left) + Save/Delete + Reset + Apply + Collapse.
    preset_dd.set_hexpand(true);
    preset_dd.set_width_request(120);
    preset_dd.add_css_class("custom-hdr-dd");
    save_preset_btn.set_css_classes(&["custom-hdr-btn"]);
    del_preset_btn.set_css_classes(&["custom-hdr-icon"]);
    reset_btn.set_css_classes(&["custom-hdr-btn"]);
    apply_btn.set_css_classes(&["custom-hdr-apply"]);
    apply_btn.set_width_request(96);

    header.append(&preset_dd);
    header.append(&preset_action_stack);
    header.append(&reset_btn);
    header.append(&apply_btn);
    header.append(&collapse_btn);

    panel.append(&header);
    panel.append(&body);

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::External)
        .vscrollbar_policy(PolicyType::Never)
        .propagate_natural_width(false)
        .propagate_natural_height(true)
        .min_content_width(0)
        .width_request(880)
        .margin_top(8)
        .hexpand(true)
        .vexpand(false)
        .child(&panel)
        .build();
    scroll.add_css_class("custom-inline-panel");
    if is_custom_active {
        scroll.add_css_class("custom-inline-panel-active");
    }
    scroll.set_overflow(gtk4::Overflow::Hidden);

    (scroll, active_badge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_summary_describes_effects() {
        let cfg = CustomConfig {
            governor: Some("powersave".to_string()),
            epp: Some("balance_power".to_string()),
            max_freq_pct: 70,
            turbo_enabled: false,
            gpu_mode: GpuMode::LowPower,
            rapl_pl1_w: Some(30),
            hwp_dynamic_boost: Some(false),
            intel_energy_efficiency: Some(true),
            ..Default::default()
        };
        let text = describe_preset("Silent Coding", &cfg);
        assert!(text.contains("Silent Coding"));
        assert!(text.contains("Max 70%"));
        assert!(text.contains("Turbo off"));
        assert!(text.contains("Governor powersave"));
        assert!(text.contains("EPP balance_power"));
        assert!(text.contains("GPU Low Power"));
        assert!(text.contains("PL1 30 W"));
        assert!(text.contains("Efficiency on"));
    }

    #[test]
    fn battery_option_index_maps_defaults_and_thresholds() {
        let standard = vec![
            (Some(60), "60%".to_string()),
            (Some(80), "80%".to_string()),
            (None, "(Default)".to_string()),
            (Some(100), "100%".to_string()),
        ];
        assert_eq!(battery_option_index(None, &standard, 2), 2);
        assert_eq!(battery_option_index(Some(60), &standard, 2), 0);
        assert_eq!(battery_option_index(Some(80), &standard, 2), 1);
        assert_eq!(battery_option_index(Some(100), &standard, 2), 3);
        assert_eq!(battery_option_index(Some(70), &standard, 2), 0);
        let conservation = vec![
            (Some(60), "60% (Conservation)".to_string()),
            (None, "(Default)".to_string()),
            (Some(100), "100%".to_string()),
        ];
        assert_eq!(battery_option_index(None, &conservation, 1), 1);
        assert_eq!(battery_option_index(Some(60), &conservation, 1), 0);
        assert_eq!(battery_option_index(Some(100), &conservation, 1), 2);
    }

    #[test]
    fn choice_tracks_are_ordered_save_to_performance() {
        let governors = vec!["performance".to_string(), "powersave".to_string()];
        let ordered = order_available(
            &governors,
            &["powersave", "conservative", "ondemand", "schedutil", "performance"],
        );
        assert_eq!(ordered, vec!["powersave", "performance"]);
        assert_eq!(default_choice_index(&ordered, "powersave"), 0);
        assert_eq!(choice_index(&ordered, Some("performance"), 0), 1);
        assert_eq!(choice_index(&ordered, None, 0), 0);

        let epp = vec![
            "default".to_string(),
            "performance".to_string(),
            "balance_performance".to_string(),
            "balance_power".to_string(),
            "power".to_string(),
        ];
        let ordered_epp = order_available(
            &epp,
            &[
                "power",
                "balance_power",
                "default",
                "balance_performance",
                "performance",
            ],
        );
        assert_eq!(
            ordered_epp,
            vec![
                "power",
                "balance_power",
                "default",
                "balance_performance",
                "performance"
            ]
        );
        assert_eq!(default_choice_index(&ordered_epp, "default"), 2);

        let aspm = vec![
            "default".to_string(),
            "performance".to_string(),
            "powersave".to_string(),
            "powersupersave".to_string(),
        ];
        let ordered_aspm =
            order_available(&aspm, &["powersupersave", "powersave", "default", "performance"]);
        assert_eq!(
            ordered_aspm,
            vec!["powersupersave", "powersave", "default", "performance"]
        );
    }

    #[test]
    fn custom_gpu_targets_match_apply_math() {
        assert_eq!(custom_gpu_target_mhz(GpuMode::LowPower, 350, 1150), 870);
        assert_eq!(custom_gpu_target_mhz(GpuMode::Balanced, 350, 1150), 1070);
        assert_eq!(custom_gpu_target_mhz(GpuMode::HighPerformance, 350, 1150), 1150);
    }
}
