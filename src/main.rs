use gtk4::prelude::*;
use gtk4::{Application, CssProvider, gdk};
use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

pub mod backend;
pub mod config;
pub mod ui;

fn running_process_matches(targets_csv: &str) -> Option<String> {
    let targets: Vec<String> = targets_csv
        .split(',')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if targets.is_empty() {
        return None;
    }
    let entries = std::fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid_str = name.to_string_lossy();
        if !pid_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) {
            let comm_l = comm.trim().to_lowercase();
            if targets.iter().any(|t| comm_l.contains(t)) {
                return Some(comm.trim().to_string());
            }
        }
    }
    None
}

fn print_cli_status() -> ExitCode {
    let hw = backend::HardwareManager::new();
    let caps = hw.probe();
    let bat = backend::battery::read_battery_info();
    let profile = config::load_profile();
    let gov = std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
        .unwrap_or_else(|_| "N/A".to_string());
    let epp = std::fs::read_to_string(
        "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference",
    )
    .unwrap_or_else(|_| "N/A".to_string());
    let online = std::fs::read_to_string("/sys/devices/system/cpu/online")
        .unwrap_or_else(|_| "N/A".to_string());

    println!("Power Axiom v{}", env!("CARGO_PKG_VERSION"));
    println!("  Profile  : {:?}", profile);
    println!(
        "  CPU      : {} ({} cores, online: {})",
        caps.scaling_driver.as_deref().unwrap_or("generic"),
        caps.cpu_count,
        online.trim()
    );
    println!("  Governor : {}  |  EPP: {}", gov.trim(), epp.trim());
    let pl1 = backend::hardware::current_rapl_pl1_w();
    let pl2 = backend::hardware::current_rapl_pl2_w();
    let nv = backend::hardware::current_nvidia_power_limit_w();
    if pl1.is_some() || pl2.is_some() || nv.is_some() {
        let mut parts: Vec<String> = Vec::new();
        if let Some(w) = pl1 {
            parts.push(format!("CPU PL1 {} W", w));
        }
        if let Some(w) = pl2 {
            parts.push(format!("PL2 {} W", w));
        }
        if let Some(w) = nv {
            parts.push(format!("NVIDIA limit {} W", w));
        }
        println!("  Limits   : {}", parts.join(" | "));
    }
    let aspm_policy = std::fs::read_to_string("/sys/module/pcie_aspm/parameters/policy")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(policy) = aspm_policy {
        let aspm_note = if config::load_aspm_status().as_deref() == Some("unsupported") {
            " (runtime write unsupported)"
        } else {
            ""
        };
        println!("  ASPM     : {}{}", policy, aspm_note);
    }
    if caps.has_msr_undervolt {
        let msr = config::load_msr_status().unwrap_or_else(|| "unchecked".to_string());
        println!("  MSR      : {} (undervolt MSR 0x150)", msr);
    }
    let mut pstate_parts: Vec<String> = Vec::new();
    if caps.has_hwp_dynamic_boost {
        if let Some(on) = backend::hardware::read_intel_pstate_toggle("hwp_dynamic_boost") {
            pstate_parts.push(format!("HWP boost {}", if on { "on" } else { "off" }));
        }
    }
    if caps.has_intel_energy_efficiency {
        if let Some(on) = backend::hardware::read_intel_pstate_toggle("energy_efficiency") {
            pstate_parts.push(format!(
                "Energy efficiency {}",
                if on { "on" } else { "off" }
            ));
        }
    }
    if !pstate_parts.is_empty() {
        println!("  P-State  : {}", pstate_parts.join(" | "));
    }
    if bat.present {
        println!(
            "  Battery  : {} {}% ({})  |  Health: {}%",
            if bat.on_ac { "AC" } else { "BAT" },
            bat.capacity_pct.unwrap_or(0),
            bat.status,
            bat.health_pct.map(|h| format!("{:.0}", h)).unwrap_or_else(|| "N/A".to_string())
        );
    } else {
        println!("  Battery  : Desktop / AC Power");
    }
    ExitCode::SUCCESS
}

fn run_cli_profile(name: &str) -> ExitCode {
    let profile = match name.trim().to_lowercase().as_str() {
        "ultrasave" | "ultra-save" | "ultra" => backend::Profile::UltraSave,
        "save" | "power-saver" | "saver" => backend::Profile::Save,
        "balanced" | "balance" => backend::Profile::Balanced,
        "performance" | "perf" => backend::Profile::Performance,
        "custom" => backend::Profile::Custom,
        other => {
            eprintln!(
                "Unknown profile '{}'. Valid options: ultrasave, save, balanced, performance, custom",
                other
            );
            return ExitCode::FAILURE;
        }
    };

    let hw = backend::HardwareManager::new();
    let custom = if profile != backend::Profile::Custom && backend::executor::is_root() {
        config::load_system_reapply_state()
            .map(|state| state.custom)
            .unwrap_or_else(config::load_custom_config)
    } else {
        config::load_custom_config()
    };
    println!("Applying {:?} profile...", profile);
    match backend::profiles::ProfileRegistry::apply_with_progress(
        profile,
        &hw,
        &custom,
        None,
        |done, total, label| {
            if total > 0 && done > 0 {
                println!("  [{}/{}] {}", done, total, label);
            } else {
                println!("  {}", label);
            }
        },
    ) {
        Ok(report) => {
            config::save_profile(profile);
            println!("\n{}", report.summary());
            ExitCode::SUCCESS
        }
        Err(backend::ApplyError::NeedsSudoPassword(msg)) => {
            eprintln!("Error: {}\nTip: run with `sudo pwraxiom --profile {}`.", msg, name);
            ExitCode::FAILURE
        }
        Err(backend::ApplyError::Conflict { message, .. }) => {
            backend::error_log::record(
                "Apply",
                &format!("Apply {:?} profile conflict: {}", profile, message),
            );
            eprintln!("Error: {}", message);
            ExitCode::FAILURE
        }
        Err(backend::ApplyError::Failed(msg)) => {
            backend::error_log::record(
                "Apply",
                &format!("Apply {:?} profile failed: {}", profile, msg),
            );
            eprintln!("Error: {}", msg);
            ExitCode::FAILURE
        }
    }
}

fn run_cli_verify() -> ExitCode {
    let hw = backend::HardwareManager::new();
    let caps = hw.probe();
    let (profile, custom) = if backend::executor::is_root() {
        match config::load_system_reapply_state() {
            Some(state) => (state.profile, state.custom),
            None => {
                eprintln!(
                    "No saved reapply state found. Run `pwraxiom --verify` as your desktop user to verify your profile."
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        (config::load_profile(), config::load_custom_config())
    };
    let ppd_active = caps
        .active_daemons
        .iter()
        .any(|d| d == "power-profiles-daemon");
    let daemon_applied =
        ppd_active && caps.has_powerprofilesctl && profile != backend::Profile::Custom;
    println!("Verifying saved profile {:?}...", profile);
    let items = backend::profiles::verify_profile(profile, &caps, &custom, daemon_applied);
    let mut ok = 0usize;
    let mut mismatches = 0usize;
    let mut skipped = 0usize;
    for item in &items {
        match &item.status {
            backend::profiles::VerifyStatus::Ok => {
                ok += 1;
                println!("  ✓ {} — {}", item.subsystem, item.actual);
            }
            backend::profiles::VerifyStatus::Mismatch(detail) => {
                mismatches += 1;
                let suffix = if detail.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", detail)
                };
                println!(
                    "  ✗ {} — expected {}, got {}{}",
                    item.subsystem, item.expected, item.actual, suffix
                );
            }
            backend::profiles::VerifyStatus::Skipped(reason) => {
                skipped += 1;
                println!("  – {} — skipped ({})", item.subsystem, reason);
            }
        }
    }
    println!(
        "\nSummary: {} verified, {} mismatch(es), {} skipped.",
        ok, mismatches, skipped
    );
    if mismatches == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run_msr_probe() -> ExitCode {
    let status = backend::undervolt::probe();
    println!("Intel MSR 0x150 OC mailbox: {}", status.as_key());
    println!("  {}", status.message());
    match status {
        backend::undervolt::MsrStatus::Available => {
            let _ = config::save_msr_status("available");
            match backend::undervolt::read_offsets() {
                Ok((core, cache)) => {
                    println!("  Current offsets: core {} mV, cache {} mV", core, cache);
                }
                Err(err) => println!("  Could not read current offsets: {}", err),
            }
            ExitCode::SUCCESS
        }
        backend::undervolt::MsrStatus::Locked(_) => {
            let _ = config::save_msr_status("locked");
            ExitCode::FAILURE
        }
        backend::undervolt::MsrStatus::Unsupported(_) => {
            let _ = config::save_msr_status("unsupported");
            ExitCode::FAILURE
        }
        backend::undervolt::MsrStatus::NoPermission(_) => {
            println!("  Run `sudo pwraxiom --msr-probe` to test the MSR mailbox as root.");
            ExitCode::FAILURE
        }
    }
}

fn run_msr_undervolt(mv: i32) -> ExitCode {
    if !(backend::undervolt::MIN_UNDERVOLT_MV..=backend::undervolt::MAX_UNDERVOLT_MV).contains(&mv)
    {
        eprintln!(
            "Error: undervolt offset {} mV is outside the safe range ({}..={} mV)",
            mv,
            backend::undervolt::MIN_UNDERVOLT_MV,
            backend::undervolt::MAX_UNDERVOLT_MV
        );
        return ExitCode::FAILURE;
    }
    match backend::undervolt::apply_undervolt(mv) {
        Ok(()) => {
            let _ = config::save_msr_status("available");
            match backend::undervolt::read_offsets() {
                Ok((core, cache)) => {
                    println!(
                        "Applied Intel MSR undervolt: core {} mV, cache {} mV (verified readback).",
                        core, cache
                    );
                }
                Err(err) => {
                    println!("Applied Intel MSR undervolt ({} mV); readback failed: {}", mv, err);
                }
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            match &err {
                backend::undervolt::MsrError::Locked(_) => {
                    let _ = config::save_msr_status("locked");
                }
                backend::undervolt::MsrError::Unsupported(_)
                | backend::undervolt::MsrError::Io(_) => {
                    let _ = config::save_msr_status("unsupported");
                }
                _ => {}
            }
            let msg = format!("Intel MSR undervolt ({} mV) failed: {}", mv, err);
            backend::error_log::record("MSR", &msg);
            eprintln!("Error: {}", err);
            ExitCode::FAILURE
        }
    }
}

fn run_reapply() -> ExitCode {
    let hw = backend::HardwareManager::new();
    let (profile, custom) = if backend::executor::is_root() {
        match config::load_system_reapply_state() {
            Some(state) => (state.profile, state.custom),
            None => {
                println!("[pwraxiom-reapply] No saved reapply state; nothing to do.");
                return ExitCode::SUCCESS;
            }
        }
    } else {
        (config::load_profile(), config::load_custom_config())
    };
    if profile == backend::Profile::Custom && custom.undervolt_mv < 0 {
        for candidate in ["/sbin/modprobe", "/usr/sbin/modprobe", "modprobe"] {
            if backend::executor::execute_command(candidate, &["msr"]).is_ok() {
                break;
            }
        }
    }
    println!("[pwraxiom-reapply] Reapplying saved {:?} profile...", profile);
    match backend::profiles::ProfileRegistry::apply(profile, &hw, &custom, None) {
        Ok(report) => {
            println!("{}", report.summary());
            ExitCode::SUCCESS
        }
        Err(backend::ApplyError::NeedsSudoPassword(msg)) => {
            backend::error_log::record("Reapply", &msg);
            eprintln!("[pwraxiom-reapply] Error: {} (run as root)", msg);
            ExitCode::FAILURE
        }
        Err(backend::ApplyError::Conflict { message, .. }) => {
            backend::error_log::record("Reapply", &message);
            eprintln!("[pwraxiom-reapply] Error: {}", message);
            ExitCode::FAILURE
        }
        Err(backend::ApplyError::Failed(msg)) => {
            backend::error_log::record("Reapply", &msg);
            eprintln!("[pwraxiom-reapply] Error: {}", msg);
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        "Power Axiom v{} — Linux Power Management & Monitoring",
        env!("CARGO_PKG_VERSION")
    );
    println!();
    println!("Usage:");
    println!("  pwraxiom                    Launch the GTK4 graphical interface");
    println!("  pwraxiom --status           Print live CPU, governor, EPP & battery status");
    println!("  pwraxiom --profile <name>   Apply profile headlessly");
    println!("                              (ultrasave | save | balanced | performance | custom)");
    println!("  pwraxiom --verify           Read back and verify the saved profile settings");
    println!("  pwraxiom --reapply          Reapply the saved profile (used after suspend/boot)");
    println!("  pwraxiom --msr-probe        Probe Intel MSR 0x150 undervolting (run as root)");
    println!("  pwraxiom --msr-undervolt <mV>  Apply Intel MSR undervolt (-70..0 mV, root)");
    println!("  pwraxiom --daemon           Run ultra-lightweight background monitor");
    println!("  pwraxiom --help             Show this help message");
}

fn current_ppd_profile() -> Option<String> {
    backend::executor::execute_command("powerprofilesctl", &["get"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Ultra-lightweight headless background daemon (`pwraxiom --daemon`).
/// Does NOT initialize GTK4; monitors AC/Battery transitions, threshold auto-switching,
/// per-app performance boost (and restores the previous profile when the app exits),
/// runaway CPU processes, and CPU/GPU thermals.
fn run_daemon() -> ExitCode {
    println!("[pwraxiom-daemon] Started ultra-lightweight background monitor.");
    let hw = backend::HardwareManager::new();
    let caps = hw.probe();
    let (initial, initial_err) = config::load_automation_detailed();
    let mut last_config_error: Option<String> = None;
    if let Some(err) = initial_err {
        backend::error_log::record("Config", &err);
        eprintln!("[pwraxiom-daemon] {}", err);
        last_config_error = Some(err);
    }
    let mut watchdog = backend::ProcessWatchdog::new(initial.guardian_cpu_pct as f64, 30, 300);
    watchdog.set_memory_threshold(initial.guardian_ram_pct as f64);
    watchdog.set_gpu_threshold(initial.guardian_gpu_pct as f64);
    let mut thermal = backend::ThermalGuard::new(initial.guardian_temp_c as f64, 30, 300);
    let notify_hub = backend::notify::NotificationHub::start();
    let mut last_target: Option<String> = current_ppd_profile();
    let mut per_app_active = false;
    let mut restore_pending = false;
    let mut pre_boost_target: Option<String> = None;
    let mut last_ppd_error: Option<String> = None;
    let mut warned_no_ppd = false;
    let mut loop_tick: u64 = 0;

    loop {
        let (auto, cfg_err) = config::load_automation_detailed();
        if let Some(err) = cfg_err {
            if last_config_error.as_deref() != Some(err.as_str()) {
                backend::error_log::record("Config", &err);
                eprintln!("[pwraxiom-daemon] {}", err);
                last_config_error = Some(err);
            }
        } else {
            last_config_error = None;
        }
        watchdog.set_cpu_threshold(auto.guardian_cpu_pct as f64);
        watchdog.set_memory_threshold(auto.guardian_ram_pct as f64);
        watchdog.set_gpu_threshold(auto.guardian_gpu_pct as f64);
        thermal.set_threshold(auto.guardian_temp_c as f64);
        let bat = backend::battery::read_battery_info();

        let ppd_running = caps
            .active_daemons
            .iter()
            .any(|d| d == "power-profiles-daemon");
        if (!caps.has_powerprofilesctl || !ppd_running)
            && !warned_no_ppd
            && (auto.auto_battery_enabled || auto.per_app_enabled)
        {
            let msg = if !caps.has_powerprofilesctl {
                "powerprofilesctl not found; automatic profile switching and per-app boost are disabled."
            } else {
                "power-profiles-daemon is not running; automatic PPD switching and per-app boost are disabled."
            };
            eprintln!("[pwraxiom-daemon] {}", msg);
            backend::error_log::record("Daemon", msg);
            warned_no_ppd = true;
        }

        if caps.has_powerprofilesctl && ppd_running {
            let auto_target = if auto.auto_battery_enabled && bat.present {
                let pct = bat.capacity_pct.unwrap_or(100);
                Some(if bat.on_ac {
                    auto.ac_profile.clone()
                } else if pct <= auto.battery_threshold_pct {
                    auto.low_battery_profile.clone()
                } else {
                    auto.battery_profile.clone()
                })
            } else {
                None
            };
            let app_match = if auto.per_app_enabled {
                running_process_matches(&auto.per_app_list)
            } else {
                None
            };
            let mut desired: Option<String> = None;
            if let Some(app_name) = app_match {
                if !per_app_active {
                    pre_boost_target = last_target
                        .clone()
                        .or_else(current_ppd_profile)
                        .or_else(|| Some(config::load_profile().ppd_target().to_string()));
                    per_app_active = true;
                    println!("[pwraxiom-daemon] Per-app boost triggered by '{}'", app_name);
                }
                desired = Some("performance".to_string());
            } else if per_app_active {
                let restore = auto_target
                    .clone()
                    .or_else(|| pre_boost_target.clone())
                    .unwrap_or_else(|| config::load_profile().ppd_target().to_string());
                desired = Some(restore);
                restore_pending = true;
            } else if let Some(target) = auto_target {
                desired = Some(target);
            }

            if let Some(target) = desired {
                if last_target.as_deref() != Some(target.as_str()) {
                    match backend::executor::execute_command(
                        "powerprofilesctl",
                        &["set", &target],
                    ) {
                        Ok(_) => {
                            println!("[pwraxiom-daemon] Switched PPD → {}", target);
                            last_target = Some(target.clone());
                            last_ppd_error = None;
                            if restore_pending {
                                println!(
                                    "[pwraxiom-daemon] Per-app boost ended; restored PPD → {}",
                                    target
                                );
                                per_app_active = false;
                                restore_pending = false;
                                pre_boost_target = None;
                            }
                        }
                        Err(err) => {
                            let msg = format!("Failed to set PPD profile '{}': {}", target, err);
                            if last_ppd_error.as_deref() != Some(msg.as_str()) {
                                eprintln!("[pwraxiom-daemon] {}", msg);
                                backend::error_log::record("Daemon", &msg);
                                last_ppd_error = Some(msg);
                            }
                        }
                    }
                } else if restore_pending {
                    println!(
                        "[pwraxiom-daemon] Per-app boost ended; PPD already at '{}'",
                        target
                    );
                    per_app_active = false;
                    restore_pending = false;
                    pre_boost_target = None;
                }
            }
        }

        let (alerts, top_usage) = watchdog.check_with_top(caps.cpu_count);
        for alert in alerts {
            backend::usage_history::record_alert(&alert);
            let detail = match &alert.kind {
                backend::AlertKind::Cpu {
                    usage_pct,
                    total_pct,
                } => format!("{:.1}% single-core ({:.1}% total)", usage_pct, total_pct),
                backend::AlertKind::Memory {
                    pct_of_ram,
                    rss_mb,
                } => format!("{:.1}% RAM ({:.0} MB)", pct_of_ram, rss_mb),
                backend::AlertKind::Gpu { usage_pct, mem_pct } => {
                    format!("{:.0}% GPU (mem {:.0}%)", usage_pct, mem_pct)
                }
            };
            println!(
                "[pwraxiom-daemon] High resource alert: {} (PID {}) {} for {}s",
                alert.name, alert.pid, detail, alert.duration_secs
            );
            if auto.notifications_enabled {
                notify_hub.notify_process_alert(&alert);
            }
        }
        if loop_tick > 0 && loop_tick.is_multiple_of(30) {
            for usage in &top_usage {
                backend::usage_history::record_usage(usage);
            }
        }

        if let Some(alert) = thermal.check() {
            println!(
                "[pwraxiom-daemon] Thermal alert: {} {:.0}°C (sensor: {}) for {}s",
                alert.source.label(),
                alert.temp_c,
                alert.sensor,
                alert.duration_secs
            );
            if auto.notifications_enabled {
                notify_hub.notify_thermal_alert(&alert);
            }
        }

        loop_tick = loop_tick.wrapping_add(1);
        std::thread::sleep(Duration::from_secs(10));
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--status") {
        return print_cli_status();
    }
    if let Some(pos) = args.iter().position(|a| a == "--profile") {
        if let Some(name) = args.get(pos + 1) {
            return run_cli_profile(name);
        } else {
            eprintln!("Error: missing profile name after --profile");
            return ExitCode::FAILURE;
        }
    }
    if args.iter().any(|a| a == "--verify") {
        return run_cli_verify();
    }
    if args.iter().any(|a| a == "--reapply") {
        return run_reapply();
    }
    if args.iter().any(|a| a == "--msr-probe") {
        return run_msr_probe();
    }
    if let Some(pos) = args.iter().position(|a| a == "--msr-undervolt") {
        if let Some(raw) = args.get(pos + 1) {
            match raw.trim().parse::<i32>() {
                Ok(mv) => return run_msr_undervolt(mv),
                Err(_) => {
                    eprintln!("Error: invalid mV value '{}' after --msr-undervolt", raw);
                    return ExitCode::FAILURE;
                }
            }
        } else {
            eprintln!("Error: missing mV value after --msr-undervolt");
            return ExitCode::FAILURE;
        }
    }
    if args.iter().any(|a| a == "--daemon") {
        return run_daemon();
    }

    println!("Probing hardware sensors...");
    let receiver = Rc::new(RefCell::new(Some(
        ui::dashboard::init_and_start_hardware_polling(),
    )));
    println!("Hardware probe initialized. Starting GUI...");

    let window_slot: Rc<RefCell<Option<gtk4::ApplicationWindow>>> =
        Rc::new(RefCell::new(None));

    let app = Application::builder()
        .application_id("com.pwraxiom.monitor")
        .build();

    app.connect_startup(|_| {
        gtk4::Window::set_default_icon_name("pwraxiom");
        let provider = CssProvider::new();
        provider.load_from_data(include_str!("ui/style.css"));
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        ui::tray::init();
    });

    app.connect_activate(move |app| {
        let has_window = window_slot.borrow().as_ref().is_some();
        if has_window {
            ui::tray::present_window();
            return;
        }

        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Power Axiom")
            .default_width(908)
            .resizable(false)
            .build();
        window.set_size_request(908, -1);
        window.set_icon_name(Some("pwraxiom"));

        let rx = receiver.borrow_mut().take().expect("App activated twice?");

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        // Compact floating utility panel: hugs natural height so toggling Customize
        // expands and collapses the window smoothly without dead empty space.
        root_box.set_halign(gtk4::Align::Center);
        root_box.set_valign(gtk4::Align::Start);
        root_box.set_width_request(880);
        root_box.set_hexpand(false);
        root_box.set_vexpand(false);
        root_box.set_margin_top(8);
        root_box.set_margin_bottom(10);
        root_box.set_margin_start(14);
        root_box.set_margin_end(14);

        let dashboard_widget = ui::dashboard::create(rx);
        root_box.append(&dashboard_widget);

        let controls_widget = ui::controls::create();
        root_box.append(&controls_widget);

        // No outer ScrolledWindow: the UI is compact and responsive to fit cleanly
        // without spawning unwanted vertical or horizontal scrollbars.
        window.set_child(Some(&root_box));
        ui::dashboard::load_saved_theme();
        window.connect_is_active_notify(|w| {
            ui::dashboard::set_gui_active(w.is_active() && w.is_visible());
        });
        window.connect_visible_notify(|w| {
            ui::dashboard::set_gui_active(w.is_active() && w.is_visible());
        });
        window.connect_close_request(|win| {
            if ui::tray::should_hide_on_close() {
                win.set_visible(false);
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        ui::tray::register_window(&window);
        window_slot.borrow_mut().replace(window.clone());
        window.present();
    });

    app.run();
    ExitCode::SUCCESS
}
