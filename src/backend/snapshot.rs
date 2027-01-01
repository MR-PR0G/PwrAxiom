use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const GOVERNOR_PATH: &str = "/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor";
const GOVERNOR_GLOB: &str = "/sys/devices/system/cpu/cpu*/cpufreq/scaling_governor";
const EPP_PATH: &str = "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference";
const EPP_GLOB: &str = "/sys/devices/system/cpu/cpu*/cpufreq/energy_performance_preference";
const MAX_PERF_PCT_PATH: &str = "/sys/devices/system/cpu/intel_pstate/max_perf_pct";
const MIN_PERF_PCT_PATH: &str = "/sys/devices/system/cpu/intel_pstate/min_perf_pct";
const NO_TURBO_PATH: &str = "/sys/devices/system/cpu/intel_pstate/no_turbo";
const HWP_DYNAMIC_BOOST_PATH: &str = "/sys/devices/system/cpu/intel_pstate/hwp_dynamic_boost";
const ENERGY_EFFICIENCY_PATH: &str = "/sys/devices/system/cpu/intel_pstate/energy_efficiency";
const BOOST_PATH: &str = "/sys/devices/system/cpu/cpufreq/boost";
const ASPM_POLICY_PATH: &str = "/sys/module/pcie_aspm/parameters/policy";
const SCSI_HOST_DIR: &str = "/sys/class/scsi_host";
const SATA_ALPM_GLOB: &str = "/sys/class/scsi_host/host*/link_power_management_policy";
const HDA_POWER_SAVE_PATH: &str = "/sys/module/snd_hda_intel/parameters/power_save";
const DIRTY_WRITEBACK_PATH: &str = "/proc/sys/vm/dirty_writeback_centisecs";
const NMI_WATCHDOG_PATH: &str = "/proc/sys/kernel/nmi_watchdog";
const SWAPPINESS_PATH: &str = "/proc/sys/vm/swappiness";
const DRM_DIR: &str = "/sys/class/drm";
const INTEL_GPU_MAX_FREQ_GLOB: &str = "/sys/class/drm/card*/gt_max_freq_mhz";
const INTEL_GPU_MIN_FREQ_GLOB: &str = "/sys/class/drm/card*/gt_min_freq_mhz";
const AMD_GPU_DPM_GLOB: &str = "/sys/class/drm/card*/device/power_dpm_force_performance_level";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemBaseline {
    pub governor: Option<String>,
    pub epp: Option<String>,
    pub max_perf_pct: Option<u8>,
    pub no_turbo: Option<u8>,
    pub boost: Option<u8>,
    pub aspm_policy: Option<String>,
    pub sata_alpm: Option<String>,
    pub hda_power_save: Option<u8>,
    pub dirty_writeback_cs: Option<u32>,
    pub nmi_watchdog: Option<u8>,
    #[serde(default)]
    pub min_perf_pct: Option<u8>,
    #[serde(default)]
    pub wifi_power_save: Option<String>,
    #[serde(default)]
    pub swappiness: Option<u8>,
    #[serde(default)]
    pub intel_gpu_max_mhz: Option<u32>,
    #[serde(default)]
    pub intel_gpu_min_mhz: Option<u32>,
    #[serde(default)]
    pub nvidia_power_control: Option<String>,
    #[serde(default)]
    pub amd_gpu_dpm: Option<String>,
    #[serde(default)]
    pub battery_charge_limit_pct: Option<u8>,
    #[serde(default)]
    pub rapl_pl1_w: Option<u32>,
    #[serde(default)]
    pub rapl_pl2_w: Option<u32>,
    #[serde(default)]
    pub nvidia_pl_w: Option<u32>,
    #[serde(default)]
    pub ppd_profile: Option<String>,
    #[serde(default)]
    pub intel_epb: Option<u8>,
    #[serde(default)]
    pub io_scheduler: Option<String>,
    #[serde(default)]
    pub undervolt_mv: Option<i32>,
    #[serde(default)]
    pub hwp_dynamic_boost: Option<u8>,
    #[serde(default)]
    pub intel_energy_efficiency: Option<u8>,
    #[serde(default)]
    pub online_cpus: Option<Vec<usize>>,
    #[serde(default)]
    pub cpu_count: Option<usize>,
    #[serde(default)]
    pub usb_power_control: Option<Vec<(String, String)>>,
    #[serde(default)]
    pub io_schedulers: Option<Vec<(String, String)>>,
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Extracts the active bracketed token from sysfs policy strings such as
/// `[default] performance powersave`, or returns the trimmed text otherwise.
fn parse_active_policy(raw: String) -> String {
    if let (Some(start), Some(end)) = (raw.find('['), raw.find(']')) {
        if end > start {
            return raw[start + 1..end].trim().to_string();
        }
    }
    raw
}

fn read_first_sata_alpm() -> Option<String> {
    let entries = fs::read_dir(SCSI_HOST_DIR).ok()?;
    for entry in entries.flatten() {
        let policy_path = entry.path().join("link_power_management_policy");
        if let Some(raw) = read_trimmed(&policy_path) {
            return Some(parse_active_policy(raw));
        }
    }
    None
}

fn read_first_intel_gpu_max_mhz() -> Option<u32> {
    let entries = fs::read_dir(DRM_DIR).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        for freq_path in [p.join("gt_max_freq_mhz"), p.join("gt/gt0/rps_max_freq_mhz")] {
            if let Some(val) = read_trimmed(&freq_path).and_then(|s| s.parse::<u32>().ok()) {
                return Some(val);
            }
        }
    }
    None
}

fn read_first_intel_gpu_min_mhz() -> Option<u32> {
    let entries = fs::read_dir(DRM_DIR).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        for freq_path in [p.join("gt_min_freq_mhz"), p.join("gt/gt0/rps_min_freq_mhz")] {
            if let Some(val) = read_trimmed(&freq_path).and_then(|s| s.parse::<u32>().ok()) {
                return Some(val);
            }
        }
    }
    None
}

fn read_first_amd_gpu_dpm() -> Option<String> {
    let entries = fs::read_dir(DRM_DIR).ok()?;
    for entry in entries.flatten() {
        let dpm_path = entry.path().join("device/power_dpm_force_performance_level");
        if let Some(val) = read_trimmed(&dpm_path) {
            return Some(val);
        }
    }
    None
}

fn read_wifi_power_save() -> Option<String> {
    let iw = crate::backend::hardware::iw_binary();
    let stdout = crate::backend::executor::execute_command(iw, &["dev"]).ok()?;
    let iface = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("Interface ").map(str::trim))?;
    let ps_stdout =
        crate::backend::executor::execute_command(iw, &["dev", iface, "get", "power_save"]).ok()?;
    ps_stdout.lines().find_map(|line| {
        let val = line.trim().strip_prefix("Power save:")?.trim();
        matches!(val, "on" | "off").then(|| val.to_string())
    })
}

fn read_ppd_profile() -> Option<String> {
    let val = crate::backend::executor::execute_command("powerprofilesctl", &["get"]).ok()?;
    let val = val.trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

fn read_intel_epb() -> Option<u8> {
    read_trimmed(Path::new(
        "/sys/devices/system/cpu/cpu0/power/energy_perf_bias",
    ))
    .or_else(|| {
        read_trimmed(Path::new(
            "/sys/devices/system/cpu/cpu0/cpufreq/energy_perf_bias",
        ))
    })
    .and_then(|s| s.parse().ok())
}

fn read_first_io_scheduler() -> Option<String> {
    for pattern in ["/sys/block/sd", "/sys/block/nvme", "/sys/block/vd"] {
        let Ok(entries) = fs::read_dir("/sys/block") else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with(pattern.trim_start_matches("/sys/block/")) {
                continue;
            }
            if let Some(raw) = read_trimmed(&entry.path().join("queue/scheduler")) {
                return Some(parse_active_policy(raw));
            }
        }
    }
    None
}

fn read_usb_power_controls() -> Option<Vec<(String, String)>> {
    let entries = fs::read_dir("/sys/bus/usb/devices").ok()?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '_'))
        {
            continue;
        }
        if let Some(val) = read_trimmed(&entry.path().join("power/control")) {
            out.push((name, val));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    (!out.is_empty()).then_some(out)
}

fn read_io_schedulers() -> Option<Vec<(String, String)>> {
    let entries = fs::read_dir("/sys/block").ok()?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("sd") && !name.starts_with("nvme") && !name.starts_with("vd") {
            continue;
        }
        if let Some(raw) = read_trimmed(&entry.path().join("queue/scheduler")) {
            out.push((name, parse_active_policy(raw)));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    (!out.is_empty()).then_some(out)
}

/// Captures the current system power-tuning baseline from sysfs/procfs.
pub fn capture() -> SystemBaseline {
    SystemBaseline {
        governor: read_trimmed(Path::new(GOVERNOR_PATH)),
        epp: read_trimmed(Path::new(EPP_PATH)),
        max_perf_pct: read_trimmed(Path::new(
            crate::backend::hardware::max_perf_pct_path().unwrap_or(MAX_PERF_PCT_PATH),
        ))
        .and_then(|s| s.parse().ok()),
        no_turbo: read_trimmed(Path::new(NO_TURBO_PATH)).and_then(|s| s.parse().ok()),
        boost: read_trimmed(Path::new(BOOST_PATH)).and_then(|s| s.parse().ok()),
        aspm_policy: read_trimmed(Path::new(ASPM_POLICY_PATH)).map(parse_active_policy),
        sata_alpm: read_first_sata_alpm(),
        hda_power_save: read_trimmed(Path::new(HDA_POWER_SAVE_PATH)).and_then(|s| s.parse().ok()),
        dirty_writeback_cs: read_trimmed(Path::new(DIRTY_WRITEBACK_PATH))
            .and_then(|s| s.parse().ok()),
        nmi_watchdog: read_trimmed(Path::new(NMI_WATCHDOG_PATH)).and_then(|s| s.parse().ok()),
        min_perf_pct: read_trimmed(Path::new(
            crate::backend::hardware::min_perf_pct_path().unwrap_or(MIN_PERF_PCT_PATH),
        ))
        .and_then(|s| s.parse().ok()),
        wifi_power_save: read_wifi_power_save(),
        swappiness: read_trimmed(Path::new(SWAPPINESS_PATH)).and_then(|s| s.parse().ok()),
        intel_gpu_max_mhz: read_first_intel_gpu_max_mhz(),
        intel_gpu_min_mhz: read_first_intel_gpu_min_mhz(),
        nvidia_power_control: crate::backend::hardware::nvidia_power_control_path()
            .and_then(|p| read_trimmed(Path::new(&p))),
        amd_gpu_dpm: read_first_amd_gpu_dpm(),
        battery_charge_limit_pct: crate::backend::hardware::current_battery_charge_limit(),
        rapl_pl1_w: crate::backend::hardware::current_rapl_pl1_w(),
        rapl_pl2_w: crate::backend::hardware::current_rapl_pl2_w(),
        nvidia_pl_w: crate::backend::hardware::current_nvidia_power_limit_w(),
        ppd_profile: read_ppd_profile(),
        intel_epb: read_intel_epb(),
        io_scheduler: read_first_io_scheduler(),
        undervolt_mv: crate::backend::undervolt::read_offsets()
            .ok()
            .map(|(core, _)| core),
        hwp_dynamic_boost: read_trimmed(Path::new(HWP_DYNAMIC_BOOST_PATH))
            .and_then(|s| s.parse().ok()),
        intel_energy_efficiency: read_trimmed(Path::new(ENERGY_EFFICIENCY_PATH))
            .and_then(|s| s.parse().ok()),
        online_cpus: Some(crate::backend::hardware::online_cpu_ids()),
        cpu_count: Some(crate::backend::hardware::cpu_sysfs_ids_public().len()),
        usb_power_control: read_usb_power_controls(),
        io_schedulers: read_io_schedulers(),
    }
}

pub fn baseline_path() -> PathBuf {
    crate::config::config_dir().join("baseline.json")
}

pub fn load() -> Option<SystemBaseline> {
    let content = fs::read_to_string(baseline_path()).ok()?;
    serde_json::from_str(&content).ok()
}

/// Saves the current system baseline ONLY if `baseline.json` does not exist yet;
/// otherwise loads and returns the existing baseline, backfilling any fields
/// missing from older baseline files (e.g. newly tracked settings) from the
/// current live state without overwriting already-recorded values.
pub fn ensure_saved() -> SystemBaseline {
    let path = baseline_path();
    if path.exists() {
        if let Some(existing) = load() {
            let current = capture();
            let merged = merge_missing_fields(existing, &current);
            if let Ok(json) = serde_json::to_string_pretty(&merged) {
                let _ = fs::write(&path, json);
            }
            return merged;
        }
    }
    let baseline = capture();
    if let Ok(json) = serde_json::to_string_pretty(&baseline) {
        let _ = fs::write(path, json);
    }
    baseline
}

fn merge_missing_fields(existing: SystemBaseline, current: &SystemBaseline) -> SystemBaseline {
    let Ok(mut existing_val) = serde_json::to_value(&existing) else {
        return existing;
    };
    let Ok(current_val) = serde_json::to_value(current) else {
        return existing;
    };
    let (Some(existing_obj), Some(current_obj)) =
        (existing_val.as_object_mut(), current_val.as_object())
    else {
        return existing;
    };
    for (key, val) in current_obj {
        let is_missing = existing_obj.get(key).map(|v| v.is_null()).unwrap_or(true);
        if is_missing && !val.is_null() {
            existing_obj.insert(key.clone(), val.clone());
        }
    }
    serde_json::from_value(existing_val).unwrap_or(existing)
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn push_single_write(out: &mut String, path: &str, value: &str) {
    let quoted_path = sh_quote(path);
    out.push_str(&format!(
        "[ -w {quoted_path} ] && printf '%s\\n' {} > {quoted_path} || true\n",
        sh_quote(value)
    ));
}

fn push_glob_write(out: &mut String, glob: &str, value: &str) {
    out.push_str(&format!(
        "for f in {glob}; do [ -w \"$f\" ] && printf '%s\\n' {} > \"$f\" || true; done\n",
        sh_quote(value)
    ));
}

/// Generates a safe shell script that restores every recorded field in `b`,
/// guarding each write with `[ -w ... ]`.
pub fn build_restore_script(b: &SystemBaseline) -> String {
    let mut script = String::from("#!/bin/sh\nset -u\n");

    if let Some(ref gov) = b.governor {
        push_glob_write(&mut script, GOVERNOR_GLOB, gov);
    }
    if let Some(ref epp) = b.epp {
        push_glob_write(&mut script, EPP_GLOB, epp);
    }
    if let Some(pct) = b.max_perf_pct {
        let path = crate::backend::hardware::max_perf_pct_path().unwrap_or(MAX_PERF_PCT_PATH);
        push_single_write(&mut script, path, &pct.to_string());
    }
    if let Some(no_turbo) = b.no_turbo {
        push_single_write(&mut script, NO_TURBO_PATH, &no_turbo.to_string());
    }
    if let Some(boost) = b.boost {
        push_single_write(&mut script, BOOST_PATH, &boost.to_string());
    }
    if let Some(ref policy) = b.aspm_policy {
        push_single_write(&mut script, ASPM_POLICY_PATH, policy);
    }
    if let Some(ref alpm) = b.sata_alpm {
        push_glob_write(&mut script, SATA_ALPM_GLOB, alpm);
    }
    if let Some(hda) = b.hda_power_save {
        push_single_write(&mut script, HDA_POWER_SAVE_PATH, &hda.to_string());
    }
    if let Some(cs) = b.dirty_writeback_cs {
        push_single_write(&mut script, DIRTY_WRITEBACK_PATH, &cs.to_string());
    }
    if let Some(nmi) = b.nmi_watchdog {
        push_single_write(&mut script, NMI_WATCHDOG_PATH, &nmi.to_string());
    }
    if let Some(min_pct) = b.min_perf_pct {
        let path = crate::backend::hardware::min_perf_pct_path().unwrap_or(MIN_PERF_PCT_PATH);
        push_single_write(&mut script, path, &min_pct.to_string());
    }
    if let Some(ref wifi) = b.wifi_power_save {
        let iw = crate::backend::hardware::iw_binary();
        script.push_str(&format!(
            "IW={}; [ -x \"$IW\" ] || IW=iw; if command -v \"$IW\" >/dev/null 2>&1; then for iface in $($IW dev 2>/dev/null | awk '$1==\"Interface\"{{print $2}}'); do \"$IW\" dev \"$iface\" set power_save {} 2>/dev/null || true; done; fi\n",
            iw, sh_quote(wifi)
        ));
    }
    if let Some(sw) = b.swappiness {
        push_single_write(&mut script, SWAPPINESS_PATH, &sw.to_string());
    }
    if let Some(mhz) = b.intel_gpu_max_mhz {
        push_glob_write(&mut script, INTEL_GPU_MAX_FREQ_GLOB, &mhz.to_string());
        push_glob_write(
            &mut script,
            "/sys/class/drm/card*/gt/gt0/rps_max_freq_mhz",
            &mhz.to_string(),
        );
    }
    if let Some(mhz) = b.intel_gpu_min_mhz {
        push_glob_write(&mut script, INTEL_GPU_MIN_FREQ_GLOB, &mhz.to_string());
        push_glob_write(
            &mut script,
            "/sys/class/drm/card*/gt/gt0/rps_min_freq_mhz",
            &mhz.to_string(),
        );
    }
    if let Some(ref ctrl) = b.nvidia_power_control {
        if let Some(path) = crate::backend::hardware::nvidia_power_control_path() {
            push_single_write(&mut script, &path, ctrl);
        }
    }
    if let Some(ref dpm) = b.amd_gpu_dpm {
        push_glob_write(&mut script, AMD_GPU_DPM_GLOB, dpm);
    }
    if let Some(limit) = b.battery_charge_limit_pct {
        push_glob_write(
            &mut script,
            "/sys/class/power_supply/BAT*/charge_control_end_threshold",
            &limit.to_string(),
        );
        let mode = if limit < 100 { 1 } else { 0 };
        script.push_str(&format!(
            "for f in /sys/bus/platform/drivers/ideapad_acpi/*/conservation_mode /sys/bus/platform/devices/VPC2004:*/conservation_mode; do [ -w \"$f\" ] && printf '%s\\n' '{}' > \"$f\" || true; done\n",
            mode
        ));
    }
    if let Some(pl1_w) = b.rapl_pl1_w {
        let target_uw = pl1_w as u64 * 1_000_000;
        script.push_str(&format!(
            "for p in /sys/class/powercap/intel-rapl:* /sys/class/powercap/intel-rapl/intel-rapl:*; do [ -f \"$p/name\" ] || continue; grep -q '^package' \"$p/name\" || continue; [ -w \"$p/constraint_0_power_limit_uw\" ] && printf '%s\\n' '{}' > \"$p/constraint_0_power_limit_uw\" || true; done\n",
            target_uw
        ));
    }
    if let Some(pl2_w) = b.rapl_pl2_w {
        let target_uw = pl2_w as u64 * 1_000_000;
        script.push_str(&format!(
            "for p in /sys/class/powercap/intel-rapl:* /sys/class/powercap/intel-rapl/intel-rapl:*; do [ -f \"$p/name\" ] || continue; grep -q '^package' \"$p/name\" || continue; [ -w \"$p/constraint_1_power_limit_uw\" ] && printf '%s\\n' '{}' > \"$p/constraint_1_power_limit_uw\" || true; done\n",
            target_uw
        ));
    }
    if let Some(nv_w) = b.nvidia_pl_w {
        script.push_str(&format!(
            "if command -v nvidia-smi >/dev/null 2>&1; then nvidia-smi -pl {} >/dev/null 2>&1 || true; fi\n",
            nv_w
        ));
    }
    if let Some(epb) = b.intel_epb {
        push_glob_write(
            &mut script,
            "/sys/devices/system/cpu/cpu*/power/energy_perf_bias",
            &epb.to_string(),
        );
        push_glob_write(
            &mut script,
            "/sys/devices/system/cpu/cpu*/cpufreq/energy_perf_bias",
            &epb.to_string(),
        );
    }
    if let Some(hwp) = b.hwp_dynamic_boost {
        push_single_write(&mut script, HWP_DYNAMIC_BOOST_PATH, &hwp.to_string());
    }
    if let Some(ee) = b.intel_energy_efficiency {
        push_single_write(&mut script, ENERGY_EFFICIENCY_PATH, &ee.to_string());
    }
    if let Some(ref schedulers) = b.io_schedulers {
        for (name, sched) in schedulers {
            if !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '_'))
            {
                continue;
            }
            let path = format!("/sys/block/{}/queue/scheduler", name);
            push_single_write(&mut script, &path, sched);
        }
    } else if let Some(ref sched) = b.io_scheduler {
        script.push_str(&format!(
            "for f in /sys/block/sd*/queue/scheduler /sys/block/nvme*/queue/scheduler /sys/block/vd*/queue/scheduler; do [ -w \"$f\" ] && printf '%s\\n' {} > \"$f\" || true; done\n",
            sh_quote(sched)
        ));
    }
    if let Some(ref controls) = b.usb_power_control {
        for (name, val) in controls {
            if !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '_'))
            {
                continue;
            }
            let path = format!("/sys/bus/usb/devices/{}/power/control", name);
            push_single_write(&mut script, &path, val);
        }
    }
    if let Some(ref online) = b.online_cpus {
        let mut ids: std::collections::BTreeSet<usize> = online.iter().copied().collect();
        if let Some(total) = b.cpu_count {
            for id in 1..total {
                ids.insert(id);
            }
        }
        for id in crate::backend::hardware::cpu_sysfs_ids_public() {
            if id > 0 {
                ids.insert(id);
            }
        }
        for id in ids {
            if id == 0 {
                continue;
            }
            let val = if online.contains(&id) { 1 } else { 0 };
            script.push_str(&format!(
                "f=/sys/devices/system/cpu/cpu{id}/online; if [ -w \"$f\" ]; then cur=$(cat \"$f\" 2>/dev/null || echo 0); if [ \"$cur\" != \"{val}\" ]; then echo {val} > \"$f\" 2>/dev/null || true; fi; fi\n"
            ));
        }
    }
    if let Some(uv) = b.undervolt_mv {
        script.push_str(&format!(
            "if command -v pwraxiom >/dev/null 2>&1; then pwraxiom --msr-undervolt '{}' >/dev/null 2>&1 || true; fi\n",
            uv
        ));
    }

    script
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_restore_script_for_recorded_fields() {
        let baseline = SystemBaseline {
            governor: Some("powersave".to_string()),
            epp: Some("balance_power".to_string()),
            max_perf_pct: Some(100),
            no_turbo: Some(0),
            boost: None,
            aspm_policy: Some("default".to_string()),
            sata_alpm: Some("med_power_with_dipm".to_string()),
            hda_power_save: Some(1),
            dirty_writeback_cs: Some(500),
            nmi_watchdog: Some(1),
            min_perf_pct: Some(20),
            wifi_power_save: Some("off".to_string()),
            swappiness: Some(60),
            intel_gpu_max_mhz: Some(1150),
            intel_gpu_min_mhz: Some(350),
            nvidia_power_control: Some("on".to_string()),
            amd_gpu_dpm: Some("auto".to_string()),
            battery_charge_limit_pct: Some(80),
            rapl_pl1_w: Some(45),
            rapl_pl2_w: Some(70),
            nvidia_pl_w: Some(50),
            ppd_profile: Some("balanced".to_string()),
            intel_epb: Some(6),
            io_scheduler: Some("mq-deadline".to_string()),
            undervolt_mv: Some(-50),
            hwp_dynamic_boost: Some(1),
            intel_energy_efficiency: Some(0),
            online_cpus: Some(vec![0, 1, 2, 3]),
            cpu_count: Some(4),
            usb_power_control: Some(vec![("1-1".to_string(), "auto".to_string())]),
            io_schedulers: Some(vec![("nvme0n1".to_string(), "mq-deadline".to_string())]),
        };

        let script = build_restore_script(&baseline);
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains("[ -w \"$f\" ]"));
        assert!(script.contains("powersave"));
        assert!(script.contains("balance_power"));
        assert!(script.contains(MAX_PERF_PCT_PATH));
        assert!(script.contains(NO_TURBO_PATH));
        assert!(!script.contains(BOOST_PATH));
        assert!(script.contains(ASPM_POLICY_PATH));
        assert!(script.contains("med_power_with_dipm"));
        assert!(script.contains(HDA_POWER_SAVE_PATH));
        assert!(script.contains(DIRTY_WRITEBACK_PATH));
        assert!(script.contains(NMI_WATCHDOG_PATH));
        assert!(script.contains(MIN_PERF_PCT_PATH));
        assert!(script.contains("set power_save 'off'"));
        assert!(script.contains(SWAPPINESS_PATH));
        assert!(script.contains(INTEL_GPU_MAX_FREQ_GLOB));
        assert!(script.contains(INTEL_GPU_MIN_FREQ_GLOB));
        assert!(script.contains(AMD_GPU_DPM_GLOB));
        assert!(script.contains("/sys/class/power_supply/BAT*/charge_control_end_threshold"));
        assert!(script.contains("conservation_mode"));
        assert!(script.contains("constraint_0_power_limit_uw"));
        assert!(script.contains("constraint_1_power_limit_uw"));
        assert!(script.contains("nvidia-smi -pl 50"));
        assert!(script.contains("energy_perf_bias"));
        assert!(script.contains("/sys/devices/system/cpu/cpu*/cpufreq/energy_perf_bias"));
        assert!(script.contains("mq-deadline"));
        assert!(script.contains("/sys/block/nvme0n1/queue/scheduler"));
        assert!(script.contains("--msr-undervolt"));
        assert!(script.contains(HWP_DYNAMIC_BOOST_PATH));
        assert!(script.contains(ENERGY_EFFICIENCY_PATH));
        assert!(script.contains("/sys/bus/usb/devices/1-1/power/control"));
        assert!(script.contains("'auto'"));
    }

    #[test]
    fn restore_script_reinstates_online_cpus_and_quotes_values() {
        let baseline = SystemBaseline {
            sata_alpm: Some("min_power'; touch /tmp/pwn; '".to_string()),
            online_cpus: Some(vec![0, 1]),
            cpu_count: Some(4),
            ..Default::default()
        };
        let script = build_restore_script(&baseline);
        assert!(script.contains("/sys/devices/system/cpu/cpu2/online"));
        assert!(script.contains("echo 0 > \"$f\""));
        assert!(script.contains("/sys/devices/system/cpu/cpu3/online"));
        assert!(script.contains("min_power'\\''; touch /tmp/pwn; '\\''"));
        assert!(!script.contains("min_power'; touch /tmp/pwn; '"));
    }

    #[test]
    fn empty_baseline_produces_minimal_script() {
        let script = build_restore_script(&SystemBaseline::default());
        assert_eq!(script, "#!/bin/sh\nset -u\n");
    }

    #[test]
    fn parses_bracketed_policy() {
        assert_eq!(
            parse_active_policy("[default] performance powersave".to_string()),
            "default"
        );
        assert_eq!(parse_active_policy("powersave".to_string()), "powersave");
    }
}
