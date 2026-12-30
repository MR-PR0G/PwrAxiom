use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default)]
pub struct HardwareCapabilities {
    pub cpu_count: usize,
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
    pub has_iw: bool,
    pub cpu_min_freq_khz: Option<u64>,
    pub cpu_max_freq_khz: Option<u64>,
    pub has_charge_limit: bool,
    pub has_intel_epb: bool,
    pub available_io_schedulers: Vec<String>,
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
        let cpu_count = self.cpu_count();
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
        let rapl_pl1_max_w = find_rapl_pl1_max_w();

        HardwareCapabilities {
            cpu_count,
            scaling_driver,
            available_governors,
            available_epp,
            has_intel_pstate: self.has_intel_pstate(),
            has_intel_no_turbo: Path::new("/sys/devices/system/cpu/intel_pstate/no_turbo").exists(),
            has_amd_pstate: self.has_amd_pstate(),
            has_cpufreq_boost: self.has_amd_cpu(),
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
            has_max_perf_pct: Path::new("/sys/devices/system/cpu/intel_pstate/max_perf_pct")
                .exists(),
            has_intel_gpu_freq: intel_gpu_max_mhz.is_some(),
            intel_gpu_min_mhz,
            intel_gpu_max_mhz,
            has_amd_gpu_dpm: has_amd_gpu_dpm(),
            has_nvidia_smi,
            nvidia_min_w,
            nvidia_max_w,
            has_rapl_pl1: rapl_pl1_max_w.is_some(),
            rapl_pl1_max_w,
            has_iw: command_exists("iw"),
            cpu_min_freq_khz,
            cpu_max_freq_khz,
            has_charge_limit: has_charge_limit(),
            has_intel_epb: has_intel_epb(),
            available_io_schedulers: find_io_schedulers(),
        }
    }

    pub fn cpu_count(&self) -> usize {
        if let Some(possible) = read_trimmed("/sys/devices/system/cpu/possible") {
            if let Some(n) = parse_cpu_range_count(&possible) {
                return n;
            }
        }
        let mut count = 0;
        while Path::new(&format!("/sys/devices/system/cpu/cpu{}", count)).exists() {
            count += 1;
        }
        count.max(1)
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

fn read_trimmed(path: &str) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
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

fn find_intel_gpu_freq_bounds() -> (Option<u32>, Option<u32>) {
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let p = entry.path();
            let min_p = p.join("gt_RPn_freq_mhz");
            let max_p = p.join("gt_RP0_freq_mhz");
            if p.join("gt_max_freq_mhz").exists() && max_p.exists() {
                let min_v = fs::read_to_string(&min_p)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok());
                let max_v = fs::read_to_string(&max_p)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok());
                if max_v.is_some() {
                    return (min_v, max_v);
                }
            }
        }
    }
    (None, None)
}

fn find_nvidia_power_bounds() -> (Option<u32>, Option<u32>) {
    let out = Command::new("nvidia-smi")
        .args(["--query-gpu=power.min_limit,power.max_limit", "--format=csv,noheader,nounits"])
        .output();
    if let Ok(o) = out {
        if o.status.success() {
            let line = String::from_utf8_lossy(&o.stdout);
            if let Some(first) = line.lines().next() {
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
    }
    (None, None)
}

fn find_rapl_pl1_max_w() -> Option<u32> {
    let entries = fs::read_dir("/sys/class/powercap").ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = fs::read_to_string(p.join("name")).ok()?.trim().to_lowercase();
        if !name.starts_with("package") {
            continue;
        }
        let pl1 = p.join("constraint_0_power_limit_uw");
        let max_p = p.join("constraint_0_max_power_uw");
        if pl1.exists() {
            let max_uw = fs::read_to_string(&max_p)
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .or_else(|| {
                    fs::read_to_string(&pl1)
                        .ok()
                        .and_then(|s| s.trim().parse::<u64>().ok())
                })?;
            let w = (max_uw / 1_000_000) as u32;
            if w > 0 && w <= 500 {
                return Some(w);
            }
        }
    }
    None
}

fn has_amd_gpu_dpm() -> bool {
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        return entries
            .flatten()
            .any(|e| e.path().join("device/power_dpm_force_performance_level").exists());
    }
    false
}

fn has_charge_limit() -> bool {
    if let Ok(entries) = fs::read_dir("/sys/class/power_supply") {
        return entries.flatten().any(|e| {
            e.file_name().to_string_lossy().starts_with("BAT")
                && e.path().join("charge_control_end_threshold").exists()
        });
    }
    false
}

fn has_intel_epb() -> bool {
    Path::new("/sys/devices/system/cpu/cpu0/cpufreq/energy_perf_bias").exists()
        || Path::new("/sys/devices/system/cpu/cpu0/power/energy_perf_bias").exists()
}

fn find_io_schedulers() -> Vec<String> {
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
                    if !parsed.is_empty() {
                        return parsed;
                    }
                }
            }
        }
    }
    Vec::new()
}

fn command_exists(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn detect_vm() -> bool {
    if let Ok(out) = Command::new("systemd-detect-virt").arg("-q").status() {
        return out.success();
    }
    false
}

fn detect_active_power_daemons() -> Vec<String> {
    let candidates = [
        ("power-profiles-daemon", "power-profiles-daemon"),
        ("tuned", "tuned"),
        ("tlp", "tlp"),
    ];
    let mut active = Vec::new();
    for (unit, label) in candidates {
        if let Ok(status) = Command::new("systemctl")
            .args(["is-active", "--quiet", unit])
            .status()
        {
            if status.success() {
                active.push(label.to_string());
            }
        }
    }
    active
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
}
