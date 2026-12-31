use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, FlowBox, Label, Orientation, ProgressBar, SelectionMode,
    Spinner, Window,
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use gatherer::platform::{
    CpuDynamicInfoExt, CpuInfo, CpuInfoExt, CpuStaticInfoExt, FanInfoExt, FansInfo, FansInfoExt,
    GpuDynamicInfoExt, GpuInfo, GpuInfoExt, GpuStaticInfoExt, Processes, ProcessesExt,
};

use crate::ui::settings;

/// Tracks whether the main window is active and visible so background polling
/// and UI redraws can be throttled while the window is hidden or minimized.
static GUI_ACTIVE: AtomicBool = AtomicBool::new(true);

pub fn set_gui_active(active: bool) {
    GUI_ACTIVE.store(active, Ordering::Relaxed);
}

#[derive(Debug, Default, Clone)]
pub struct SystemSnapshot {
    pub cpu_name: String,
    pub cpu_usage: f64,
    pub cpu_temp: Option<f64>,
    pub cpu_power_w: f64,
    pub cpu_freq_ghz: f64,
    pub cores_usage: Vec<f64>,
    pub cores_freq: Vec<f64>,
    pub fan_rpm: Option<u64>,
    pub mem_used_gb: f64,
    pub mem_total_gb: f64,
    pub mem_cache_gb: f64,
    pub mem_swap_used_gb: f64,
    pub gpus: Vec<GpuSnapshot>,
    pub system_total_power_w: f64,
    pub system_power_estimated: bool,
    pub system_power_source: String,
    pub system_avg_temp_c: f64,
    pub battery: crate::backend::BatteryInfo,
}

#[derive(Debug, Default, Clone)]
pub struct GpuSnapshot {
    pub name: String,
    pub is_integrated: bool,
    pub util: f64,
    pub pwr_w: f64,
    pub temp_c: f64,
    pub freq_mhz: f64,
    pub vram_used_gb: f64,
    pub vram_total_gb: f64,
}

struct VisualState {
    pub cpu_usage: f64,
    pub mem_fraction: f64,
    pub gpus_util: Vec<f64>,
}

struct HardwareSupplement {
    cpu_rapl: Option<(PathBuf, Option<u64>)>,
    sys_rapl: Option<(PathBuf, Option<u64>)>,
    hwmon_cpu: Option<PathBuf>,
    bat_path: Option<PathBuf>,
    last_cpu_energy: u64,
    last_sys_energy: u64,
    last_time: Instant,
}

struct PowerPoll {
    cpu_w: f64,
    sys_w: f64,
    source: &'static str,
}

impl HardwareSupplement {
    fn new() -> Self {
        let mut cpu_rapl = None;
        let mut sys_rapl = None;
        let mut hwmon_cpu = None;
        let mut bat_path = None;

        for (p, name) in crate::backend::hardware::powercap_entries() {
            let name_lower = name.to_lowercase();
            let energy_path = p.join("energy_uj");
            if !energy_path.exists() {
                continue;
            }
            let max_range = std::fs::read_to_string(p.join("max_energy_range_uj"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());

            if name_lower.starts_with("package") && cpu_rapl.is_none() {
                cpu_rapl = Some((energy_path, max_range));
            } else if (name_lower.contains("psys") || name_lower.contains("platform"))
                && sys_rapl.is_none()
            {
                sys_rapl = Some((energy_path, max_range));
            }
        }

        if let Ok(entries) = std::fs::read_dir("/sys/class/hwmon") {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Ok(name) = std::fs::read_to_string(p.join("name")) {
                    let nl = name.trim().to_lowercase();
                    if nl.contains("zenpower")
                        || nl.contains("coretemp")
                        || nl.contains("k10temp")
                        || nl.contains("amd_energy")
                        || nl.contains("cpu")
                    {
                        if p.join("power1_average").exists() {
                            hwmon_cpu = Some(p.join("power1_average"));
                        } else if p.join("power1_input").exists() {
                            hwmon_cpu = Some(p.join("power1_input"));
                        }
                    }
                }
            }
        }

        if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Ok(typ) = std::fs::read_to_string(p.join("type")) {
                    if typ.trim().to_lowercase() == "battery"
                        && (p.join("power_now").exists()
                            || (p.join("current_now").exists() && p.join("voltage_now").exists()))
                        {
                            bat_path = Some(p);
                            break;
                        }
                }
            }
        }

        Self {
            cpu_rapl,
            sys_rapl,
            hwmon_cpu,
            bat_path,
            last_cpu_energy: 0,
            last_sys_energy: 0,
            last_time: Instant::now(),
        }
    }

    fn read_energy_delta(
        entry: &Option<(PathBuf, Option<u64>)>,
        last_energy: &mut u64,
        elapsed: f64,
    ) -> f64 {
        if let Some((p, max_range)) = entry {
            if let Ok(val) = std::fs::read_to_string(p) {
                if let Ok(energy) = val.trim().parse::<u64>() {
                    let mut pwr = 0.0;
                    if elapsed > 0.05 && *last_energy > 0 {
                        let delta = if energy >= *last_energy {
                            energy - *last_energy
                        } else if let Some(max_u) = max_range {
                            // Handle RAPL counter wrap-around safely.
                            max_u.saturating_sub(*last_energy).saturating_add(energy)
                        } else {
                            0
                        };
                        if delta > 0 {
                            pwr = (delta as f64 / 1_000_000.0) / elapsed;
                        }
                    }
                    *last_energy = energy;
                    if pwr > 0.1 && pwr < 500.0 {
                        return pwr;
                    }
                }
            }
        }
        0.0
    }

    fn poll_power(&mut self) -> PowerPoll {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_time).as_secs_f64();

        let mut cpu_pwr =
            Self::read_energy_delta(&self.cpu_rapl, &mut self.last_cpu_energy, elapsed);
        let mut sys_pwr =
            Self::read_energy_delta(&self.sys_rapl, &mut self.last_sys_energy, elapsed);
        let mut source: &'static str = if sys_pwr > 0.1 { "PSYS" } else { "" };

        self.last_time = now;

        if cpu_pwr == 0.0 {
            if let Some(p) = &self.hwmon_cpu {
                if let Ok(val) = std::fs::read_to_string(p) {
                    if let Ok(uw) = val.trim().parse::<f64>() {
                        let pwr = uw / 1_000_000.0;
                        if pwr > 0.1 && pwr < 500.0 {
                            cpu_pwr = pwr;
                        }
                    }
                }
            }
        }

        // Battery power is only a valid proxy for system draw while discharging.
        // On AC, power_now/current_now report charging power (not system power),
        // so never use it there.
        if sys_pwr == 0.0 {
            if let Some(p) = &self.bat_path {
                let discharging = std::fs::read_to_string(p.join("status"))
                    .map(|s| s.trim().eq_ignore_ascii_case("discharging"))
                    .unwrap_or(false);
                if discharging {
                    if let Ok(val) = std::fs::read_to_string(p.join("power_now")) {
                        if let Ok(uw) = val.trim().parse::<f64>() {
                            let w = (uw / 1_000_000.0).abs();
                            if w > 0.1 && w < 500.0 {
                                sys_pwr = w;
                                source = "Battery";
                            }
                        }
                    } else if let (Ok(i), Ok(v)) = (
                        std::fs::read_to_string(p.join("current_now")),
                        std::fs::read_to_string(p.join("voltage_now")),
                    ) {
                        if let (Ok(ua), Ok(uv)) = (i.trim().parse::<f64>(), v.trim().parse::<f64>()) {
                            let w = ((ua * uv) / 1_000_000_000_000.0).abs();
                            if w > 0.1 && w < 500.0 {
                                sys_pwr = w;
                                source = "Battery";
                            }
                        }
                    }
                }
            }
        }

        PowerPoll {
            cpu_w: cpu_pwr,
            sys_w: sys_pwr,
            source,
        }
    }

    fn read_core_freqs(&self, cores: usize) -> Vec<f64> {
        (0..cores)
            .map(|i| {
                let path = format!("/sys/devices/system/cpu/cpu{}/cpufreq/scaling_cur_freq", i);
                std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .map(|khz| khz / 1_000_000.0)
                    .unwrap_or(0.0)
            })
            .collect()
    }
}

#[derive(Default, Clone, Copy)]
struct CpuTimes {
    total: u64,
    idle: u64,
}

impl CpuTimes {
    fn from_line(line: &str) -> Option<Self> {
        let mut parts = line.split_whitespace();
        let _label = parts.next()?;
        let user: u64 = parts.next()?.parse().ok()?;
        let nice: u64 = parts.next()?.parse().ok()?;
        let system: u64 = parts.next()?.parse().ok()?;
        let idle: u64 = parts.next()?.parse().ok()?;
        let iowait: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let irq: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let softirq: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let steal: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let total = user + nice + system + idle + iowait + irq + softirq + steal;
        Some(Self {
            total,
            idle: idle + iowait,
        })
    }

    fn usage_since(self, prev: Self) -> f64 {
        let dt = self.total.saturating_sub(prev.total);
        if dt == 0 {
            return 0.0;
        }
        let di = self.idle.saturating_sub(prev.idle);
        let busy = dt.saturating_sub(di);
        ((busy as f64 / dt as f64) * 100.0).clamp(0.0, 100.0)
    }
}

/// Computes exact, instantaneous total and per-core CPU utilization directly
/// from `/proc/stat`, aligned by core index (`cpu0`, `cpu1`, ...).
struct ProcStatTracker {
    prev_total: Option<CpuTimes>,
    prev_cores: Vec<Option<CpuTimes>>,
}

impl ProcStatTracker {
    fn new() -> Self {
        Self {
            prev_total: None,
            prev_cores: Vec::new(),
        }
    }

    fn sample(&mut self, num_cores: usize) -> (f64, Vec<f64>) {
        if self.prev_cores.len() < num_cores {
            self.prev_cores.resize(num_cores, None);
        }
        let mut total_usage = 0.0;
        let mut cores_usage = vec![0.0; num_cores];

        if let Ok(content) = std::fs::read_to_string("/proc/stat") {
            for line in content.lines() {
                if line.starts_with("cpu ") {
                    if let Some(curr) = CpuTimes::from_line(line) {
                        if let Some(prev) = self.prev_total {
                            total_usage = curr.usage_since(prev);
                        }
                        self.prev_total = Some(curr);
                    }
                } else if let Some(rest) = line.strip_prefix("cpu") {
                    if let Some((idx_str, _)) = rest.split_once(' ') {
                        if let Ok(idx) = idx_str.parse::<usize>() {
                            if idx < num_cores {
                                if let Some(curr) = CpuTimes::from_line(line) {
                                    if let Some(prev) = self.prev_cores[idx] {
                                        cores_usage[idx] = curr.usage_since(prev);
                                    }
                                    self.prev_cores[idx] = Some(curr);
                                }
                            }
                        }
                    }
                }
            }
        }

        (total_usage, cores_usage)
    }
}

fn shorten_gpu_name(name: &str) -> String {
    let lower = name.to_lowercase();
    if lower.contains("cavelake") || lower.contains("coffeelake") || lower.contains("uhd 630") {
        return "UHD 630".to_string();
    }
    name.replace("Intel(R)", "")
        .replace("UHD Graphics", "UHD")
        .replace("AMD Radeon Graphics", "AMD Radeon")
        .replace("NVIDIA GeForce", "NVIDIA")
        .replace("Laptop GPU", "")
        .trim()
        .to_string()
}

pub fn init_and_start_hardware_polling() -> mpsc::Receiver<SystemSnapshot> {
    let (tx, rx) = mpsc::channel();

    thread::spawn(move || {
        let mut processes = Processes::new();
        let mut cpu = CpuInfo::new();
        let mut fans = FansInfo::new();
        let mut hw_sup = HardwareSupplement::new();
        let mut gpu = GpuInfo::new();

        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            cpu.refresh_static_info_cache();
            gpu.refresh_gpu_list();
            gpu.refresh_static_info_cache();
        }));

        let mut proc_stat = ProcStatTracker::new();
        let mut proc_refresh_tick: u32 = 0;
        loop {
            let pool_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if proc_refresh_tick.is_multiple_of(8) {
                    processes.refresh_cache();
                }
                proc_refresh_tick = proc_refresh_tick.wrapping_add(1);
                cpu.refresh_dynamic_info_cache(&processes);

                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    gpu.refresh_dynamic_info_cache(&mut processes);
                }));

                fans.refresh_cache();

                let mut snap = SystemSnapshot::default();

                if let Ok(content) = std::fs::read_to_string("/proc/meminfo") {
                    let mut total = 0.0;
                    let mut free = 0.0;
                    let mut buffers = 0.0;
                    let mut cached = 0.0;
                    let mut swap_total = 0.0;
                    let mut swap_free = 0.0;
                    for line in content.lines() {
                        let p: Vec<&str> = line.split_whitespace().collect();
                        if p.len() < 2 {
                            continue;
                        }
                        let v = p[1].parse::<f64>().unwrap_or(0.0) / 1_048_576.0;
                        match p[0] {
                            "MemTotal:" => total = v,
                            "MemFree:" => free = v,
                            "Buffers:" => buffers = v,
                            "Cached:" | "SReclaimable:" => cached += v,
                            "SwapTotal:" => swap_total = v,
                            "SwapFree:" => swap_free = v,
                            _ => {}
                        }
                    }
                    snap.mem_total_gb = total;
                    snap.mem_used_gb = (total - free - buffers - cached).max(0.0);
                    snap.mem_cache_gb = (buffers + cached).max(0.0);
                    snap.mem_swap_used_gb = (swap_total - swap_free).max(0.0);
                }

                let c_stat = cpu.static_info();
                let c_dyn = cpu.dynamic_info();

                snap.cpu_name = c_stat.name().to_string();
                snap.cpu_temp = c_dyn.temperature().map(|t| t as f64);

                let power_poll = hw_sup.poll_power();
                let cpu_pwr = power_poll.cpu_w;
                snap.cpu_power_w = cpu_pwr;

                let num_cores = std::fs::read_to_string("/sys/devices/system/cpu/possible")
                    .ok()
                    .and_then(|s| {
                        s.trim()
                            .split('-')
                            .next_back()
                            .unwrap_or("0")
                            .parse::<usize>()
                            .ok()
                    })
                    .map(|n| n + 1)
                    .unwrap_or_else(|| c_stat.logical_cpu_count() as usize);

                let (exact_cpu_usage, exact_cores_usage) = proc_stat.sample(num_cores);
                snap.cpu_usage = exact_cpu_usage;
                snap.cores_usage = exact_cores_usage;
                snap.cores_freq = hw_sup.read_core_freqs(num_cores);

                let online_freqs: Vec<f64> = snap
                    .cores_freq
                    .iter()
                    .copied()
                    .filter(|&f| f > 0.0)
                    .collect();
                snap.cpu_freq_ghz = if !online_freqs.is_empty() {
                    online_freqs.iter().sum::<f64>() / online_freqs.len() as f64
                } else {
                    0.0
                };

                for fan in fans.info() {
                    if snap.fan_rpm.is_none() && fan.rpm() > 0 {
                        snap.fan_rpm = Some(fan.rpm());
                    }
                }

                let mut gpu_pwr_sum = 0.0;
                let mut temp_sum = snap.cpu_temp.unwrap_or(0.0);
                let mut temp_count = if snap.cpu_temp.is_some() { 1.0 } else { 0.0 };

                let gpu_ids: Vec<String> = gpu.enumerate().map(|s| s.to_string()).collect();
                for id in gpu_ids {
                    if let (Some(g_stat), Some(g_dyn)) =
                        (gpu.static_info(&id), gpu.dynamic_info(&id))
                    {
                        let mut g_snap = GpuSnapshot {
                            name: shorten_gpu_name(g_stat.device_name()),
                            is_integrated: g_stat.total_memory() < 2_000_000_000,
                            util: g_dyn.util_percent() as f64,
                            pwr_w: g_dyn.power_draw_watts() as f64,
                            temp_c: g_dyn.temp_celsius() as f64,
                            freq_mhz: g_dyn.clock_speed_mhz() as f64,
                            vram_used_gb: g_dyn.used_memory() as f64 / 1_073_741_824.0,
                            vram_total_gb: g_stat.total_memory() as f64 / 1_073_741_824.0,
                        };

                        if g_snap.is_integrated
                            && g_snap.temp_c == 0.0 {
                                g_snap.temp_c = snap.cpu_temp.unwrap_or(0.0);
                            }

                        if g_snap.pwr_w > 0.1 {
                            gpu_pwr_sum += g_snap.pwr_w;
                        }
                        if g_snap.temp_c > 0.1 {
                            temp_sum += g_snap.temp_c;
                            temp_count += 1.0;
                        }

                        snap.gpus.push(g_snap);
                    }
                }

                let (total_power, power_source, power_estimated) = if power_poll.sys_w > 0.1 {
                    (power_poll.sys_w, power_poll.source.to_string(), false)
                } else if cpu_pwr > 0.1 {
                    let source = if gpu_pwr_sum > 0.1 { "CPU+GPU" } else { "CPU" };
                    (cpu_pwr + gpu_pwr_sum, source.to_string(), false)
                } else {
                    // No readable RAPL/PSYS/battery-discharge sensor: provide a
                    // clearly-labelled estimate from CPU load so the chart stays useful.
                    let est = 6.0 + (snap.cpu_usage / 100.0) * 35.0 + gpu_pwr_sum;
                    (est, "Est. CPU load".to_string(), true)
                };
                snap.system_total_power_w = total_power;
                snap.system_power_estimated = power_estimated;
                snap.system_power_source = power_source;

                snap.system_avg_temp_c = if temp_count > 0.0 {
                    temp_sum / temp_count
                } else {
                    0.0
                };
                snap.battery = crate::backend::battery::read_battery_info();
                snap
            }));

            match pool_result {
                Ok(snap) => {
                    if tx.send(snap).is_err() {
                        break;
                    }
                }
                Err(_) => {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        processes = Processes::new();
                        cpu = CpuInfo::new();
                        cpu.refresh_static_info_cache();
                    }));
                }
            }

            let sleep_ms = if GUI_ACTIVE.load(Ordering::Relaxed) {
                1000
            } else {
                2500
            };
            thread::sleep(Duration::from_millis(sleep_ms));
        }
    });

    rx
}

pub fn load_saved_theme() {
    settings::load_saved_theme();
}

struct CoreViews {
    container: GtkBox,
    area: gtk4::DrawingArea,
    sub_lbl: Label,
    frac: Rc<Cell<f64>>,
    offline: Rc<Cell<bool>>,
}

struct GpuViews {
    container: GtkBox,
    bar: ProgressBar,
    bar_lbl: Label,
    meta_lbl: Label,
}

struct DashboardWidgets {
    cpu_brand_lbl: Label,
    total_cpu_lbl: Label,
    max_freq_lbl: Label,
    cores_badge_lbl: Label,

    system_pwr_lbl: Label,
    avg_pwr_lbl: Label,
    system_temp_lbl: Label,
    fan_rpm_lbl: Label,
    battery_lbl: Label,
    mem_lbl: Label,
    mem_detail_lbl: Label,
    mem_bar: ProgressBar,
    gpu_peak_lbl: Label,

    core_views: RefCell<Vec<CoreViews>>,
    gpu_views: RefCell<Vec<GpuViews>>,
    gpu_container: GtkBox,
    cores_grid: FlowBox,

    has_first_snapshot: Cell<bool>,
    splash_started: Instant,
    main_box: GtkBox,
    loading_box: GtkBox,
    splash_spinner: Spinner,
    last_cpu_brand: RefCell<String>,
}

/// Smooth analog thermal gradient: White (#f1f5f9) <= 50°C -> Amber (#ffaa00) at 72°C -> Red (#ef4444) >= 90°C.
fn thermal_hex(temp_c: f64) -> String {
    fn lerp(a: u8, b: u8, t: f64) -> u8 {
        (a as f64 + (b as f64 - a as f64) * t.clamp(0.0, 1.0)).round() as u8
    }
    let (r, g, b) = if temp_c <= 50.0 {
        (241, 245, 249)
    } else if temp_c <= 72.0 {
        let t = (temp_c - 50.0) / 22.0;
        (lerp(241, 255, t), lerp(245, 170, t), lerp(249, 0, t))
    } else {
        let t = (temp_c - 72.0) / 18.0;
        (lerp(255, 239, t), lerp(170, 68, t), lerp(0, 68, t))
    };
    format!("#{:02x}{:02x}{:02x}", r, g, b)
}

fn open_memory_boost_dialog(parent_win: Option<&Window>) {
    let stats = crate::backend::memory::MemoryStats::read();

    let dialog = Window::builder()
        .title("Memory Optimizer")
        .modal(true)
        .default_width(420)
        .default_height(320)
        .resizable(false)
        .build();
    dialog.add_css_class("settings-win");
    if crate::config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let vbox = GtkBox::new(Orientation::Vertical, 10);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    let title = Label::builder()
        .label("Memory Boost")
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();
    let desc_text = if stats.fuse_mount_count > 0 {
        format!(
            "Non-blocking cache cleanup (no global sync — {} FUSE/net mounts detected).",
            stats.fuse_mount_count
        )
    } else {
        "Non-blocking cache cleanup at idle priority — active apps stay open.".to_string()
    };
    let desc = Label::builder()
        .label(&desc_text)
        .css_classes(["auth-desc"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .build();

    let card = GtkBox::new(Orientation::Vertical, 5);
    card.add_css_class("preview-card");
    let mut rows = vec![
        ("Available RAM", format!("{:.0} / {:.0} MB", stats.available_mb, stats.total_mb)),
        ("Active Used", format!("{:.0} MB", stats.used_mb())),
        ("Clean Cache", format!("{:.0} MB", stats.estimated_reclaimable_mb())),
        ("Dirty Pending", format!("{:.0} MB", stats.dirty_pending_mb())),
        (
            "Swap Used",
            format!("{:.0} / {:.0} MB", stats.swap_used_mb(), stats.swap_total_mb),
        ),
    ];
    if let Some(psi) = stats.psi_some_avg10 {
        rows.push(("Memory Pressure", format!("{:.2}% (10s)", psi)));
    }
    for (k, v) in rows {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.append(
            &Label::builder()
                .label(k)
                .css_classes(["preview-key"])
                .halign(Align::Start)
                .hexpand(true)
                .build(),
        );
        row.append(
            &Label::builder()
                .label(&v)
                .css_classes(["preview-val"])
                .halign(Align::End)
                .build(),
        );
        card.append(&row);
    }

    let pct_badge = Label::builder()
        .label("")
        .css_classes(["boost-pct-badge"])
        .halign(Align::Center)
        .visible(false)
        .build();

    let result_lbl = Label::builder()
        .label("")
        .css_classes(["auth-sub"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .halign(Align::Center)
        .visible(false)
        .build();

    let pwd_entry = gtk4::PasswordEntry::builder()
        .placeholder_text("Admin password (optional)")
        .css_classes(["auth-entry"])
        .hexpand(true)
        .build();
    pwd_entry.set_alignment(0.5);

    let btn_row = GtkBox::new(Orientation::Horizontal, 10);
    btn_row.set_halign(Align::Center);
    let run_btn = Button::with_label("Safe Clean");
    run_btn.add_css_class("boost-btn-style");
    let done_btn = Button::with_label("Done");
    done_btn.add_css_class("boost-btn-style");
    done_btn.set_visible(false);
    let deep_btn = Button::with_label("Deep Clean (Stage 2)");
    deep_btn.set_css_classes(&["danger-btn"]);
    deep_btn.set_tooltip_text(Some(
        "Reclaims kernel dentry/inode slab caches at idle priority — no global sync, no swapoff, no app closing.",
    ));
    deep_btn.set_visible(false);

    done_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    let cancel_btn = Button::with_label("Close");
    cancel_btn.add_css_class("git-btn");
    cancel_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    let parent_weak = parent_win.map(|w| w.downgrade());
    let done_btn_stage2 = done_btn.clone();
    let parent_weak2 = parent_weak.clone();
    let total_ram_mb = stats.total_mb.max(1.0);

    run_btn.connect_clicked(clone!(@weak dialog, @weak pwd_entry, @weak run_btn, @weak cancel_btn, @weak done_btn, @weak pct_badge, @weak result_lbl, @weak deep_btn => move |_| {
        run_btn.set_sensitive(false);
        run_btn.set_label("Cleaning...");
        let pwd = pwd_entry.text().to_string();
        let pwd_opt = if pwd.is_empty() { None } else { Some(pwd) };

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = crate::backend::memory::run_safe_boost(pwd_opt.as_deref());
            drop(pwd_opt);
            let _ = tx.send(res);
        });

        let p_weak = parent_weak.clone();
        glib::timeout_add_local(
            Duration::from_millis(120),
            clone!(@weak run_btn, @weak cancel_btn, @weak done_btn, @weak pct_badge, @weak result_lbl, @weak deep_btn => @default-return glib::ControlFlow::Break, move || {
                match rx.try_recv() {
                    Ok(Ok(report)) => {
                        let pct = (report.freed_cache_mb() / total_ram_mb) * 100.0;
                        run_btn.set_visible(false);
                        cancel_btn.set_visible(false);
                        done_btn.set_visible(true);
                        deep_btn.set_visible(true);
                        pct_badge.set_label(&format!("−{:.1}%", pct));
                        pct_badge.set_visible(true);
                        result_lbl.set_label(&format!(
                            "Freed {:.0} MB cache • Active: {:.0} → {:.0} MB",
                            report.freed_cache_mb(),
                            report.before_used_mb,
                            report.after_used_mb,
                        ));
                        result_lbl.set_visible(true);
                        glib::ControlFlow::Break
                    }
                    Ok(Err(err)) => {
                        run_btn.set_sensitive(true);
                        run_btn.set_label("Safe Clean");
                        let p = p_weak.as_ref().and_then(|w| w.upgrade());
                        open_generic_info_dialog(p.as_ref(), "Memory Boost Error", &err.message());
                        glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        run_btn.set_sensitive(true);
                        run_btn.set_label("Safe Clean");
                        glib::ControlFlow::Break
                    }
                }
            }),
        );
    }));

    deep_btn.connect_clicked(clone!(@weak dialog, @weak pwd_entry, @weak deep_btn, @weak done_btn_stage2, @weak pct_badge, @weak result_lbl => move |_| {
        deep_btn.set_sensitive(false);
        deep_btn.set_label("Deep Cleaning...");
        done_btn_stage2.set_sensitive(false);
        let pwd = pwd_entry.text().to_string();
        pwd_entry.set_text("");
        let pwd_opt = if pwd.is_empty() { None } else { Some(pwd) };

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let res = crate::backend::memory::run_deep_boost(pwd_opt.as_deref());
            drop(pwd_opt);
            let _ = tx.send(res);
        });

        let p_weak = parent_weak2.clone();
        glib::timeout_add_local(
            Duration::from_millis(120),
            clone!(@weak deep_btn, @weak done_btn_stage2, @weak pct_badge, @weak result_lbl => @default-return glib::ControlFlow::Break, move || {
                match rx.try_recv() {
                    Ok(Ok(report)) => {
                        let pct = (report.freed_cache_mb() / total_ram_mb) * 100.0;
                        deep_btn.set_visible(false);
                        done_btn_stage2.set_sensitive(true);
                        pct_badge.set_label(&format!("−{:.1}%", pct));
                        pct_badge.set_visible(true);
                        result_lbl.set_label(&format!(
                            "Deep Clean done — Freed {:.0} MB cache • Active: {:.0} → {:.0} MB",
                            report.freed_cache_mb(),
                            report.before_used_mb,
                            report.after_used_mb,
                        ));
                        glib::ControlFlow::Break
                    }
                    Ok(Err(err)) => {
                        deep_btn.set_sensitive(true);
                        deep_btn.set_label("Deep Clean (Stage 2)");
                        done_btn_stage2.set_sensitive(true);
                        let p = p_weak.as_ref().and_then(|w| w.upgrade());
                        open_generic_info_dialog(p.as_ref(), "Deep Clean Error", &err.message());
                        glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        deep_btn.set_sensitive(true);
                        deep_btn.set_label("Deep Clean (Stage 2)");
                        done_btn_stage2.set_sensitive(true);
                        glib::ControlFlow::Break
                    }
                }
            }),
        );
    }));

    btn_row.append(&cancel_btn);
    btn_row.append(&deep_btn);
    btn_row.append(&run_btn);
    btn_row.append(&done_btn);

    vbox.append(&title);
    vbox.append(&desc);
    vbox.append(&card);
    vbox.append(&pct_badge);
    vbox.append(&result_lbl);
    vbox.append(&pwd_entry);
    vbox.append(&btn_row);
    dialog.set_child(Some(&vbox));
    dialog.present();
}

fn open_generic_info_dialog(parent_win: Option<&Window>, title: &str, text: &str) {
    let dialog = Window::builder()
        .title(title)
        .modal(true)
        .default_width(360)
        .default_height(180)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if let Some(parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let vbox = GtkBox::new(Orientation::Vertical, 15);
    vbox.set_margin_top(25);
    vbox.set_margin_bottom(25);
    vbox.set_margin_start(25);
    vbox.set_margin_end(25);
    vbox.set_valign(Align::Center);
    vbox.set_halign(Align::Center);

    let lbl_title = Label::builder()
        .label(title)
        .css_classes(["auth-title"])
        .build();
    let lbl_desc = Label::builder()
        .label(text)
        .css_classes(["auth-desc"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .build();

    let close_btn = Button::with_label("Confirm");
    close_btn.add_css_class("boost-btn-style");
    close_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    vbox.append(&lbl_title);
    vbox.append(&lbl_desc);
    vbox.append(&close_btn);

    dialog.set_child(Some(&vbox));
    dialog.present();
}

pub(crate) fn open_settings_dialog_for(root_w: Option<&Window>) {
    let open_dialog_hook: settings::DialogFn = std::boxed::Box::new(move |parent, title, text| {
        open_generic_info_dialog(parent, title, text);
    });
    settings::open_settings_dialog(root_w, open_dialog_hook);
}

fn build_cpu_panel() -> (GtkBox, Label, Label, Label, Label, FlowBox) {
    let left_section = GtkBox::new(Orientation::Vertical, 8);
    left_section.set_hexpand(true);
    left_section.add_css_class("cpu-box");

    let top_row = GtkBox::new(Orientation::Horizontal, 8);
    let title = Label::builder()
        .label("Processor")
        .css_classes(["bento-label"])
        .halign(Align::Start)
        .build();
    let cpu_brand_lbl = Label::builder()
        .label("")
        .css_classes(["bento-sub"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let cores_badge = Label::builder()
        .label("0 / 0")
        .css_classes(["bento-pill"])
        .halign(Align::End)
        .build();
    top_row.append(&title);
    top_row.append(&cpu_brand_lbl);
    top_row.append(&cores_badge);

    let hero_row = GtkBox::new(Orientation::Horizontal, 8);
    let total_cpu_lbl = Label::builder()
        .label("0%")
        .css_classes(["bento-hero"])
        .valign(Align::Baseline)
        .build();
    let max_freq_lbl = Label::builder()
        .label("N/A")
        .css_classes(["bento-sub"])
        .valign(Align::Baseline)
        .build();
    hero_row.append(&total_cpu_lbl);
    hero_row.append(&max_freq_lbl);

    let cores_grid = FlowBox::new();
    cores_grid.set_valign(Align::End);
    cores_grid.set_vexpand(false);
    cores_grid.set_min_children_per_line(6);
    cores_grid.set_max_children_per_line(6);
    cores_grid.set_homogeneous(true);
    cores_grid.set_hexpand(true);
    cores_grid.set_selection_mode(SelectionMode::None);
    cores_grid.set_row_spacing(6);
    cores_grid.set_column_spacing(6);

    left_section.append(&top_row);
    left_section.append(&hero_row);
    left_section.append(&cores_grid);

    (
        left_section,
        cpu_brand_lbl,
        total_cpu_lbl,
        max_freq_lbl,
        cores_badge,
        cores_grid,
    )
}

fn build_mid_panel() -> (
    gtk4::Overlay,
    gtk4::DrawingArea,
    Label,
    Label,
    Label,
    Label,
    Label,
) {
    let telemetry_shell = gtk4::Overlay::new();
    telemetry_shell.add_css_class("power-spark-shell");
    telemetry_shell.set_hexpand(true);
    telemetry_shell.set_vexpand(false);
    telemetry_shell.set_width_request(248);
    telemetry_shell.set_height_request(206);
    telemetry_shell.set_overflow(gtk4::Overflow::Hidden);

    let sparkline = gtk4::DrawingArea::new();
    sparkline.set_hexpand(true);
    sparkline.set_vexpand(false);
    sparkline.set_content_width(248);
    sparkline.set_height_request(206);
    sparkline.set_can_target(false);
    telemetry_shell.set_child(Some(&sparkline));

    let telemetry_card = GtkBox::new(Orientation::Vertical, 0);
    telemetry_card.set_vexpand(false);
    telemetry_card.set_valign(Align::Fill);
    telemetry_card.set_margin_top(12);
    telemetry_card.set_margin_bottom(10);
    telemetry_card.set_margin_start(14);
    telemetry_card.set_margin_end(14);

    let top_row = GtkBox::new(Orientation::Horizontal, 16);
    top_row.set_hexpand(true);

    let pwr_box = GtkBox::new(Orientation::Vertical, 2);
    pwr_box.set_hexpand(true);
    pwr_box.set_halign(Align::Start);
    let pwr_title = Label::builder()
        .label("System Power")
        .css_classes(["bento-label"])
        .halign(Align::Start)
        .build();
    let system_pwr_lbl = Label::builder()
        .label("N/A")
        .css_classes(["bento-hero"])
        .halign(Align::Start)
        .build();
    pwr_box.append(&pwr_title);
    pwr_box.append(&system_pwr_lbl);

    let temp_box = GtkBox::new(Orientation::Vertical, 2);
    temp_box.set_halign(Align::End);
    let temp_title = Label::builder()
        .label("Thermal")
        .css_classes(["bento-label"])
        .halign(Align::End)
        .build();
    let system_temp_lbl = Label::builder()
        .label("N/A")
        .css_classes(["bento-hero"])
        .halign(Align::End)
        .build();
    temp_box.append(&temp_title);
    temp_box.append(&system_temp_lbl);

    top_row.append(&pwr_box);
    top_row.append(&temp_box);

    let spacer = GtkBox::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);

    let bottom_row = GtkBox::new(Orientation::Horizontal, 8);
    let avg_pwr_lbl = Label::builder()
        .label("Avg —")
        .css_classes(["bento-sub"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let battery_lbl = Label::builder()
        .label("")
        .css_classes(["bento-sub"])
        .halign(Align::Center)
        .build();
    let fan_rpm_lbl = Label::builder()
        .label("Fan N/A")
        .css_classes(["bento-sub"])
        .halign(Align::End)
        .hexpand(true)
        .build();
    bottom_row.append(&avg_pwr_lbl);
    bottom_row.append(&battery_lbl);
    bottom_row.append(&fan_rpm_lbl);

    telemetry_card.append(&top_row);
    telemetry_card.append(&spacer);
    telemetry_card.append(&bottom_row);
    telemetry_shell.add_overlay(&telemetry_card);
    telemetry_shell.set_measure_overlay(&telemetry_card, false);

    (
        telemetry_shell,
        sparkline,
        system_pwr_lbl,
        avg_pwr_lbl,
        battery_lbl,
        system_temp_lbl,
        fan_rpm_lbl,
    )
}

fn create_gpu_card(gpu: &GpuSnapshot) -> GpuViews {
    let row_box = GtkBox::new(Orientation::Vertical, 4);
    row_box.set_hexpand(true);

    let top = GtkBox::new(Orientation::Horizontal, 8);
    let name_lbl = Label::builder()
        .label(&gpu.name)
        .css_classes(["gpu-hbar-name"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let pct_lbl = Label::builder()
        .label("0%")
        .css_classes(["gpu-hbar-pct"])
        .halign(Align::End)
        .build();
    top.append(&name_lbl);
    top.append(&pct_lbl);

    let progress_bar = ProgressBar::new();
    progress_bar.set_orientation(Orientation::Horizontal);
    progress_bar.add_css_class("gpu-hbar");
    progress_bar.set_hexpand(true);

    let meta_lbl = Label::builder()
        .label("")
        .css_classes(["gpu-hbar-meta"])
        .halign(Align::Start)
        .build();

    row_box.append(&top);
    row_box.append(&progress_bar);
    row_box.append(&meta_lbl);

    GpuViews {
        container: row_box,
        bar: progress_bar,
        bar_lbl: pct_lbl,
        meta_lbl,
    }
}

fn update_ui_animated(w: &DashboardWidgets, snap: &SystemSnapshot, vs: &VisualState) {
    if snap.cpu_name.is_empty() {
        return;
    }
    if !w.has_first_snapshot.get() {
        w.has_first_snapshot.set(true);
        w.splash_spinner.stop();
        w.loading_box.set_visible(false);
        let main_box = w.main_box.clone();
        let mut step = 0u32;
        glib::timeout_add_local(Duration::from_millis(30), move || {
            step += 1;
            main_box.set_opacity((step as f64 / 8.0).min(1.0));
            if step >= 8 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
    if *w.last_cpu_brand.borrow() != snap.cpu_name {
        let short_cpu = snap
            .cpu_name
            .replace("Intel(R) Core(TM) ", "")
            .replace(" CPU @", " ·")
            .split(" ·")
            .next()
            .unwrap_or(&snap.cpu_name)
            .trim()
            .to_string();
        w.cpu_brand_lbl.set_label(&format!("· {}", short_cpu));
        *w.last_cpu_brand.borrow_mut() = snap.cpu_name.clone();
    }
    // Display exact live CPU usage on text readout (no EMA lag).
    w.total_cpu_lbl.set_label(&format!("{:.0}%", snap.cpu_usage));

    if snap.cpu_freq_ghz > 0.0 {
        if let Some(t) = snap.cpu_temp {
            w.max_freq_lbl
                .set_label(&format!("{:.2} GHz · {:.0}°C", snap.cpu_freq_ghz, t));
        } else {
            w.max_freq_lbl
                .set_label(&format!("{:.2} GHz", snap.cpu_freq_ghz));
        }
    } else {
        w.max_freq_lbl.set_label("N/A");
    }

    let online_cores = snap.cores_freq.iter().filter(|&&f| f > 0.0).count();
    let total_cores = snap.cores_freq.len();
    w.cores_badge_lbl
        .set_label(&format!("{} / {} cores", online_cores, total_cores));

    if snap.system_total_power_w > 0.1 {
        let label = if snap.system_power_estimated {
            format!("≈ {:.1} W", snap.system_total_power_w)
        } else {
            format!("{:.1} W", snap.system_total_power_w)
        };
        w.system_pwr_lbl.set_label(&label);
        w.system_pwr_lbl.set_tooltip_text(Some(&format!(
            "Power source: {}",
            snap.system_power_source
        )));
    } else {
        w.system_pwr_lbl.set_label("N/A");
        w.system_pwr_lbl.set_tooltip_text(None);
    }

    if snap.system_avg_temp_c > 0.1 {
        let col = thermal_hex(snap.system_avg_temp_c);
        w.system_temp_lbl.set_markup(&format!(
            "<span foreground=\"{}\">{:.0}°C</span>",
            col, snap.system_avg_temp_c
        ));
    } else {
        w.system_temp_lbl.set_label("N/A");
    }

    if let Some(rpm) = snap.fan_rpm {
        w.fan_rpm_lbl.set_label(&format!("Fan {} RPM", rpm));
    } else {
        w.fan_rpm_lbl.set_label("Fan N/A");
    }

    if snap.battery.present {
        let src = if snap.battery.on_ac { "AC" } else { "BAT" };
        let cap = snap
            .battery
            .capacity_pct
            .map(|c| format!("{}%", c))
            .unwrap_or_else(|| "N/A".to_string());
        let health = snap
            .battery
            .health_pct
            .map(|h| format!(" · H{:.0}%", h))
            .unwrap_or_default();
        w.battery_lbl
            .set_label(&format!("{} {}{}", cap, src, health));
    } else {
        w.battery_lbl.set_label("AC");
    }

    w.mem_lbl.set_label(&format!(
        "{:.1} / {:.1} GB",
        snap.mem_used_gb, snap.mem_total_gb
    ));
    let mem_detail = if snap.mem_swap_used_gb >= 0.05 {
        format!(
            "Cache {:.1} GB · Swap {:.1} GB",
            snap.mem_cache_gb, snap.mem_swap_used_gb
        )
    } else {
        format!("Cache {:.1} GB", snap.mem_cache_gb)
    };
    w.mem_detail_lbl.set_label(&mem_detail);
    let mem_frac = if snap.mem_total_gb > 0.0 {
        (snap.mem_used_gb / snap.mem_total_gb).clamp(0.0, 1.0)
    } else {
        0.0
    };
    w.mem_bar.set_fraction(mem_frac);

    let mut c_views = w.core_views.borrow_mut();
    if c_views.is_empty() && !snap.cores_freq.is_empty() {
        let visible_cores = snap.cores_freq.len().min(12);
        for _i in 0..visible_cores {
            let mini_box = GtkBox::new(Orientation::Vertical, 4);
            mini_box.set_halign(Align::Fill);
            mini_box.set_hexpand(true);

            let frac = Rc::new(Cell::new(0.0_f64));
            let offline = Rc::new(Cell::new(false));
            let area = gtk4::DrawingArea::new();
            area.set_content_width(34);
            area.set_content_height(48);
            area.set_hexpand(true);
            area.set_halign(Align::Fill);

            let frac_draw = frac.clone();
            let offline_draw = offline.clone();
            area.set_draw_func(move |w, cr, width, height| {
                let wf = width as f64;
                let hf = height as f64;
                if wf <= 2.0 || hf <= 2.0 {
                    return;
                }
                let r = 8.0_f64.min(wf * 0.35).min(hf * 0.35);
                let rounded_rect = |x: f64, y: f64, rw: f64, rh: f64, rad: f64| {
                    let rad = rad.min(rw / 2.0).min(rh / 2.0).max(0.0);
                    cr.new_sub_path();
                    cr.arc(x + rw - rad, y + rad, rad, -std::f64::consts::FRAC_PI_2, 0.0);
                    cr.arc(x + rw - rad, y + rh - rad, rad, 0.0, std::f64::consts::FRAC_PI_2);
                    cr.arc(x + rad, y + rh - rad, rad, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
                    cr.arc(x + rad, y + rad, rad, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
                    cr.close_path();
                };

                let is_light = w
                    .root()
                    .map(|rt| rt.has_css_class("light-theme"))
                    .unwrap_or(false);

                // Track
                rounded_rect(0.0, 0.0, wf, hf, r);
                if is_light {
                    cr.set_source_rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.08);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.075);
                }
                let _ = cr.fill();

                if offline_draw.get() {
                    return;
                }

                let f = frac_draw.get().clamp(0.0, 1.0);
                if f <= 0.01 {
                    return;
                }

                // Accent fill anchored smoothly at bottom
                let fill_h = (hf * f).max(r * 1.4).min(hf);
                let fill_y = hf - fill_h;
                let (ar, ag, ab) = crate::config::parse_hex_rgb(&crate::config::load_theme());
                rounded_rect(0.0, fill_y, wf, fill_h, r);
                cr.set_source_rgba(ar as f64 / 255.0, ag as f64 / 255.0, ab as f64 / 255.0, 0.92);
                let _ = cr.fill();
            });

            let lbl_id = Label::builder()
                .label(format!("{}%", 0))
                .css_classes(["core-idx"])
                .halign(Align::Center)
                .build();
            mini_box.append(&area);
            mini_box.append(&lbl_id);
            w.cores_grid.insert(&mini_box, -1);
            c_views.push(CoreViews {
                container: mini_box,
                area,
                sub_lbl: lbl_id,
                frac,
                offline,
            });
        }
    }

    for (i, view) in c_views.iter().enumerate() {
        let freq = snap.cores_freq.get(i).cloned().unwrap_or(0.0);
        if freq == 0.0 {
            view.container.add_css_class("core-offline");
            view.offline.set(true);
            view.frac.set(0.0);
            view.sub_lbl.set_label("OFF");
            view.area.queue_draw();
            view.container
                .set_tooltip_text(Some(&format!("Core {} — Offline", i)));
        } else {
            view.container.remove_css_class("core-offline");
            let usage = snap.cores_usage.get(i).cloned().unwrap_or(0.0);
            view.offline.set(false);
            view.frac.set((usage / 100.0).clamp(0.0, 1.0).max(0.18));
            view.sub_lbl.set_label(&format!("{:.0}%", usage));
            view.area.queue_draw();
            view.container.set_tooltip_text(Some(&format!(
                "Core {} • {:.0}% • {:.2} GHz",
                i, usage, freq
            )));
        }
    }

    let mut views = w.gpu_views.borrow_mut();
    if views.len() != snap.gpus.len() {
        while let Some(child) = w.gpu_container.first_child() {
            w.gpu_container.remove(&child);
        }
        views.clear();

        if snap.gpus.is_empty() {
            let no_gpu = Label::builder()
                .label("No GPU Detected")
                .css_classes(["bento-sub"])
                .halign(Align::Start)
                .build();
            w.gpu_container.append(&no_gpu);
        } else {
            for g in &snap.gpus {
                let g_view = create_gpu_card(g);
                w.gpu_container.append(&g_view.container);
                views.push(g_view);
            }
        }
    }

    let mut peak_gpu = 0u32;
    for (i, gpu) in snap.gpus.iter().enumerate() {
        if let Some(view) = views.get(i) {
            let pct_int = vs
                .gpus_util
                .get(i)
                .map(|u| u.round().clamp(0.0, 100.0) as u32)
                .unwrap_or(0);
            peak_gpu = peak_gpu.max(pct_int);
            if pct_int == 0 {
                view.bar.set_fraction(0.0);
                view.bar.add_css_class("gpu-bar-zero");
            } else {
                view.bar.remove_css_class("gpu-bar-zero");
                view.bar
                    .set_fraction((pct_int as f64 / 100.0).clamp(0.02, 1.0));
            }
            view.bar_lbl.set_label(&format!("{}%", pct_int));
            let mut parts: Vec<String> = Vec::new();
            if gpu.pwr_w > 0.05 {
                parts.push(format!("{:.1} W", gpu.pwr_w));
            }
            if gpu.is_integrated {
                parts.push("Shared".to_string());
            } else if gpu.vram_total_gb > 0.0 {
                parts.push(format!("{:.1}/{:.0} GB", gpu.vram_used_gb, gpu.vram_total_gb));
            }
            if gpu.temp_c > 0.0 {
                parts.push(format!("{:.0}°C", gpu.temp_c));
            } else if gpu.freq_mhz > 0.0 {
                parts.push(format!("{:.0} MHz", gpu.freq_mhz));
            }
            view.meta_lbl.set_label(&parts.join(" · "));
            view.container.set_tooltip_text(Some(&format!(
                "{} • {:.1} W • {:.0}°C • {:.0} MHz",
                gpu.name, gpu.pwr_w, gpu.temp_c, gpu.freq_mhz
            )));
        }
    }
    w.gpu_peak_lbl.set_label(&format!("{}% peak", peak_gpu));
}

pub fn create(receiver: mpsc::Receiver<SystemSnapshot>) -> GtkBox {
    let container = GtkBox::new(Orientation::Vertical, 5);
    container.set_hexpand(true);
    container.set_vexpand(false);
    container.set_valign(Align::Start);

    let main_box = GtkBox::new(Orientation::Horizontal, 12);
    main_box.add_css_class("glass-monitor");
    main_box.set_hexpand(true);
    main_box.set_vexpand(false);
    main_box.set_valign(Align::Start);
    main_box.set_size_request(880, 248);
    main_box.set_opacity(0.0);

    let loading_box = GtkBox::new(Orientation::Vertical, 10);
    loading_box.add_css_class("splash-box");
    loading_box.set_halign(Align::Center);
    loading_box.set_valign(Align::Center);
    let splash_spinner = Spinner::new();
    splash_spinner.set_size_request(36, 36);
    splash_spinner.start();
    loading_box.append(&splash_spinner);
    loading_box.append(
        &Label::builder()
            .label("POWER AXIOM")
            .css_classes(["splash-title"])
            .halign(Align::Center)
            .build(),
    );
    loading_box.append(
        &Label::builder()
            .label("Initializing hardware sensors...")
            .css_classes(["splash-sub"])
            .halign(Align::Center)
            .build(),
    );
    let monitor_overlay = gtk4::Overlay::new();
    monitor_overlay.set_hexpand(true);
    monitor_overlay.set_vexpand(false);
    monitor_overlay.set_child(Some(&main_box));
    monitor_overlay.add_overlay(&loading_box);

    let (left_sec, cpu_brand_lbl, total_cpu_lbl, max_freq_lbl, cores_badge_lbl, cores_grid) =
        build_cpu_panel();
    let (
        mid_sec,
        sparkline,
        system_pwr_lbl,
        avg_pwr_lbl,
        battery_lbl,
        system_temp_lbl,
        fan_rpm_lbl,
    ) = build_mid_panel();

    let right_col = GtkBox::new(Orientation::Vertical, 8);
    right_col.set_hexpand(true);
    right_col.set_vexpand(false);
    right_col.set_valign(Align::Fill);

    let gpu_card_shell = GtkBox::new(Orientation::Vertical, 6);
    gpu_card_shell.add_css_class("gpu-container");
    gpu_card_shell.set_vexpand(true);
    gpu_card_shell.set_valign(Align::Fill);
    let gpu_header = GtkBox::new(Orientation::Horizontal, 8);
    gpu_header.append(
        &Label::builder()
            .label("Graphics")
            .css_classes(["bento-label"])
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    );
    let gpu_peak_lbl = Label::builder()
        .label("0% peak")
        .css_classes(["bento-sub"])
        .halign(Align::End)
        .build();
    gpu_header.append(&gpu_peak_lbl);
    let right_sec = GtkBox::new(Orientation::Vertical, 6);
    right_sec.set_hexpand(true);
    let gpu_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::External)
        .propagate_natural_height(false)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&right_sec)
        .build();
    gpu_card_shell.append(&gpu_header);
    gpu_card_shell.append(&gpu_scroll);

    let mem_card = GtkBox::new(Orientation::Horizontal, 10);
    mem_card.add_css_class("power-battery-card");
    mem_card.set_valign(Align::End);
    mem_card.set_vexpand(false);
    let mem_text_col = GtkBox::new(Orientation::Vertical, 1);
    mem_text_col.set_hexpand(true);
    mem_text_col.set_valign(Align::Center);
    mem_text_col.append(
        &Label::builder()
            .label("Memory")
            .css_classes(["bento-label"])
            .halign(Align::Start)
            .build(),
    );
    let mem_lbl = Label::builder()
        .label("0.0 / 0.0 GB")
        .css_classes(["gpu-hbar-name"])
        .halign(Align::Start)
        .build();
    let mem_detail_lbl = Label::builder()
        .label("Cache —")
        .css_classes(["bento-sub"])
        .halign(Align::Start)
        .build();
    let mem_bar = ProgressBar::builder()
        .css_classes(["mem-bar-mini"])
        .hexpand(true)
        .margin_top(3)
        .build();
    mem_text_col.append(&mem_lbl);
    mem_text_col.append(&mem_detail_lbl);
    mem_text_col.append(&mem_bar);
    let boost_btn = Button::with_label("Boost");
    boost_btn.add_css_class("boost-btn-style");
    boost_btn.set_valign(Align::Center);
    boost_btn.connect_clicked(|btn| {
        if let Some(root_w) = btn.root().and_then(|r| r.downcast::<Window>().ok()) {
            open_memory_boost_dialog(Some(&root_w));
        }
    });
    mem_card.append(&mem_text_col);
    mem_card.append(&boost_btn);

    right_col.append(&gpu_card_shell);
    right_col.append(&mem_card);

    main_box.set_homogeneous(false);
    left_sec.set_width_request(298);
    left_sec.set_hexpand(false);
    left_sec.set_valign(Align::Fill);
    mid_sec.set_width_request(246);
    mid_sec.set_hexpand(true);
    mid_sec.set_valign(Align::Fill);
    right_col.set_width_request(278);
    right_col.set_hexpand(false);

    main_box.append(&left_sec);
    main_box.append(&mid_sec);
    main_box.append(&right_col);

    let widgets = Rc::new(DashboardWidgets {
        cpu_brand_lbl,
        total_cpu_lbl,
        max_freq_lbl,
        cores_badge_lbl,
        system_pwr_lbl,
        avg_pwr_lbl,
        system_temp_lbl,
        fan_rpm_lbl,
        battery_lbl,
        mem_lbl,
        mem_detail_lbl,
        mem_bar,
        gpu_peak_lbl,
        core_views: RefCell::new(Vec::new()),
        gpu_views: RefCell::new(Vec::new()),
        gpu_container: right_sec,
        cores_grid,
        has_first_snapshot: Cell::new(false),
        splash_started: Instant::now(),
        main_box: main_box.clone(),
        loading_box,
        splash_spinner,
        last_cpu_brand: RefCell::new(String::new()),
    });

    let target_snapshot = Rc::new(RefCell::new(SystemSnapshot::default()));
    let visual_state = Rc::new(RefCell::new(VisualState {
        cpu_usage: 0.0,
        mem_fraction: 0.0,
        gpus_util: Vec::new(),
    }));

    let pwr_history: Rc<RefCell<std::collections::VecDeque<f64>>> =
        Rc::new(RefCell::new(std::collections::VecDeque::with_capacity(60)));

    // Subtle background power sparkline behind the SYS POWER / SYS TEMP card.
    sparkline.set_draw_func(clone!(@strong pwr_history => move |_, cr, width, height| {
        let hist = pwr_history.borrow();
        if hist.is_empty() || width <= 4 || height <= 4 {
            return;
        }
        let w = width as f64;
        let h = height as f64;
        let max_sample = hist.iter().copied().fold(0.0_f64, f64::max);
        let max_v = (max_sample * 1.2).max(10.0);
        let n = hist.len();
        let step_x = if n > 1 { w / (n - 1) as f64 } else { 0.0 };
        let y_for = |val: f64| -> f64 {
            let norm = 0.08 + 0.92 * (val / max_v).clamp(0.0, 1.0);
            h - 4.0 - norm * (h - 14.0)
        };

        let (r, g, b) = crate::config::parse_hex_rgb(&crate::config::load_theme());
        let rf = r as f64 / 255.0;
        let gf = g as f64 / 255.0;
        let bf = b as f64 / 255.0;

        // Clip sparkline cleanly inside the card's 18px rounded corners.
        let rad = 18.0_f64.min(w / 2.0).min(h / 2.0);
        cr.new_sub_path();
        cr.arc(w - rad, rad, rad, -std::f64::consts::FRAC_PI_2, 0.0);
        cr.arc(w - rad, h - rad, rad, 0.0, std::f64::consts::FRAC_PI_2);
        cr.arc(rad, h - rad, rad, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
        cr.arc(rad, rad, rad, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
        cr.close_path();
        cr.clip();

        // Soft fill under curve with horizontal feather fade on both edges.
        cr.move_to(0.0, h);
        if n == 1 {
            let y = y_for(hist[0]);
            cr.line_to(0.0, y);
            cr.line_to(w, y);
        } else {
            for (i, &val) in hist.iter().enumerate() {
                cr.line_to(i as f64 * step_x, y_for(val));
            }
        }
        cr.line_to(w, h);
        cr.close_path();
        let area_grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
        area_grad.add_color_stop_rgba(0.0, rf, gf, bf, 0.0);
        area_grad.add_color_stop_rgba(0.16, rf, gf, bf, 0.14);
        area_grad.add_color_stop_rgba(0.84, rf, gf, bf, 0.14);
        area_grad.add_color_stop_rgba(1.0, rf, gf, bf, 0.0);
        let _ = cr.set_source(&area_grad);
        let _ = cr.fill();

        // Crisp translucent line
        if n == 1 {
            let y = y_for(hist[0]);
            cr.move_to(0.0, y);
            cr.line_to(w, y);
        } else {
            for (i, &val) in hist.iter().enumerate() {
                let x = i as f64 * step_x;
                let y = y_for(val);
                if i == 0 {
                    cr.move_to(x, y);
                } else {
                    cr.line_to(x, y);
                }
            }
        }
        let edge_grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
        edge_grad.add_color_stop_rgba(0.0, rf, gf, bf, 0.0);
        edge_grad.add_color_stop_rgba(0.18, rf, gf, bf, 0.55);
        edge_grad.add_color_stop_rgba(0.82, rf, gf, bf, 0.55);
        edge_grad.add_color_stop_rgba(1.0, rf, gf, bf, 0.0);
        let _ = cr.set_source(&edge_grad);
        cr.set_line_width(2.0);
        let _ = cr.stroke();

        // Subtle feathered dot on latest sample when not at edge.
        let last_val = *hist.back().unwrap_or(&0.0);
        let last_x = if n > 1 { (n - 1) as f64 * step_x } else { w };
        cr.arc(last_x.min(w - 4.0), y_for(last_val), 2.5, 0.0, std::f64::consts::TAU);
        cr.set_source_rgba(rf, gf, bf, 0.55);
        let _ = cr.fill();
    }));

    glib::timeout_add_local(
        Duration::from_millis(100),
        clone!(@strong target_snapshot, @strong pwr_history, @weak sparkline, @weak widgets => @default-return glib::ControlFlow::Continue, move || {
            while let Ok(snap) = receiver.try_recv() {
                if !snap.cpu_name.is_empty() {
                    let estimated = snap.system_power_estimated;
                    let mut h = pwr_history.borrow_mut();
                    if h.len() >= 60 {
                        h.pop_front();
                    }
                    h.push_back(snap.system_total_power_w.max(0.0));
                    let avg = h.iter().sum::<f64>() / h.len() as f64;
                    drop(h);
                    let avg_text = if estimated {
                        format!("avg ≈ {:.1} W", avg)
                    } else {
                        format!("avg {:.1} W", avg)
                    };
                    widgets.avg_pwr_lbl.set_label(&avg_text);
                    sparkline.queue_draw();
                }
                *target_snapshot.borrow_mut() = snap;
            }
            glib::ControlFlow::Continue
        }),
    );

    // Smooth analog interpolation tick (10 Hz while converging to a new 1s snapshot,
    // backs off when inactive/hidden to keep idle CPU usage minimal).
    let smoothing_tick = Rc::new(Cell::new(0u32));
    glib::timeout_add_local(
        Duration::from_millis(100),
        clone!(@strong widgets, @strong target_snapshot, @strong visual_state, @strong smoothing_tick => @default-return glib::ControlFlow::Continue, move || {
            let tick = smoothing_tick.get().wrapping_add(1);
            smoothing_tick.set(tick);

            let root_window = widgets.main_box.root().and_then(|r| r.downcast::<Window>().ok());
            let (window_visible, window_active) = match root_window.as_ref() {
                Some(win) => (win.is_visible(), win.is_active()),
                None => (true, true),
            };
            let active = window_visible && window_active;
            GUI_ACTIVE.store(active, Ordering::Relaxed);
            let should_update = if !window_visible {
                tick.is_multiple_of(20)
            } else if !window_active {
                tick.is_multiple_of(10)
            } else {
                true
            };
            if widgets.has_first_snapshot.get() && !should_update {
                return glib::ControlFlow::Continue;
            }
            if !widgets.has_first_snapshot.get()
                && widgets.splash_started.elapsed() < Duration::from_millis(600)
            {
                return glib::ControlFlow::Continue;
            }

            let target = target_snapshot.borrow();
            let mut vs = visual_state.borrow_mut();

            let cpu_diff = target.cpu_usage - vs.cpu_usage;
            let target_mem_frac = if target.mem_total_gb > 0.0 { target.mem_used_gb / target.mem_total_gb } else { 0.0 };
            let mem_diff = target_mem_frac - vs.mem_fraction;

            let mut gpu_moving = false;
            if vs.gpus_util.len() != target.gpus.len() {
                vs.gpus_util = target.gpus.iter().map(|g| g.util).collect();
                gpu_moving = true;
            } else {
                for (i, gpu) in target.gpus.iter().enumerate() {
                    let gd = gpu.util - vs.gpus_util[i];
                    if gd.abs() > 0.08 {
                        vs.gpus_util[i] += gd * 0.22;
                        gpu_moving = true;
                    } else {
                        vs.gpus_util[i] = gpu.util;
                    }
                    if gpu.util == 0.0 && vs.gpus_util[i] < 0.5 {
                        vs.gpus_util[i] = 0.0;
                    }
                }
            }

            let still_moving = cpu_diff.abs() > 0.08 || mem_diff.abs() > 0.0005 || gpu_moving;
            if widgets.has_first_snapshot.get() && !still_moving && !tick.is_multiple_of(10) {
                return glib::ControlFlow::Continue;
            }

            vs.cpu_usage += cpu_diff * 0.22;
            vs.mem_fraction += mem_diff * 0.22;

            update_ui_animated(&widgets, &target, &vs);
            glib::ControlFlow::Continue
        }),
    );

    let header_bar = GtkBox::new(Orientation::Horizontal, 8);
    header_bar.add_css_class("top-header-bar");
    header_bar.set_valign(Align::Center);

    let title_row = GtkBox::new(Orientation::Horizontal, 8);
    title_row.set_valign(Align::Center);
    title_row.set_hexpand(true);

    let header_title = Label::builder()
        .label("POWER AXIOM")
        .css_classes(["app-header-title"])
        .halign(Align::Start)
        .valign(Align::Baseline)
        .build();

    let powered_btn = Button::builder()
        .label("Powered by Mr.Prog")
        .css_classes(["powered-by-btn"])
        .halign(Align::Start)
        .valign(Align::Baseline)
        .focusable(false)
        .build();
    powered_btn.connect_clicked(|_| {
        let _ = std::process::Command::new("xdg-open")
            .arg("https://github.com/MR-PR0G")
            .spawn();
    });
    title_row.append(&header_title);
    title_row.append(&powered_btn);

    let monitor_stack = gtk4::Stack::builder()
        .transition_type(gtk4::StackTransitionType::Crossfade)
        .transition_duration(200)
        .hhomogeneous(true)
        .vhomogeneous(false)
        .interpolate_size(true)
        .hexpand(true)
        .vexpand(false)
        .valign(Align::Start)
        .width_request(880)
        .height_request(248)
        .build();
    monitor_stack.add_named(&monitor_overlay, Some("monitor"));
    monitor_stack.set_visible_child_name("monitor");

    let settings_btn = Button::builder()
        .halign(Align::End)
        .valign(Align::Center)
        .tooltip_text("Settings & Guardian")
        .css_classes(["settings-corner-btn"])
        .focusable(false)
        .icon_name("preferences-system-symbolic")
        .build();

    let settings_mounted = Rc::new(Cell::new(false));
    settings_btn.connect_clicked(clone!(@weak monitor_stack, @weak settings_btn, @strong settings_mounted => move |btn| {
        if !settings_mounted.get() {
            if let Some(root_w) = btn.root().and_then(|r| r.downcast::<Window>().ok()) {
                let open_dialog_hook: settings::DialogFn = std::boxed::Box::new(move |parent, title, text| {
                    open_generic_info_dialog(parent, title, text);
                });
                let panel = settings::build_inline_settings_panel(
                    &root_w,
                    open_dialog_hook,
                    clone!(@weak monitor_stack, @weak settings_btn => move || {
                        monitor_stack.set_visible_child_name("monitor");
                        settings_btn.remove_css_class("settings-open");
                    }),
                );
                monitor_stack.add_named(&panel, Some("settings"));
                settings_mounted.set(true);
            } else {
                open_settings_dialog_for(None);
                return;
            }
        }
        let showing_settings = monitor_stack.visible_child_name().as_deref() == Some("settings");
        if showing_settings {
            monitor_stack.set_visible_child_name("monitor");
            settings_btn.remove_css_class("settings-open");
        } else {
            monitor_stack.set_visible_child_name("settings");
            settings_btn.add_css_class("settings-open");
        }
    }));

    header_bar.append(&title_row);
    header_bar.append(&settings_btn);

    container.append(&header_bar);
    container.append(&monitor_stack);

    container
}