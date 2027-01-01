use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Default)]
pub struct HardwareCapabilities {
    pub cpu_count: usize,
    pub cpu_ids: Vec<usize>,
    pub scaling_driver: Option<String>,
    pub available_governors: Vec<String>,
    pub available_epp: Vec<String>,
    pub has_intel_pstate: bool,
    pub has_intel_no_turbo: bool,
    pub has_amd_pstate: bool,
    pub has_cpufreq_boost: bool,
    pub has_pcie_aspm: bool,
    pub available_aspm_policies: Vec<String>,
    pub has_sata_storage: bool,
    pub has_intel_hda_audio: bool,
    pub has_usb_buses: bool,
    pub has_nmi_watchdog: bool,
    pub is_hybrid_cpu: bool,
    pub is_vm: bool,
    pub active_daemons: Vec<String>,
    pub has_powerprofilesctl: bool,
    pub has_tuned_adm: bool,
    pub has_max_perf_pct: bool,
    pub has_intel_gpu_freq: bool,
    pub intel_gpu_min_mhz: Option<u32>,
    pub intel_gpu_max_mhz: Option<u32>,
    pub has_amd_gpu_dpm: bool,
    pub has_nvidia_smi: bool,
    pub nvidia_min_w: Option<u32>,
    pub nvidia_max_w: Option<u32>,
    pub has_rapl_pl1: bool,
    pub rapl_pl1_max_w: Option<u32>,
    pub has_rapl_pl2: bool,
    pub rapl_pl2_max_w: Option<u32>,
    pub has_iw: bool,
    pub cpu_min_freq_khz: Option<u64>,
    pub cpu_max_freq_khz: Option<u64>,
    pub has_charge_limit: bool,
    pub charge_limit_conservation: bool,
    pub has_intel_epb: bool,
    pub available_io_schedulers: Vec<String>,
    pub is_intel_cpu: bool,
    pub is_amd_cpu: bool,
    pub has_wifi_device: bool,
    pub has_swappiness: bool,
    pub has_writeback: bool,
    pub has_cores_online: bool,
    pub has_msr_undervolt: bool,
    pub has_nvidia_runtime_pm: bool,
    pub has_hwp_dynamic_boost: bool,
    pub has_intel_energy_efficiency: bool,
}

pub struct HardwareManager;

impl HardwareManager {
    pub fn new() -> Self {
        Self
    }

    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<HardwareManager> = OnceLock::new();
        INSTANCE.get_or_init(Self::new)
    }

    pub fn probe(&self) -> HardwareCapabilities {
        let cpu_ids = cpu_sysfs_ids();
        let cpu_count = cpu_ids.len().max(1);
        let scaling_driver = read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/scaling_driver");
        let available_governors = read_trimmed(
            "/sys/devices/system/cpu/cpu0/cpufreq/scaling_available_governors",
        )
        .map(|s| parse_whitespace_list(&s))
        .unwrap_or_default();
        let available_epp = read_trimmed(
            "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_available_preferences",
        )
        .map(|s| parse_whitespace_list(&s))
        .unwrap_or_default();

        let available_aspm_policies = read_trimmed("/sys/module/pcie_aspm/parameters/policy")
            .map(|s| parse_aspm_policies(&s))
            .unwrap_or_default();

        let (intel_gpu_min_mhz, intel_gpu_max_mhz) = find_intel_gpu_freq_bounds();
        let cpu_min_freq_khz = read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_min_freq")
            .and_then(|s| s.parse::<u64>().ok());
        let cpu_max_freq_khz = read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
            .and_then(|s| s.parse::<u64>().ok());

        let has_nvidia_smi = command_exists("nvidia-smi");
        let (nvidia_min_w, nvidia_max_w) = if has_nvidia_smi {
            find_nvidia_power_bounds()
        } else {
            (None, None)
        };
        let mut rapl_pl1_max_w = find_rapl_pl1_max_w();
        let mut rapl_pl2_max_w = find_rapl_pl2_max_w();
        if let Some(baseline) = crate::backend::snapshot::load() {
            if let Some(w) = baseline.rapl_pl1_w {
                rapl_pl1_max_w = Some(rapl_pl1_max_w.map_or(w, |m| m.max(w)));
            }
            if let Some(w) = baseline.rapl_pl2_w {
                rapl_pl2_max_w = Some(rapl_pl2_max_w.map_or(w, |m| m.max(w)));
            }
        }
        let has_charge_threshold = find_charge_control_end_threshold().is_some();
        let has_conservation = find_conservation_mode().is_some();
        let vendor = detect_cpu_vendor();
        let is_intel_cpu = vendor
            .as_deref()
            .map(|v| v.contains("Intel"))
            .unwrap_or_else(|| self.has_intel_pstate());
        let is_amd_cpu = vendor
            .as_deref()
            .map(|v| v.contains("AMD"))
            .unwrap_or_else(|| self.has_amd_pstate());
        let has_msr_undervolt = is_intel_cpu
            && (Path::new("/dev/cpu/0/msr").exists() || Path::new("/sys/module/msr").exists());

        HardwareCapabilities {
            cpu_count,
            cpu_ids,
            scaling_driver,
            available_governors,
            available_epp,
            has_intel_pstate: self.has_intel_pstate(),
            has_intel_no_turbo: Path::new("/sys/devices/system/cpu/intel_pstate/no_turbo").exists(),
            has_amd_pstate: self.has_amd_pstate(),
            has_cpufreq_boost: Path::new("/sys/devices/system/cpu/cpufreq/boost").exists(),
            has_pcie_aspm: self.has_pcie_aspm(),
            available_aspm_policies,
            has_sata_storage: self.has_sata_storage(),
            has_intel_hda_audio: self.has_intel_hda_audio(),
            has_usb_buses: self.has_usb_buses(),
            has_nmi_watchdog: Path::new("/proc/sys/kernel/nmi_watchdog").exists(),
            is_hybrid_cpu: Path::new("/sys/devices/cpu_core").exists()
                && Path::new("/sys/devices/cpu_atom").exists(),
            is_vm: detect_vm(),
            active_daemons: detect_active_power_daemons(),
            has_powerprofilesctl: command_exists("powerprofilesctl"),
            has_tuned_adm: command_exists("tuned-adm"),
            has_max_perf_pct: max_perf_pct_path().is_some(),
            has_intel_gpu_freq: intel_gpu_max_mhz.is_some(),
            intel_gpu_min_mhz,
            intel_gpu_max_mhz,
            has_amd_gpu_dpm: has_amd_gpu_dpm(),
            has_nvidia_smi,
            nvidia_min_w,
            nvidia_max_w,
            has_rapl_pl1: rapl_pl1_max_w.is_some(),
            rapl_pl1_max_w,
            has_rapl_pl2: rapl_pl2_max_w.is_some(),
            rapl_pl2_max_w,
            has_iw: command_exists("iw"),
            cpu_min_freq_khz,
            cpu_max_freq_khz,
            has_charge_limit: has_charge_threshold || has_conservation,
            charge_limit_conservation: has_conservation && !has_charge_threshold,
            has_intel_epb: has_intel_epb(),
            available_io_schedulers: find_io_schedulers(),
            is_intel_cpu,
            is_amd_cpu,
            has_wifi_device: has_wifi_device(),
            has_swappiness: Path::new("/proc/sys/vm/swappiness").exists(),
            has_writeback: Path::new("/proc/sys/vm/dirty_writeback_centisecs").exists(),
            has_cores_online: Path::new("/sys/devices/system/cpu/cpu1/online").exists(),
            has_msr_undervolt,
            has_nvidia_runtime_pm: nvidia_power_control_path().is_some(),
            has_hwp_dynamic_boost: Path::new(
                "/sys/devices/system/cpu/intel_pstate/hwp_dynamic_boost",
            )
            .is_file(),
            has_intel_energy_efficiency: Path::new(
                "/sys/devices/system/cpu/intel_pstate/energy_efficiency",
            )
            .is_file(),
        }
    }

    pub fn cpu_count(&self) -> usize {
        cpu_sysfs_ids().len().max(1)
    }

    pub fn has_intel_pstate(&self) -> bool {
        Path::new("/sys/devices/system/cpu/intel_pstate").exists()
    }

    pub fn has_amd_pstate(&self) -> bool {
        Path::new("/sys/devices/system/cpu/amd_pstate").exists()
    }

    pub fn has_pcie_aspm(&self) -> bool {
        Path::new("/sys/module/pcie_aspm/parameters/policy").exists()
    }

    pub fn has_sata_storage(&self) -> bool {
        if let Ok(entries) = fs::read_dir("/sys/class/scsi_host") {
            return entries.flatten().any(|e| {
                e.path().join("link_power_management_policy").exists()
            });
        }
        false
    }

    pub fn has_intel_hda_audio(&self) -> bool {
        Path::new("/sys/module/snd_hda_intel/parameters/power_save").exists()
    }

    pub fn has_intel_cpu(&self) -> bool {
        self.has_intel_pstate()
    }

    pub fn has_amd_cpu(&self) -> bool {
        Path::new("/sys/devices/system/cpu/cpufreq/boost").exists()
    }

    pub fn has_usb_buses(&self) -> bool {
        Path::new("/sys/bus/usb/devices").exists()
    }
}

impl Default for HardwareManager {
    fn default() -> Self {
        Self::new()
    }
}

fn cpu_sysfs_ids() -> Vec<usize> {
    let mut ids: Vec<usize> = Vec::new();
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if let Some(rest) = name.strip_prefix("cpu") {
                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(id) = rest.parse::<usize>() {
                        ids.push(id);
                    }
                }
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        ids.push(0);
    }
    ids
}

/// Returns all CPU ids present in sysfs (including offline CPUs).
pub fn cpu_sysfs_ids_public() -> Vec<usize> {
    cpu_sysfs_ids()
}

/// Returns the ids of CPUs that are currently online.
pub fn online_cpu_ids() -> Vec<usize> {
    cpu_sysfs_ids()
        .into_iter()
        .filter(|id| is_cpu_online(*id))
        .collect()
}

/// Returns whether a CPU is currently online according to sysfs. CPU 0 has no
/// online file and is always online.
pub fn is_cpu_online(cpu_id: usize) -> bool {
    let online_path = format!("/sys/devices/system/cpu/cpu{}/online", cpu_id);
    let online = Path::new(&online_path);
    if !online.exists() {
        return cpu_id == 0
            || Path::new(&format!("/sys/devices/system/cpu/cpu{}", cpu_id)).exists();
    }
    fs::read_to_string(online)
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}

fn read_trimmed(path: &str) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Reads the CPU vendor string from /proc/cpuinfo ("GenuineIntel", "AuthenticAMD").
pub fn detect_cpu_vendor() -> Option<String> {
    let content = fs::read_to_string("/proc/cpuinfo").ok()?;
    content.lines().find_map(|line| {
        let rest = line.strip_prefix("vendor_id")?;
        let value = rest.split_once(':')?.1.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn has_wifi_device() -> bool {
    if let Ok(entries) = fs::read_dir("/sys/class/net") {
        for entry in entries.flatten() {
            if entry.path().join("wireless").exists() {
                return true;
            }
        }
    }
    false
}

pub fn parse_whitespace_list(raw: &str) -> Vec<String> {
    raw.split_whitespace().map(|s| s.to_string()).collect()
}

/// Parses `/sys/module/pcie_aspm/parameters/policy`, e.g. `[default] performance powersave powersupersave`
pub fn parse_aspm_policies(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .map(|tok| tok.trim_matches(|c| c == '[' || c == ']').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Parses `/sys/devices/system/cpu/possible`, e.g. `0-15` -> Some(16), `0` -> Some(1)
pub fn parse_cpu_range_count(raw: &str) -> Option<usize> {
    let mut max_id = 0usize;
    let mut found = false;
    for part in raw.split(',') {
        let p = part.trim();
        if let Some((_start, end)) = p.split_once('-') {
            if let Ok(e) = end.parse::<usize>() {
                max_id = max_id.max(e);
                found = true;
            }
        } else if let Ok(v) = p.parse::<usize>() {
            max_id = max_id.max(v);
            found = true;
        }
    }
    found.then_some(max_id + 1)
}

pub fn max_perf_pct_path() -> Option<&'static str> {
    [
        "/sys/devices/system/cpu/intel_pstate/max_perf_pct",
        "/sys/devices/system/cpu/amd_pstate/max_perf_pct",
    ]
    .into_iter()
    .find(|p| Path::new(p).exists())
}

pub fn min_perf_pct_path() -> Option<&'static str> {
    [
        "/sys/devices/system/cpu/intel_pstate/min_perf_pct",
        "/sys/devices/system/cpu/amd_pstate/min_perf_pct",
    ]
    .into_iter()
    .find(|p| Path::new(p).exists())
}

fn find_intel_gpu_freq_bounds() -> (Option<u32>, Option<u32>) {
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let p = entry.path();
            let candidates = [
                (
                    p.join("gt_max_freq_mhz"),
                    p.join("gt_RPn_freq_mhz"),
                    p.join("gt_RP0_freq_mhz"),
                ),
                (
                    p.join("gt/gt0/rps_max_freq_mhz"),
                    p.join("gt/gt0/rps_RPn_freq_mhz"),
                    p.join("gt/gt0/rps_RP0_freq_mhz"),
                ),
            ];
            for (max_path, min_path, top_path) in candidates {
                if max_path.exists() && top_path.exists() {
                    let min_v = fs::read_to_string(&min_path)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                    let max_v = fs::read_to_string(&top_path)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                    if max_v.is_some() {
                        return (min_v, max_v);
                    }
                }
            }
        }
    }
    (None, None)
}

fn find_nvidia_power_bounds() -> (Option<u32>, Option<u32>) {
    let out = crate::backend::executor::execute_command(
        "nvidia-smi",
        &[
            "--query-gpu=power.min_limit,power.max_limit",
            "--format=csv,noheader,nounits",
        ],
    );
    if let Ok(text) = out {
        if let Some(first) = text.lines().next() {
            let mut parts = first.split(',').map(|s| s.trim());
            let min_w = parts.next().and_then(|s| s.parse::<f64>().ok()).map(|v| v.ceil() as u32);
            let max_w = parts.next().and_then(|s| s.parse::<f64>().ok()).map(|v| v.floor() as u32);
            if let (Some(mn), Some(mx)) = (min_w, max_w) {
                if mn > 0 && mx >= mn {
                    return (Some(mn), Some(mx));
                }
            }
        }
    }
    (None, None)
}

fn push_powercap_entry(
    path: PathBuf,
    out: &mut Vec<(PathBuf, String)>,
    seen: &mut std::collections::HashSet<PathBuf>,
) {
    if let Ok(name) = fs::read_to_string(path.join("name")) {
        let name = name.trim().to_string();
        if !name.is_empty() {
            let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if seen.insert(key) {
                out.push((path, name));
            }
        }
    }
}

/// Returns `(dir, name)` for all powercap entries, including the nested
/// `intel-rapl/intel-rapl:N` layout used by newer kernels.
pub fn powercap_entries() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let Ok(entries) = fs::read_dir("/sys/class/powercap") else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.join("name").exists() {
            push_powercap_entry(p, &mut out, &mut seen);
        } else if p.is_dir() {
            if let Ok(sub) = fs::read_dir(&p) {
                for s in sub.flatten() {
                    let sp = s.path();
                    if sp.join("name").exists() {
                        push_powercap_entry(sp, &mut out, &mut seen);
                    }
                }
            }
        }
    }
    out
}

fn find_rapl_pl1_max_w() -> Option<u32> {
    for (p, name) in powercap_entries() {
        if !name.to_lowercase().starts_with("package") {
            continue;
        }
        let pl1 = p.join("constraint_0_power_limit_uw");
        let max_p = p.join("constraint_0_max_power_uw");
        if !pl1.exists() {
            continue;
        }
        let max_uw = fs::read_to_string(&max_p)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v > 0)
            .or_else(|| {
                fs::read_to_string(&pl1)
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .filter(|&v| v > 0)
            });
        if let Some(uw) = max_uw {
            let w = (uw / 1_000_000) as u32;
            if w > 0 && w <= 500 {
                return Some(w);
            }
        }
    }
    None
}

/// Current RAPL PL1 limit in watts, if available.
pub fn current_rapl_pl1_w() -> Option<u32> {
    for (p, name) in powercap_entries() {
        if !name.to_lowercase().starts_with("package") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(p.join("constraint_0_power_limit_uw")) {
            if let Ok(uw) = raw.trim().parse::<u64>() {
                return Some((uw / 1_000_000) as u32);
            }
        }
    }
    None
}

fn find_rapl_pl2_max_w() -> Option<u32> {
    for (p, name) in powercap_entries() {
        if !name.to_lowercase().starts_with("package") {
            continue;
        }
        let pl2 = p.join("constraint_1_power_limit_uw");
        if !pl2.exists() {
            continue;
        }
        let read_uw = |path: PathBuf| -> Option<u64> {
            fs::read_to_string(path)
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .filter(|&v| v > 0)
        };
        let max_w = if let Some(uw) = read_uw(p.join("constraint_1_max_power_uw")) {
            (uw / 1_000_000) as u32
        } else {
            let pl1_w = read_uw(p.join("constraint_0_max_power_uw"))
                .map(|uw| (uw / 1_000_000) as u32)
                .unwrap_or(45);
            pl1_w.saturating_mul(2).max(90)
        };
        if (5..=250).contains(&max_w) {
            return Some(max_w);
        }
    }
    None
}

/// Current RAPL PL2 (short-term burst) limit in watts, if available.
pub fn current_rapl_pl2_w() -> Option<u32> {
    for (p, name) in powercap_entries() {
        if !name.to_lowercase().starts_with("package") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(p.join("constraint_1_power_limit_uw")) {
            if let Ok(uw) = raw.trim().parse::<u64>() {
                return Some((uw / 1_000_000) as u32);
            }
        }
    }
    None
}

/// Parses the "Current Power Limit : 50.00 W" line from `nvidia-smi -q -d POWER`.
fn parse_nvidia_detailed_power_limit(output: &str) -> Option<u32> {
    for line in output.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Current Power Limit") else {
            continue;
        };
        let (_, value) = rest.split_once(':')?;
        let clean = value.trim().trim_end_matches('W').trim();
        if let Ok(w) = clean.parse::<f64>() {
            if w > 0.0 && w < 1000.0 {
                return Some(w.round() as u32);
            }
        }
    }
    None
}

/// Current NVIDIA GPU power limit in watts, if `nvidia-smi` is available.
/// Some drivers return `[N/A]` for `--query-gpu=power.limit`; fall back to
/// parsing `nvidia-smi -q -d POWER` in that case.
pub fn current_nvidia_power_limit_w() -> Option<u32> {
    let text = crate::backend::executor::execute_command(
        "nvidia-smi",
        &["--query-gpu=power.limit", "--format=csv,noheader,nounits"],
    )
    .ok()?;
    if let Some(w) = text
        .lines()
        .next()
        .and_then(|line| line.trim().parse::<f64>().ok())
        .map(|v| v.round() as u32)
    {
        return Some(w);
    }
    let detailed = crate::backend::executor::execute_command("nvidia-smi", &["-q", "-d", "POWER"])
        .ok()?;
    parse_nvidia_detailed_power_limit(&detailed)
}

fn has_amd_gpu_dpm() -> bool {
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        return entries
            .flatten()
            .any(|e| e.path().join("device/power_dpm_force_performance_level").exists());
    }
    false
}

fn find_charge_control_end_threshold() -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    entries.flatten().find_map(|e| {
        if !e.file_name().to_string_lossy().starts_with("BAT") {
            return None;
        }
        let path = e.path().join("charge_control_end_threshold");
        path.exists().then_some(path)
    })
}

fn find_conservation_mode() -> Option<PathBuf> {
    if let Ok(entries) = fs::read_dir("/sys/bus/platform/drivers/ideapad_acpi") {
        if let Some(path) = entries.flatten().find_map(|e| {
            let p = e.path().join("conservation_mode");
            p.exists().then_some(p)
        }) {
            return Some(path);
        }
    }
    if let Ok(entries) = fs::read_dir("/sys/bus/platform/devices") {
        return entries.flatten().find_map(|e| {
            if !e.file_name().to_string_lossy().to_uppercase().contains("VPC2004") {
                return None;
            }
            let p = e.path().join("conservation_mode");
            p.exists().then_some(p)
        });
    }
    None
}

/// Maps Lenovo IdeaPad `conservation_mode` (0/1) to an approximate charge cap.
pub fn parse_conservation_limit(raw: &str) -> Option<u8> {
    match raw.trim() {
        "1" => Some(60),
        "0" => Some(100),
        _ => None,
    }
}

/// Reads the currently active battery charge limit percentage from the first
/// available backend (`charge_control_end_threshold`, then `conservation_mode`).
pub fn current_battery_charge_limit() -> Option<u8> {
    if let Some(path) = find_charge_control_end_threshold() {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(v) = raw.trim().parse::<u8>() {
                return Some(v);
            }
        }
    }
    if let Some(path) = find_conservation_mode() {
        if let Ok(raw) = fs::read_to_string(&path) {
            return parse_conservation_limit(&raw);
        }
    }
    None
}

fn has_intel_epb() -> bool {
    Path::new("/sys/devices/system/cpu/cpu0/cpufreq/energy_perf_bias").exists()
        || Path::new("/sys/devices/system/cpu/cpu0/power/energy_perf_bias").exists()
}

fn find_io_schedulers() -> Vec<String> {
    let mut common: Option<Vec<String>> = None;
    if let Ok(entries) = fs::read_dir("/sys/block") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with("loop") || name_str.starts_with("ram") {
                continue;
            }
            let sched_path = entry.path().join("queue/scheduler");
            if let Ok(raw) = fs::read_to_string(&sched_path) {
                let raw = raw.trim();
                if raw.contains('[') && raw.contains(']') {
                    let parsed = parse_aspm_policies(raw);
                    if parsed.is_empty() {
                        continue;
                    }
                    common = Some(match common {
                        None => parsed,
                        Some(existing) => existing
                            .into_iter()
                            .filter(|sched| parsed.iter().any(|p| p == sched))
                            .collect(),
                    });
                }
            }
        }
    }
    common.unwrap_or_default()
}

fn command_exists(name: &str) -> bool {
    if name.contains('/') {
        return Path::new(name).is_file();
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if dir.join(name).is_file() {
                return true;
            }
        }
    }
    for dir in [
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/local/sbin",
        "/usr/sbin",
        "/sbin",
    ] {
        if Path::new(dir).join(name).is_file() {
            return true;
        }
    }
    false
}

/// Resolves `iw` even when the desktop user's PATH omits /usr/sbin and /sbin.
pub fn iw_binary() -> &'static str {
    for path in [
        "/usr/sbin/iw",
        "/sbin/iw",
        "/usr/bin/iw",
        "/usr/local/sbin/iw",
        "/usr/local/bin/iw",
    ] {
        if Path::new(path).is_file() {
            return path;
        }
    }
    "iw"
}

/// Finds the NVIDIA PCI device's runtime power-control file (`auto` = allow
/// autosuspend, `on` = keep the dGPU awake).
pub fn nvidia_power_control_path() -> Option<String> {
    let entries = fs::read_dir("/sys/bus/pci/devices").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(vendor) = fs::read_to_string(path.join("vendor")) else {
            continue;
        };
        if vendor.trim() != "0x10de" {
            continue;
        }
        let class = fs::read_to_string(path.join("class")).unwrap_or_default();
        if !class.trim().starts_with("0x03") {
            continue;
        }
        let ctrl = path.join("power/control");
        if ctrl.is_file() {
            return Some(ctrl.to_string_lossy().to_string());
        }
    }
    None
}

pub fn read_nvidia_autosuspend() -> Option<bool> {
    let path = nvidia_power_control_path()?;
    let value = fs::read_to_string(path).ok()?;
    Some(value.trim() == "auto")
}

pub fn intel_pstate_toggle_path(file: &str) -> Option<String> {
    let path = format!("/sys/devices/system/cpu/intel_pstate/{}", file);
    Path::new(&path).is_file().then_some(path)
}

pub fn read_intel_pstate_toggle(file: &str) -> Option<bool> {
    let path = intel_pstate_toggle_path(file)?;
    let value = fs::read_to_string(path).ok()?;
    Some(value.trim() == "1")
}

fn detect_vm() -> bool {
    crate::backend::executor::execute_command("systemd-detect-virt", &[]).is_ok()
}

fn parse_active_power_daemons(
    output: &str,
    candidates: &[(&str, &str)],
) -> Vec<String> {
    let mut active = Vec::new();
    let mut current_unit = String::new();
    for line in output.lines() {
        if let Some(id) = line.strip_prefix("Id=") {
            current_unit = id.trim().trim_end_matches(".service").to_string();
        } else if let Some(state) = line.strip_prefix("ActiveState=") {
            if state.trim() == "active" {
                if let Some((_, label)) = candidates
                    .iter()
                    .find(|(unit, _)| *unit == current_unit.as_str())
                {
                    active.push((*label).to_string());
                }
            }
        }
    }
    active
}

fn detect_active_power_daemons() -> Vec<String> {
    let candidates = [
        ("power-profiles-daemon", "power-profiles-daemon"),
        ("tuned", "tuned"),
        ("tuned-ppd", "tuned-ppd"),
        ("tlp", "tlp"),
        ("auto-cpufreq", "auto-cpufreq"),
        ("snap.auto-cpufreq.daemon", "auto-cpufreq (snap)"),
        ("system76-power", "system76-power"),
        ("cpupower", "cpupower"),
        ("laptop-mode", "laptop-mode-tools"),
        ("nvidia-powerd", "nvidia-powerd"),
        ("thermald", "thermald"),
    ];
    let mut args = vec!["show", "-p", "Id", "-p", "ActiveState"];
    args.extend(candidates.iter().map(|(unit, _)| *unit));
    let Ok(out) = crate::backend::executor::execute_command("systemctl", &args) else {
        return Vec::new();
    };
    parse_active_power_daemons(&out, &candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aspm_policy_brackets() {
        let parsed = parse_aspm_policies("[default] performance powersave powersupersave");
        assert_eq!(
            parsed,
            vec!["default", "performance", "powersave", "powersupersave"]
        );
    }

    #[test]
    fn parses_cpu_possible_ranges() {
        assert_eq!(parse_cpu_range_count("0-7"), Some(8));
        assert_eq!(parse_cpu_range_count("0"), Some(1));
        assert_eq!(parse_cpu_range_count("0-3,8-11"), Some(12));
        assert_eq!(parse_cpu_range_count(""), None);
    }

    #[test]
    fn parses_conservation_mode_values() {
        assert_eq!(parse_conservation_limit("1\n"), Some(60));
        assert_eq!(parse_conservation_limit("0\n"), Some(100));
        assert_eq!(parse_conservation_limit("2"), None);
        assert_eq!(parse_conservation_limit(""), None);
    }

    #[test]
    fn parses_nvidia_detailed_power_limit() {
        let sample = "    GPU Power Readings\n        Current Power Limit               : 37.50 W\n        Min Power Limit                   : 1.00 W\n";
        assert_eq!(parse_nvidia_detailed_power_limit(sample), Some(38));
        assert_eq!(parse_nvidia_detailed_power_limit("Current Power Limit : N/A"), None);
        assert_eq!(parse_nvidia_detailed_power_limit(""), None);
    }

    #[test]
    fn parses_batched_systemctl_active_states() {
        let candidates = [
            ("power-profiles-daemon", "power-profiles-daemon"),
            ("tlp", "tlp"),
            ("snap.auto-cpufreq.daemon", "auto-cpufreq (snap)"),
            ("thermald", "thermald"),
        ];
        let output = "Id=power-profiles-daemon.service\nActiveState=active\n\nId=tlp.service\nActiveState=inactive\n\nId=snap.auto-cpufreq.daemon.service\nActiveState=active\n\nId=thermald.service\nActiveState=inactive\n";
        assert_eq!(
            parse_active_power_daemons(output, &candidates),
            vec!["power-profiles-daemon".to_string(), "auto-cpufreq (snap)".to_string()]
        );
    }
}
