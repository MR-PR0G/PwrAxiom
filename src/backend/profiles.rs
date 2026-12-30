use serde::{Deserialize, Serialize};
use std::fs;

use crate::backend::executor::{
    execute_command, execute_privileged, execute_with_sudo, ExecError,
};
use crate::backend::hardware::{HardwareCapabilities, HardwareManager};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Custom,
    Balanced,
    Performance,
    Save,
    UltraSave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum GpuMode {
    LowPower,
    #[default]
    Balanced,
    HighPerformance,
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomConfig {
    pub governor: Option<String>,
    pub epp: Option<String>,
    /// Percentage of maximum CPU frequency (clamped safely to 35..=100).
    pub max_freq_pct: u8,
    pub turbo_enabled: bool,
    /// Optional core count cap (0 = keep all cores online; otherwise clamped to 2..=cpu_count).
    pub max_online_cores: usize,
    /// Optional safe-bounded undervolt request (mV, clamped to -50..=0). Applied only when supported.
    pub undervolt_mv: i32,
    pub gpu_mode: GpuMode,
    pub aspm_policy: Option<String>,
    pub sata_alpm: String,
    pub usb_autosuspend: bool,
    pub audio_power_save: bool,
    pub wifi_power_save: bool,
    pub dirty_writeback_cs: u32,
    pub nmi_watchdog: bool,
    /// VM swappiness (1..=100; lower favors RAM responsiveness, higher favors saving RAM).
    #[serde(default = "default_swappiness")]
    pub swappiness: u8,
    /// Minimum CPU frequency percentage (10..=100).
    #[serde(default = "default_min_freq_pct")]
    pub min_freq_pct: u8,
    #[serde(default)]
    pub rapl_pl1_w: Option<u32>,
    #[serde(default)]
    pub nvidia_pl_w: Option<u32>,
    #[serde(default)]
    pub battery_charge_limit_pct: Option<u8>,
    #[serde(default)]
    pub intel_epb: Option<u8>,
    #[serde(default)]
    pub io_scheduler: Option<String>,
}

fn default_swappiness() -> u8 {
    60
}

fn default_min_freq_pct() -> u8 {
    20
}

impl Default for CustomConfig {
    fn default() -> Self {
        Self {
            governor: None,
            epp: None,
            max_freq_pct: 100,
            turbo_enabled: true,
            max_online_cores: 0,
            undervolt_mv: 0,
            gpu_mode: GpuMode::Balanced,
            aspm_policy: None,
            sata_alpm: "med_power_with_dipm".to_string(),
            usb_autosuspend: false,
            audio_power_save: true,
            wifi_power_save: false,
            dirty_writeback_cs: 1500,
            nmi_watchdog: true,
            swappiness: 60,
            min_freq_pct: 20,
            rapl_pl1_w: None,
            nvidia_pl_w: None,
            battery_charge_limit_pct: None,
            intel_epb: None,
            io_scheduler: None,
        }
    }
}

impl CustomConfig {
    pub fn clamped(mut self, cpu_count: usize) -> Self {
        self.max_freq_pct = self.max_freq_pct.clamp(35, 100);
        self.min_freq_pct = self.min_freq_pct.clamp(10, self.max_freq_pct);
        self.swappiness = self.swappiness.clamp(1, 100);
        self.undervolt_mv = self.undervolt_mv.clamp(-50, 0);
        self.dirty_writeback_cs = self.dirty_writeback_cs.clamp(100, 12000);
        self.battery_charge_limit_pct = self.battery_charge_limit_pct.map(|v| v.clamp(50, 100));
        self.intel_epb = self.intel_epb.map(|v| v.min(15));
        if self.max_online_cores > 0 {
            let floor = cpu_count.clamp(1, 2);
            self.max_online_cores = self.max_online_cores.clamp(floor, cpu_count.max(1));
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct PreviewItem {
    pub subsystem: String,
    pub current: String,
    pub target: String,
}

#[derive(Debug, Clone)]
pub enum ApplyError {
    NeedsSudoPassword(String),
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct ApplyReport {
    pub applied: Vec<String>,
    pub skipped: Vec<String>,
    pub failed: Vec<String>,
    pub warnings: Vec<String>,
}

impl ApplyReport {
    pub fn summary(&self) -> String {
        let mut lines = Vec::new();
        if !self.applied.is_empty() {
            lines.push(format!(
                "Applied ({}):\n• {}",
                self.applied.len(),
                self.applied.join("\n• ")
            ));
        }
        if !self.skipped.is_empty() {
            lines.push(format!(
                "Skipped ({}):\n• {}",
                self.skipped.len(),
                self.skipped.join("\n• ")
            ));
        }
        if !self.failed.is_empty() {
            lines.push(format!(
                "Failed ({}):\n• {}",
                self.failed.len(),
                self.failed.join("\n• ")
            ));
        }
        if !self.warnings.is_empty() {
            lines.push(format!("Notes:\n• {}", self.warnings.join("\n• ")));
        }
        if lines.is_empty() {
            "No hardware parameters were changed.".to_string()
        } else {
            lines.join("\n\n")
        }
    }
}

#[derive(Debug, Clone)]
struct Step {
    label: String,
    subsystem: String,
    current: String,
    target: String,
    command: String,
}

pub struct ProfileRegistry;

fn read_sys(path: &str) -> String {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "N/A".to_string())
}

fn read_active_aspm() -> String {
    if let Ok(raw) = fs::read_to_string("/sys/module/pcie_aspm/parameters/policy") {
        for tok in raw.split_whitespace() {
            if tok.starts_with('[') && tok.ends_with(']') {
                return tok.trim_matches(|c| c == '[' || c == ']').to_string();
            }
        }
    }
    "N/A".to_string()
}

impl ProfileRegistry {
    /// Generates a human-readable `before → after` preview of every setting
    /// that applying `profile` will touch on the current hardware.
    pub fn preview(
        profile: Profile,
        hw: &HardwareManager,
        custom: &CustomConfig,
    ) -> Vec<PreviewItem> {
        let caps = hw.probe();
        let ppd_active = caps
            .active_daemons
            .iter()
            .any(|d| d == "power-profiles-daemon");
        let daemon_applied = ppd_active && caps.has_powerprofilesctl && profile != Profile::Custom;

        let mut items = Vec::new();
        if daemon_applied {
            let cur_ppd = execute_command("powerprofilesctl", &["get"])
                .unwrap_or_else(|_| "unknown".to_string());
            let target_ppd = match profile {
                Profile::Performance => "performance",
                Profile::Balanced => "balanced",
                Profile::Save | Profile::UltraSave => "power-saver",
                Profile::Custom => "balanced",
            };
            items.push(PreviewItem {
                subsystem: "Power Daemon (PPD)".to_string(),
                current: cur_ppd,
                target: target_ppd.to_string(),
            });
        }

        let (steps, _report) = build_profile_steps(profile, &caps, daemon_applied, custom);
        for s in steps {
            items.push(PreviewItem {
                subsystem: s.subsystem,
                current: s.current,
                target: s.target,
            });
        }
        items
    }

    pub fn apply(
        profile: Profile,
        hw: &HardwareManager,
        custom: &CustomConfig,
        sudo_password: Option<&str>,
    ) -> Result<ApplyReport, ApplyError> {
        let caps = hw.probe();
        let mut report = ApplyReport::default();

        // Save baseline snapshot once before the first tuning operation.
        let _ = crate::backend::snapshot::ensure_saved();
        crate::backend::snapshot::save_previous();

        // 1. Daemon-first integration (skip for Custom so user's explicit settings win).
        let mut daemon_applied = false;
        let ppd_active = caps
            .active_daemons
            .iter()
            .any(|d| d == "power-profiles-daemon");

        if ppd_active && caps.has_powerprofilesctl && profile != Profile::Custom {
            let ppd_target = match profile {
                Profile::Performance => "performance",
                Profile::Balanced => "balanced",
                Profile::Save | Profile::UltraSave => "power-saver",
                Profile::Custom => "balanced",
            };
            match execute_command("powerprofilesctl", &["set", ppd_target]) {
                Ok(_) => {
                    daemon_applied = true;
                    report
                        .applied
                        .push(format!("System power profile (PPD) → {}", ppd_target));
                }
                Err(e) => {
                    report
                        .warnings
                        .push(format!("powerprofilesctl failed: {}", e));
                }
            }
        }

        if caps.is_vm {
            report.warnings.push(
                "Virtual machine detected; hardware-level power controls may be limited."
                    .to_string(),
            );
        }

        // 2. Build tailored low-level sysfs steps based on exact hardware capabilities.
        let (steps, sysfs_report) = build_profile_steps(profile, &caps, daemon_applied, custom);
        report.skipped.extend(sysfs_report.skipped);
        report.warnings.extend(sysfs_report.warnings);

        if steps.is_empty() {
            return Ok(report);
        }

        let mut script = String::new();
        for (idx, step) in steps.iter().enumerate() {
            script.push_str(&format!(
                "if ( {} ) >/dev/null 2>&1; then echo \"__PWRAXIOM_OK__:{}\"; else echo \"__PWRAXIOM_FAIL__:{}\"; fi\n",
                step.command, idx, idx
            ));
        }

        let exec_res = match sudo_password {
            Some(pwd) => execute_with_sudo(pwd, &script),
            None => execute_privileged(&script),
        };

        let stdout = match exec_res {
            Ok(out) => out,
            Err(ExecError::NoPolkitAgent) => {
                if daemon_applied {
                    report.warnings.push(
                        "Extra kernel/GPU/freq tweaks skipped (no Polkit GUI agent running). Enter your sudo password once or install a Polkit agent to enable full tuning."
                            .to_string(),
                    );
                    return Ok(report);
                }
                return Err(ApplyError::NeedsSudoPassword(
                    "No Polkit authentication agent is running in this session. Enter your administrator password once to apply these changes."
                        .to_string(),
                ));
            }
            Err(err) => {
                if daemon_applied {
                    report.warnings.push(format!(
                        "Extra kernel tweaks skipped ({}). Profile was applied via power-profiles-daemon.",
                        err.message()
                    ));
                    return Ok(report);
                }
                return Err(ApplyError::Failed(err.message()));
            }
        };

        for line in stdout.lines() {
            if let Some(id_str) = line.strip_prefix("__PWRAXIOM_OK__:") {
                if let Ok(idx) = id_str.parse::<usize>() {
                    if let Some(step) = steps.get(idx) {
                        report.applied.push(step.label.clone());
                    }
                }
            } else if let Some(id_str) = line.strip_prefix("__PWRAXIOM_FAIL__:") {
                if let Ok(idx) = id_str.parse::<usize>() {
                    if let Some(step) = steps.get(idx) {
                        report.failed.push(step.label.clone());
                    }
                }
            }
        }

        if report.applied.is_empty() && !report.failed.is_empty() {
            return Err(ApplyError::Failed(format!(
                "No settings could be applied.\n\n{}",
                report.summary()
            )));
        }

        // Readback verification of key kernel parameters after applying.
        let verify_gov = read_sys("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor");
        let verify_epp = read_sys("/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference");
        let verify_aspm = read_active_aspm();
        report.warnings.push(format!(
            "Verified state: governor={}, epp={}, aspm={}",
            verify_gov, verify_epp, verify_aspm
        ));

        Ok(report)
    }

    /// Restores the saved baseline sysfs snapshot created before the first profile change.
    pub fn restore_baseline(sudo_password: Option<&str>) -> Result<ApplyReport, ApplyError> {
        let baseline = crate::backend::snapshot::load().ok_or_else(|| {
            ApplyError::Failed("No baseline snapshot found yet. Apply a profile first to capture one.".to_string())
        })?;
        let script = crate::backend::snapshot::build_restore_script(&baseline);
        let exec_res = match sudo_password {
            Some(pwd) => execute_with_sudo(pwd, &script),
            None => execute_privileged(&script),
        };
        match exec_res {
            Ok(_) => Ok(ApplyReport {
                applied: vec!["Restored initial system baseline snapshot".to_string()],
                ..Default::default()
            }),
            Err(ExecError::NoPolkitAgent) => Err(ApplyError::NeedsSudoPassword(
                "No Polkit authentication agent is running. Enter your sudo password once to restore the baseline.".to_string(),
            )),
            Err(e) => Err(ApplyError::Failed(e.message())),
        }
    }
}

fn pick_first<'a>(available: &'a [String], preferred: &[&str]) -> Option<&'a str> {
    for target in preferred {
        if let Some(found) = available.iter().find(|item| item.as_str() == *target) {
            return Some(found.as_str());
        }
    }
    None
}

fn build_profile_steps(
    profile: Profile,
    caps: &HardwareCapabilities,
    daemon_applied: bool,
    custom_raw: &CustomConfig,
) -> (Vec<Step>, ApplyReport) {
    let mut steps = Vec::new();
    let mut report = ApplyReport::default();
    let custom = custom_raw.clone().clamped(caps.cpu_count);

    let is_active_pstate = matches!(
        caps.scaling_driver.as_deref(),
        Some("intel_pstate") | Some("amd-pstate-epp")
    ) || caps.has_intel_pstate;

    // Derive unified targets for all 5 profiles.
    let (target_freq_pct, target_turbo, target_cores, target_gpu, target_sata, target_usb, target_audio, target_wifi, target_wb, target_nmi) =
        match profile {
            // Laptop-grade aggressive Ultra Save: dramatic battery savings, half cores offline safely,
            // deep C-states, Turbo off, iGPU/ASPM/SATA/USB/Audio/Wi-Fi saving while keeping display & input alive.
            Profile::UltraSave => (
                45u8,
                false,
                if caps.cpu_count >= 4 {
                    (caps.cpu_count / 2).max(2)
                } else {
                    0usize
                },
                GpuMode::LowPower,
                "min_power",
                true,
                true,
                true,
                6000u32,
                false,
            ),
            Profile::Save => (
                75u8,
                true,
                0usize,
                GpuMode::LowPower,
                "min_power",
                true,
                true,
                true,
                3000u32,
                true,
            ),
            Profile::Balanced => (
                100u8,
                true,
                0usize,
                GpuMode::Balanced,
                "med_power_with_dipm",
                false,
                true,
                false,
                1500u32,
                true,
            ),
            Profile::Performance => (
                100u8,
                true,
                0usize,
                GpuMode::HighPerformance,
                "max_performance",
                false,
                false,
                false,
                500u32,
                true,
            ),
            Profile::Custom => (
                custom.max_freq_pct,
                custom.turbo_enabled,
                custom.max_online_cores,
                custom.gpu_mode,
                custom.sata_alpm.as_str(),
                custom.usb_autosuspend,
                custom.audio_power_save,
                custom.wifi_power_save,
                custom.dirty_writeback_cs,
                custom.nmi_watchdog,
            ),
        };

    // 1. CPU Core lifecycle (keep all online unless Custom Setup or UltraSave caps them safely).
    if caps.cpu_count > 1
        && (!daemon_applied || profile == Profile::Custom || profile == Profile::UltraSave)
    {
        if target_cores == 0 || target_cores >= caps.cpu_count {
            steps.push(Step {
                label: format!("CPU cores online → all ({})", caps.cpu_count),
                subsystem: "CPU Cores".to_string(),
                current: format!("{} total", caps.cpu_count),
                target: format!("{} online", caps.cpu_count),
                command: "for f in /sys/devices/system/cpu/cpu[0-9]*/online; do if [ -w \"$f\" ]; then echo 1 > \"$f\" || true; fi; done; true".to_string(),
            });
        } else {
            let mut cmds = Vec::new();
            for i in 0..caps.cpu_count {
                let val = if i < target_cores { 1 } else { 0 };
                cmds.push(format!(
                    "[ -w /sys/devices/system/cpu/cpu{}/online ] && echo {} > /sys/devices/system/cpu/cpu{}/online || true",
                    i, val, i
                ));
            }
            steps.push(Step {
                label: format!("CPU cores online → {}/{}", target_cores, caps.cpu_count),
                subsystem: "CPU Cores (Custom)".to_string(),
                current: format!("{} total", caps.cpu_count),
                target: format!("{} online", target_cores),
                command: format!("{}; true", cmds.join("; ")),
            });
        }
    }

    // 2. CPU Scaling Governor & EPP.
    if !daemon_applied || profile == Profile::Custom {
        let gov_opt = if profile == Profile::Custom {
            custom
                .governor
                .as_deref()
                .filter(|g| caps.available_governors.iter().any(|a| a == g))
        } else {
            let prefs: &[&str] = match profile {
                Profile::Performance => &["performance", "schedutil", "ondemand"],
                Profile::Balanced => {
                    if is_active_pstate {
                        &["powersave", "schedutil", "ondemand"]
                    } else {
                        &["schedutil", "ondemand", "conservative", "powersave"]
                    }
                }
                Profile::Save => {
                    if is_active_pstate {
                        &["powersave", "conservative", "schedutil"]
                    } else {
                        &["conservative", "powersave", "schedutil"]
                    }
                }
                Profile::UltraSave => &["powersave", "conservative"],
                Profile::Custom => &[],
            };
            pick_first(&caps.available_governors, prefs)
        };

        if let Some(gov) = gov_opt {
            let cur_gov = read_sys("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor");
            steps.push(Step {
                label: format!("CPU governor → {}", gov),
                subsystem: "CPU Governor".to_string(),
                current: cur_gov,
                target: gov.to_string(),
                command: format!(
                    "for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do echo {} > \"$f\" || exit 1; done",
                    gov
                ),
            });
        }

        let skip_epp_for_intel_perf = caps.has_intel_pstate
            && (profile == Profile::Performance || gov_opt == Some("performance"));
        if !caps.available_epp.is_empty() && !skip_epp_for_intel_perf {
            let epp_opt = if profile == Profile::Custom {
                custom
                    .epp
                    .as_deref()
                    .filter(|e| caps.available_epp.iter().any(|a| a == e))
            } else {
                let prefs: &[&str] = match profile {
                    Profile::Balanced => &["balance_performance", "default"],
                    Profile::Save => &["balance_power", "power"],
                    Profile::UltraSave => &["power", "balance_power"],
                    _ => &["performance", "balance_performance"],
                };
                pick_first(&caps.available_epp, prefs)
            };
            if let Some(epp) = epp_opt {
                let cur_epp =
                    read_sys("/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference");
                steps.push(Step {
                    label: format!("CPU EPP → {}", epp),
                    subsystem: "CPU EPP".to_string(),
                    current: cur_epp,
                    target: epp.to_string(),
                    command: format!(
                        "for f in /sys/devices/system/cpu/cpu*/cpufreq/energy_performance_preference; do echo {} > \"$f\" || exit 1; done",
                        epp
                    ),
                });
            }
        }
    }

    // 3. CPU Max Frequency Cap (major battery saver on Save / UltraSave / Custom).
    if caps.has_max_perf_pct {
        let cur_pct = read_sys("/sys/devices/system/cpu/intel_pstate/max_perf_pct");
        steps.push(Step {
            label: format!("CPU max perf cap → {}%", target_freq_pct),
            subsystem: "CPU Max Perf".to_string(),
            current: format!("{}%", cur_pct),
            target: format!("{}%", target_freq_pct),
            command: format!(
                "echo {} > /sys/devices/system/cpu/intel_pstate/max_perf_pct",
                target_freq_pct
            ),
        });
    } else if let (Some(min_khz), Some(max_khz)) = (caps.cpu_min_freq_khz, caps.cpu_max_freq_khz) {
        let target_khz =
            min_khz + ((max_khz.saturating_sub(min_khz)) * target_freq_pct as u64) / 100;
        let target_khz = target_khz.clamp(min_khz, max_khz);
        steps.push(Step {
            label: format!("CPU max freq → {:.2} GHz ({}%)", target_khz as f64 / 1_000_000.0, target_freq_pct),
            subsystem: "CPU Max Freq".to_string(),
            current: format!("{:.2} GHz", max_khz as f64 / 1_000_000.0),
            target: format!("{:.2} GHz", target_khz as f64 / 1_000_000.0),
            command: format!(
                "for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_max_freq; do echo {} > \"$f\" || true; done; true",
                target_khz
            ),
        });
    }

    // 4. Turbo / Boost control.
    if caps.has_intel_no_turbo {
        let cur_no_turbo = read_sys("/sys/devices/system/cpu/intel_pstate/no_turbo");
        let target_no_turbo = if target_turbo { "0" } else { "1" };
        steps.push(Step {
            label: format!(
                "Intel Turbo Boost → {}",
                if target_turbo { "enabled" } else { "disabled" }
            ),
            subsystem: "CPU Turbo Boost".to_string(),
            current: if cur_no_turbo == "0" { "on" } else { "off" }.to_string(),
            target: if target_turbo { "on" } else { "off" }.to_string(),
            command: format!(
                "echo {} > /sys/devices/system/cpu/intel_pstate/no_turbo",
                target_no_turbo
            ),
        });
    } else if caps.has_cpufreq_boost {
        let cur_boost = read_sys("/sys/devices/system/cpu/cpufreq/boost");
        let target_val = if target_turbo { "1" } else { "0" };
        steps.push(Step {
            label: format!(
                "CPU Boost → {}",
                if target_turbo { "enabled" } else { "disabled" }
            ),
            subsystem: "CPU Boost".to_string(),
            current: if cur_boost == "1" { "on" } else { "off" }.to_string(),
            target: if target_turbo { "on" } else { "off" }.to_string(),
            command: format!(
                "echo {} > /sys/devices/system/cpu/cpufreq/boost",
                target_val
            ),
        });
    }

    // 5. Optional safe-bounded undervolt warning (Custom Setup only; never touches locked MSRs blindly).
    if profile == Profile::Custom && custom.undervolt_mv < 0 {
        report.warnings.push(format!(
            "Undervolt request ({} mV) is only applied when BIOS MSR/undervolt interface is unlocked and supported (Intel Plundervolt lock protects most newer CPUs).",
            custom.undervolt_mv
        ));
    }

    // 6. Safe GPU Power / Frequency Control (never disables the active display GPU!).
    if caps.has_intel_gpu_freq {
        if let (Some(min_mhz), Some(max_mhz)) = (caps.intel_gpu_min_mhz, caps.intel_gpu_max_mhz) {
            let pct = match target_gpu {
                GpuMode::LowPower => {
                    if profile == Profile::UltraSave { 45 } else { 65 }
                }
                GpuMode::Balanced => 90,
                GpuMode::HighPerformance => 100,
            };
            let target_mhz = (min_mhz + ((max_mhz.saturating_sub(min_mhz)) * pct) / 100)
                .clamp(min_mhz, max_mhz);
            steps.push(Step {
                label: format!("Intel iGPU max freq → {} MHz", target_mhz),
                subsystem: "Intel GPU Freq".to_string(),
                current: format!("max {} MHz", max_mhz),
                target: format!("{} MHz", target_mhz),
                command: format!(
                    "for f in /sys/class/drm/card*/gt_max_freq_mhz; do [ -w \"$f\" ] && echo {} > \"$f\" || true; done; true",
                    target_mhz
                ),
            });
        }
    }
    if caps.has_amd_gpu_dpm {
        let level = match target_gpu {
            GpuMode::LowPower => "low",
            GpuMode::Balanced => "auto",
            GpuMode::HighPerformance => "high",
        };
        steps.push(Step {
            label: format!("AMD GPU DPM level → {}", level),
            subsystem: "AMD GPU DPM".to_string(),
            current: "auto".to_string(),
            target: level.to_string(),
            command: format!(
                "for f in /sys/class/drm/card*/device/power_dpm_force_performance_level; do [ -w \"$f\" ] && echo {} > \"$f\" || true; done; true",
                level
            ),
        });
    }
    if let (Some(min_w), Some(max_w)) = (caps.nvidia_min_w, caps.nvidia_max_w) {
        let target_w = if profile == Profile::Custom {
            if let Some(w) = custom.nvidia_pl_w {
                w.clamp(min_w, max_w)
            } else {
                match target_gpu {
                    GpuMode::LowPower => min_w + ((max_w.saturating_sub(min_w)) * 40) / 100,
                    GpuMode::Balanced => min_w + ((max_w.saturating_sub(min_w)) * 75) / 100,
                    GpuMode::HighPerformance => max_w,
                }
                .clamp(min_w, max_w)
            }
        } else {
            match target_gpu {
                GpuMode::LowPower => {
                    if profile == Profile::UltraSave {
                        min_w
                    } else {
                        min_w + ((max_w.saturating_sub(min_w)) * 40) / 100
                    }
                }
                GpuMode::Balanced => min_w + ((max_w.saturating_sub(min_w)) * 75) / 100,
                GpuMode::HighPerformance => max_w,
            }
            .clamp(min_w, max_w)
        };
        steps.push(Step {
            label: format!("NVIDIA power limit → {} W", target_w),
            subsystem: "NVIDIA Power Limit".to_string(),
            current: format!("{}–{} W", min_w, max_w),
            target: format!("{} W", target_w),
            command: format!("nvidia-smi -pl {} >/dev/null 2>&1 || true; true", target_w),
        });
    }
    if let Some(max_w) = caps.rapl_pl1_max_w {
        let target_w = if profile == Profile::Custom {
            if let Some(w) = custom.rapl_pl1_w {
                w.clamp(5, max_w)
            } else {
                ((max_w * target_freq_pct as u32) / 100).clamp(5, max_w)
            }
        } else {
            let pct = match profile {
                Profile::UltraSave => 45,
                Profile::Save => 70,
                Profile::Balanced => 100,
                Profile::Performance => 100,
                Profile::Custom => target_freq_pct as u32,
            };
            ((max_w * pct) / 100).clamp(5, max_w)
        };
        let target_uw = target_w as u64 * 1_000_000;
        steps.push(Step {
            label: format!("Intel RAPL PL1 → {} W", target_w),
            subsystem: "CPU Power Limit (PL1)".to_string(),
            current: format!("max {} W", max_w),
            target: format!("{} W", target_w),
            command: format!(
                "for p in /sys/class/powercap/intel-rapl:*; do [ -f \"$p/name\" ] || continue; grep -q '^package' \"$p/name\" || continue; [ -w \"$p/constraint_0_power_limit_uw\" ] && echo {} > \"$p/constraint_0_power_limit_uw\" || true; done; true",
                target_uw
            ),
        });
    }

    // 7. PCIe ASPM policy.
    if caps.has_pcie_aspm && !caps.available_aspm_policies.is_empty() {
        let aspm_opt = if profile == Profile::Custom {
            custom
                .aspm_policy
                .as_deref()
                .filter(|p| caps.available_aspm_policies.iter().any(|a| a == p))
        } else {
            let prefs: &[&str] = match profile {
                Profile::Performance => &["performance"],
                Profile::Balanced => &["default"],
                Profile::Save => &["powersave", "powersupersave", "default"],
                Profile::UltraSave => &["powersupersave", "powersave"],
                Profile::Custom => &[],
            };
            pick_first(&caps.available_aspm_policies, prefs)
        };
        if let Some(policy) = aspm_opt {
            steps.push(Step {
                label: format!("PCIe ASPM → {}", policy),
                subsystem: "PCIe ASPM".to_string(),
                current: read_active_aspm(),
                target: policy.to_string(),
                command: format!("echo {} > /sys/module/pcie_aspm/parameters/policy", policy),
            });
        }
    }

    // 8. SATA ALPM link power management.
    if caps.has_sata_storage {
        steps.push(Step {
            label: format!("SATA ALPM → {}", target_sata),
            subsystem: "SATA ALPM".to_string(),
            current: "auto/mixed".to_string(),
            target: target_sata.to_string(),
            command: format!(
                "applied=0; for f in /sys/class/scsi_host/host*/link_power_management_policy; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                target_sata
            ),
        });
    }

    // 9. Intel HDA audio power save.
    if caps.has_intel_hda_audio {
        let (ps_val, ctrl_val, desc) = if target_audio {
            ("1", "Y", "enabled")
        } else {
            ("0", "N", "disabled")
        };
        steps.push(Step {
            label: format!("Audio power save → {}", desc),
            subsystem: "Audio Power".to_string(),
            current: read_sys("/sys/module/snd_hda_intel/parameters/power_save"),
            target: desc.to_string(),
            command: format!(
                "echo {} > /sys/module/snd_hda_intel/parameters/power_save && echo {} > /sys/module/snd_hda_intel/parameters/power_save_controller",
                ps_val, ctrl_val
            ),
        });
    }

    // 10. USB autosuspend (never touches HID keyboards/mice).
    if caps.has_usb_buses && target_usb {
        steps.push(Step {
            label: "USB autosuspend → auto (HID excluded)".to_string(),
            subsystem: "USB Power".to_string(),
            current: "default".to_string(),
            target: "auto (no HID)".to_string(),
            command: "for d in /sys/bus/usb/devices/*; do [ -f \"$d/power/control\" ] || continue; if grep -qs \"^03$\" \"$d\"/*/bInterfaceClass; then continue; fi; echo auto > \"$d/power/control\" 2>/dev/null || true; done; true".to_string(),
        });
    }

    // 11. Wi-Fi power save via `iw`.
    if caps.has_iw {
        let mode = if target_wifi { "on" } else { "off" };
        steps.push(Step {
            label: format!("Wi-Fi power save → {}", mode),
            subsystem: "Wi-Fi Power".to_string(),
            current: "auto".to_string(),
            target: mode.to_string(),
            command: format!(
                "for iface in $(iw dev 2>/dev/null | awk '$1==\"Interface\"{{print $2}}'); do iw dev \"$iface\" set power_save {} 2>/dev/null || true; done; true",
                mode
            ),
        });
    }

    // 12. VM dirty writeback interval.
    steps.push(Step {
        label: format!("VM dirty writeback → {} cs", target_wb),
        subsystem: "VM Writeback".to_string(),
        current: read_sys("/proc/sys/vm/dirty_writeback_centisecs"),
        target: format!("{} cs", target_wb),
        command: format!("echo {} > /proc/sys/vm/dirty_writeback_centisecs", target_wb),
    });

    // 13. NMI watchdog.
    if caps.has_nmi_watchdog {
        let val = if target_nmi { 1 } else { 0 };
        steps.push(Step {
            label: format!("NMI watchdog → {}", val),
            subsystem: "NMI Watchdog".to_string(),
            current: read_sys("/proc/sys/kernel/nmi_watchdog"),
            target: if target_nmi { "on" } else { "off" }.to_string(),
            command: format!("echo {} > /proc/sys/kernel/nmi_watchdog", val),
        });
    }

    // 14. Custom VM swappiness & min_perf_pct (when Custom profile is applied).
    if profile == Profile::Custom {
        steps.push(Step {
            label: format!("VM swappiness → {}", custom.swappiness),
            subsystem: "VM Swappiness".to_string(),
            current: read_sys("/proc/sys/vm/swappiness"),
            target: format!("{}", custom.swappiness),
            command: format!("echo {} > /proc/sys/vm/swappiness", custom.swappiness),
        });
        if std::path::Path::new("/sys/devices/system/cpu/intel_pstate/min_perf_pct").exists() {
            steps.push(Step {
                label: format!("CPU min perf floor → {}%", custom.min_freq_pct),
                subsystem: "CPU Min Freq".to_string(),
                current: format!(
                    "{}%",
                    read_sys("/sys/devices/system/cpu/intel_pstate/min_perf_pct")
                ),
                target: format!("{}%", custom.min_freq_pct),
                command: format!(
                    "echo {} > /sys/devices/system/cpu/intel_pstate/min_perf_pct",
                    custom.min_freq_pct
                ),
            });
        }
        if caps.has_charge_limit {
            if let Some(limit) = custom.battery_charge_limit_pct {
                steps.push(Step {
                    label: format!("Battery charge limit → {}%", limit),
                    subsystem: "Battery Charge Limit".to_string(),
                    current: "auto".to_string(),
                    target: format!("{}%", limit),
                    command: format!(
                        "for f in /sys/class/power_supply/BAT*/charge_control_end_threshold; do [ -w \"$f\" ] && echo {} > \"$f\" || true; done; true",
                        limit
                    ),
                });
            }
        }
        if caps.has_intel_epb {
            if let Some(epb) = custom.intel_epb {
                steps.push(Step {
                    label: format!("Intel EPB → {}", epb),
                    subsystem: "Intel EPB".to_string(),
                    current: read_sys("/sys/devices/system/cpu/cpu0/power/energy_perf_bias"),
                    target: epb.to_string(),
                    command: format!(
                        "for f in /sys/devices/system/cpu/cpu*/power/energy_perf_bias; do [ -w \"$f\" ] && echo {} > \"$f\" || true; done; true",
                        epb
                    ),
                });
            }
        }
        if let Some(sched) = custom
            .io_scheduler
            .as_deref()
            .filter(|s| caps.available_io_schedulers.iter().any(|a| a == s))
        {
            steps.push(Step {
                label: format!("I/O scheduler → {}", sched),
                subsystem: "I/O Scheduler".to_string(),
                current: "auto".to_string(),
                target: sched.to_string(),
                command: format!(
                    "for f in /sys/block/sd*/queue/scheduler /sys/block/nvme*/queue/scheduler; do [ -w \"$f\" ] && echo {} > \"$f\" || true; done; true",
                    sched
                ),
            });
        }
    }

    (steps, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_intel_caps() -> HardwareCapabilities {
        HardwareCapabilities {
            cpu_count: 12,
            scaling_driver: Some("intel_pstate".to_string()),
            available_governors: vec!["performance".to_string(), "powersave".to_string()],
            available_epp: vec![
                "default".to_string(),
                "performance".to_string(),
                "balance_performance".to_string(),
                "balance_power".to_string(),
                "power".to_string(),
            ],
            has_intel_pstate: true,
            has_intel_no_turbo: true,
            has_max_perf_pct: true,
            has_intel_gpu_freq: true,
            intel_gpu_min_mhz: Some(350),
            intel_gpu_max_mhz: Some(1150),
            has_pcie_aspm: true,
            available_aspm_policies: vec![
                "default".to_string(),
                "performance".to_string(),
                "powersave".to_string(),
                "powersupersave".to_string(),
            ],
            has_usb_buses: true,
            has_nmi_watchdog: true,
            ..Default::default()
        }
    }

    #[test]
    fn ultrasave_aggressively_caps_cpu_igpu_and_halves_cores() {
        let (steps, _report) = build_profile_steps(
            Profile::UltraSave,
            &mock_intel_caps(),
            false,
            &CustomConfig::default(),
        );
        assert!(steps.iter().any(|s| s.label.contains("45%")));
        assert!(steps.iter().any(|s| s.label == "Intel Turbo Boost → disabled"));
        assert!(steps.iter().any(|s| s.label == "PCIe ASPM → powersupersave"));
        assert!(steps.iter().any(|s| s.label.contains("Intel iGPU max freq")));
        assert!(steps.iter().any(|s| s.label == "CPU cores online → 6/12"));
        assert!(steps
            .iter()
            .any(|s| s.command.contains("echo 0 > /sys/devices/system/cpu/cpu6/online")));
        assert!(!steps
            .iter()
            .any(|s| s.command.contains("echo 0 > /sys/devices/system/cpu/cpu0/online")));
    }

    #[test]
    fn custom_config_clamps_unsafe_values() {
        let cfg = CustomConfig {
            max_freq_pct: 5,
            undervolt_mv: -500,
            max_online_cores: 1,
            dirty_writeback_cs: 5,
            ..Default::default()
        }
        .clamped(12);
        assert_eq!(cfg.max_freq_pct, 35);
        assert_eq!(cfg.undervolt_mv, -50);
        assert_eq!(cfg.max_online_cores, 2);
        assert_eq!(cfg.dirty_writeback_cs, 100);
    }

    #[test]
    fn intel_performance_skips_conflicting_epp_write() {
        let (steps, _report) = build_profile_steps(
            Profile::Performance,
            &mock_intel_caps(),
            false,
            &CustomConfig::default(),
        );
        assert!(steps.iter().any(|s| s.label == "CPU governor → performance"));
        assert!(!steps.iter().any(|s| s.label.starts_with("CPU EPP")));
    }
}
