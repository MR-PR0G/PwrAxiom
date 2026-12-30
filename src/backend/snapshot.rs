use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const GOVERNOR_PATH: &str = "/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor";
const GOVERNOR_GLOB: &str = "/sys/devices/system/cpu/cpu*/cpufreq/scaling_governor";
const EPP_PATH: &str = "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference";
const EPP_GLOB: &str = "/sys/devices/system/cpu/cpu*/cpufreq/energy_performance_preference";
const MAX_PERF_PCT_PATH: &str = "/sys/devices/system/cpu/intel_pstate/max_perf_pct";
const NO_TURBO_PATH: &str = "/sys/devices/system/cpu/intel_pstate/no_turbo";
const BOOST_PATH: &str = "/sys/devices/system/cpu/cpufreq/boost";
const ASPM_POLICY_PATH: &str = "/sys/module/pcie_aspm/parameters/policy";
const SCSI_HOST_DIR: &str = "/sys/class/scsi_host";
const SATA_ALPM_GLOB: &str = "/sys/class/scsi_host/host*/link_power_management_policy";
const HDA_POWER_SAVE_PATH: &str = "/sys/module/snd_hda_intel/parameters/power_save";
const DIRTY_WRITEBACK_PATH: &str = "/proc/sys/vm/dirty_writeback_centisecs";
const NMI_WATCHDOG_PATH: &str = "/proc/sys/kernel/nmi_watchdog";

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

/// Captures the current system power-tuning baseline from sysfs/procfs.
pub fn capture() -> SystemBaseline {
    SystemBaseline {
        governor: read_trimmed(Path::new(GOVERNOR_PATH)),
        epp: read_trimmed(Path::new(EPP_PATH)),
        max_perf_pct: read_trimmed(Path::new(MAX_PERF_PCT_PATH)).and_then(|s| s.parse().ok()),
        no_turbo: read_trimmed(Path::new(NO_TURBO_PATH)).and_then(|s| s.parse().ok()),
        boost: read_trimmed(Path::new(BOOST_PATH)).and_then(|s| s.parse().ok()),
        aspm_policy: read_trimmed(Path::new(ASPM_POLICY_PATH)).map(parse_active_policy),
        sata_alpm: read_first_sata_alpm(),
        hda_power_save: read_trimmed(Path::new(HDA_POWER_SAVE_PATH)).and_then(|s| s.parse().ok()),
        dirty_writeback_cs: read_trimmed(Path::new(DIRTY_WRITEBACK_PATH))
            .and_then(|s| s.parse().ok()),
        nmi_watchdog: read_trimmed(Path::new(NMI_WATCHDOG_PATH)).and_then(|s| s.parse().ok()),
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
/// otherwise loads and returns the existing baseline.
pub fn ensure_saved() -> SystemBaseline {
    let path = baseline_path();
    if path.exists() {
        if let Some(existing) = load() {
            return existing;
        }
    }
    let baseline = capture();
    if let Ok(json) = serde_json::to_string_pretty(&baseline) {
        let _ = fs::write(path, json);
    }
    baseline
}

fn push_single_write(out: &mut String, path: &str, value: &str) {
    out.push_str(&format!(
        "[ -w '{path}' ] && printf '%s\\n' '{value}' > '{path}' || true\n"
    ));
}

fn push_glob_write(out: &mut String, glob: &str, value: &str) {
    out.push_str(&format!(
        "for f in {glob}; do [ -w \"$f\" ] && printf '%s\\n' '{value}' > \"$f\" || true; done\n"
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
        push_single_write(&mut script, MAX_PERF_PCT_PATH, &pct.to_string());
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
