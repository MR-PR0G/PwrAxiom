use serde::{Deserialize, Serialize};
use std::fs;

use crate::backend::executor::{
    execute_command, execute_privileged, execute_privileged_streaming, execute_with_sudo,
    execute_with_sudo_streaming, ExecError,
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

impl Profile {
    pub fn ppd_target(self) -> &'static str {
        match self {
            Profile::Performance => "performance",
            Profile::Balanced => "balanced",
            Profile::Save | Profile::UltraSave => "power-saver",
            Profile::Custom => "balanced",
        }
    }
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
    /// Optional safe-bounded undervolt request (mV, clamped to -70..=0). Applied only when supported.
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
    pub rapl_pl2_w: Option<u32>,
    #[serde(default)]
    pub intel_gpu_max_mhz: Option<u32>,
    #[serde(default)]
    pub intel_gpu_min_mhz: Option<u32>,
    #[serde(default)]
    pub nvidia_autosuspend: Option<bool>,
    #[serde(default)]
    pub nvidia_pl_w: Option<u32>,
    #[serde(default)]
    pub battery_charge_limit_pct: Option<u8>,
    #[serde(default)]
    pub intel_epb: Option<u8>,
    #[serde(default)]
    pub io_scheduler: Option<String>,
    #[serde(default)]
    pub hwp_dynamic_boost: Option<bool>,
    #[serde(default)]
    pub intel_energy_efficiency: Option<bool>,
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
            rapl_pl2_w: None,
            intel_gpu_max_mhz: None,
            intel_gpu_min_mhz: None,
            nvidia_autosuspend: None,
            nvidia_pl_w: None,
            battery_charge_limit_pct: None,
            intel_epb: None,
            io_scheduler: None,
            hwp_dynamic_boost: None,
            intel_energy_efficiency: None,
        }
    }
}

impl CustomConfig {
    pub fn clamped(mut self, cpu_count: usize) -> Self {
        self.max_freq_pct = self.max_freq_pct.clamp(35, 100);
        self.min_freq_pct = self.min_freq_pct.clamp(10, self.max_freq_pct);
        self.swappiness = self.swappiness.clamp(1, 100);
        self.undervolt_mv = self
            .undervolt_mv
            .clamp(crate::backend::undervolt::MIN_UNDERVOLT_MV, 0);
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
    pub verified: Vec<String>,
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
        if !self.verified.is_empty() {
            lines.push(format!(
                "Verified ({}):\n• {}",
                self.verified.len(),
                self.verified.join("\n• ")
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

fn shell_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn clean_shell_error(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    if let Some(rest) = text.strip_prefix("sh: ") {
        if let Some((_line, tail)) = rest.split_once(": ") {
            text = tail.trim().to_string();
        }
    }
    while let Some(rest) = text.strip_prefix("echo: ") {
        text = rest.trim().to_string();
    }
    text
}

fn is_aspm_unsupported_error(reason_lower: &str) -> bool {
    reason_lower.contains("i/o error")
        || reason_lower.contains("input/output error")
        || reason_lower.contains("invalid argument")
        || reason_lower.contains("operation not supported")
        || reason_lower.contains("permission denied")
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
        Self::apply_with_progress(profile, hw, custom, sudo_password, |_, _, _| {})
    }

    pub fn apply_with_progress(
        profile: Profile,
        hw: &HardwareManager,
        custom: &CustomConfig,
        sudo_password: Option<&str>,
        mut on_progress: impl FnMut(usize, usize, &str),
    ) -> Result<ApplyReport, ApplyError> {
        let caps = hw.probe();
        let mut report = ApplyReport::default();

        on_progress(0, 1, "Saving baseline & previous state...");
        // Save baseline snapshot once before the first tuning operation.
        let _ = crate::backend::snapshot::ensure_saved();
        crate::backend::snapshot::save_previous();

        // 1. Daemon-first integration (skip for Custom so user's explicit settings win).
        let mut daemon_applied = false;
        let ppd_active = caps
            .active_daemons
            .iter()
            .any(|d| d == "power-profiles-daemon");

        // Warn honestly about competing power daemons that may override manual tuning.
        for daemon in &caps.active_daemons {
            if matches!(
                daemon.as_str(),
                "tlp" | "auto-cpufreq" | "tuned" | "system76-power"
            ) {
                report.warnings.push(format!(
                    "Active daemon '{}' may override CPU/EPP/Turbo changes. Consider disabling it if values revert.",
                    daemon
                ));
            } else if daemon == "power-profiles-daemon" && profile == Profile::Custom {
                report.warnings.push(
                    "power-profiles-daemon is active; external switches may override Custom EPP/governor settings."
                        .to_string(),
                );
            }
        }

        if ppd_active && caps.has_powerprofilesctl && profile != Profile::Custom {
            let ppd_target = match profile {
                Profile::Performance => "performance",
                Profile::Balanced => "balanced",
                Profile::Save | Profile::UltraSave => "power-saver",
                Profile::Custom => "balanced",
            };
            on_progress(0, 1, &format!("Setting PPD → {}...", ppd_target));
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

        let total = steps.len();
        if total == 0 {
            on_progress(1, 1, "Done");
            return Ok(report);
        }

        let mut script = String::from("fail=0\n");
        for (idx, step) in steps.iter().enumerate() {
            script.push_str(&format!(
                "echo \"__PWRAXIOM_START__:{idx}\"\nerr=\"$( {{ {cmd}; }} 2>&1 )\"\nrc=$?\nif [ \"$rc\" -eq 0 ]; then echo \"__PWRAXIOM_OK__:{idx}\"; else printf '__PWRAXIOM_ERR__:%s:%s\\n' '{idx}' \"$(printf '%s' \"$err\" | tr '\\n' ' ' | cut -c1-240)\" ; fail=1; fi\n",
                idx = idx,
                cmd = step.command,
            ));
        }
        let reapply_state = crate::config::ReapplyState {
            profile,
            custom: custom.clone().clamped(caps.cpu_count),
        };
        if let Ok(state_json) = serde_json::to_string(&reapply_state) {
            let quoted = shell_quote(&state_json);
            script.push_str(&format!(
                "mkdir -p /var/lib/pwraxiom 2>/dev/null; if [ \"$fail\" -eq 0 ]; then printf '%s\\n' {quoted} > /var/lib/pwraxiom/reapply.json.tmp 2>/dev/null && mv -f /var/lib/pwraxiom/reapply.json.tmp /var/lib/pwraxiom/reapply.json 2>/dev/null && rm -f /var/lib/pwraxiom/reapply.json.partial 2>/dev/null || true; else printf '%s\\n' {quoted} > /var/lib/pwraxiom/reapply.json.partial 2>/dev/null || true; fi\n"
            ));
        }

        let mut handle_line = |line: &str| {
            if let Some(id_str) = line.strip_prefix("__PWRAXIOM_START__:") {
                if let Ok(idx) = id_str.parse::<usize>() {
                    if let Some(step) = steps.get(idx) {
                        on_progress(idx + 1, total, &step.label);
                    }
                }
            }
        };

        let exec_res = match sudo_password {
            Some(pwd) => execute_with_sudo_streaming(pwd, &script, &mut handle_line),
            None => execute_privileged_streaming(&script, &mut handle_line),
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
                crate::backend::error_log::record(
                    "Apply",
                    &format!("Privileged apply failed: {}", err.message()),
                );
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

        let mut ok_indices: Vec<usize> = Vec::new();
        let mut failed_reasons: std::collections::HashMap<usize, String> =
            std::collections::HashMap::new();
        let mut failed_indices: Vec<usize> = Vec::new();
        for line in stdout.lines() {
            if let Some(id_str) = line.strip_prefix("__PWRAXIOM_OK__:") {
                if let Ok(idx) = id_str.parse::<usize>() {
                    ok_indices.push(idx);
                }
            } else if let Some(rest) = line.strip_prefix("__PWRAXIOM_ERR__:") {
                if let Some((id_str, msg)) = rest.split_once(':') {
                    if let Ok(idx) = id_str.parse::<usize>() {
                        failed_reasons.insert(idx, msg.trim().to_string());
                        failed_indices.push(idx);
                    }
                }
            } else if let Some(id_str) = line.strip_prefix("__PWRAXIOM_FAIL__:") {
                if let Ok(idx) = id_str.parse::<usize>() {
                    failed_indices.push(idx);
                }
            }
        }
        failed_indices.sort_unstable();
        failed_indices.dedup();

        let mut failed_subsystems = std::collections::HashSet::new();
        let mut skipped_subsystems = std::collections::HashSet::new();
        for idx in ok_indices {
            if let Some(step) = steps.get(idx) {
                report.applied.push(step.label.clone());
                if step.subsystem == "Undervolt (MSR)" {
                    let _ = crate::config::save_msr_status("available");
                }
                if step.subsystem == "PCIe ASPM" {
                    let _ = crate::config::save_aspm_status("available");
                }
            }
        }
        for idx in failed_indices {
            if let Some(step) = steps.get(idx) {
                let cleaned_reason = failed_reasons
                    .get(&idx)
                    .map(|r| clean_shell_error(r))
                    .filter(|r| !r.is_empty());
                let lowered = cleaned_reason
                    .as_deref()
                    .map(|r| r.to_lowercase())
                    .unwrap_or_default();
                if step.subsystem == "PCIe ASPM" && is_aspm_unsupported_error(&lowered) {
                    let _ = crate::config::save_aspm_status("unsupported");
                    skipped_subsystems.insert(step.subsystem.clone());
                    report.skipped.push(format!(
                        "{} — firmware/kernel rejected the policy change ({}); control marked unsupported",
                        step.label,
                        cleaned_reason.unwrap_or_else(|| "I/O error".to_string())
                    ));
                    continue;
                }
                failed_subsystems.insert(step.subsystem.clone());
                let entry = match cleaned_reason {
                    Some(r) => format!("{} — {}", step.label, r),
                    None => step.label.clone(),
                };
                crate::backend::error_log::record("Apply", &entry);
                report.failed.push(entry);
                if step.subsystem == "Undervolt (MSR)" {
                    let status = if lowered.contains("lock")
                        || lowered.contains("did not stick")
                        || lowered.contains("bios")
                        || lowered.contains("eio")
                    {
                        "locked"
                    } else {
                        "unsupported"
                    };
                    let _ = crate::config::save_msr_status(status);
                }
            }
        }

        if report.applied.is_empty() && !report.failed.is_empty() {
            return Err(ApplyError::Failed(format!(
                "No settings could be applied.\n\n{}",
                report.summary()
            )));
        }

        for item in verify_profile(profile, &caps, custom, daemon_applied) {
            match item.status {
                VerifyStatus::Ok => {
                    report
                        .verified
                        .push(format!("{} — {}", item.subsystem, item.actual));
                }
                VerifyStatus::Mismatch(detail) => {
                    if failed_subsystems.contains(&item.subsystem)
                        || skipped_subsystems.contains(&item.subsystem)
                    {
                        continue;
                    }
                    let line = format!(
                        "Verification failed: {} — expected {}, got {}{}",
                        item.subsystem,
                        item.expected,
                        item.actual,
                        if detail.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", detail)
                        }
                    );
                    crate::backend::error_log::record("Verify", &line);
                    report.failed.push(line);
                }
                VerifyStatus::Skipped(_) => {}
            }
        }

        Ok(report)
    }

    /// Restores the saved baseline sysfs snapshot created before the first profile change.
    pub fn restore_baseline(sudo_password: Option<&str>) -> Result<ApplyReport, ApplyError> {
        let baseline = match crate::backend::snapshot::load() {
            Some(b) => b,
            None => {
                let msg = "No baseline snapshot found yet. Apply a profile first to capture one.";
                crate::backend::error_log::record("Restore", msg);
                return Err(ApplyError::Failed(msg.to_string()));
            }
        };
        let script = crate::backend::snapshot::build_restore_script(&baseline);
        let exec_res = match sudo_password {
            Some(pwd) => execute_with_sudo(pwd, &script),
            None => execute_privileged(&script),
        };
        match exec_res {
            Ok(_) => {
                if let Some(ref ppd) = baseline.ppd_profile {
                    let _ = execute_command("powerprofilesctl", &["set", ppd]);
                }
                Ok(ApplyReport {
                    applied: vec!["Restored initial system baseline snapshot".to_string()],
                    ..Default::default()
                })
            }
            Err(ExecError::NoPolkitAgent) => Err(ApplyError::NeedsSudoPassword(
                "No Polkit authentication agent is running. Enter your sudo password once to restore the baseline.".to_string(),
            )),
            Err(e) => {
                crate::backend::error_log::record(
                    "Restore",
                    &format!("Baseline restore failed: {}", e.message()),
                );
                Err(ApplyError::Failed(e.message()))
            }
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
    let aspm_unsupported = crate::config::load_aspm_status().as_deref() == Some("unsupported");
    build_profile_steps_impl(
        profile,
        caps,
        daemon_applied,
        custom_raw,
        aspm_unsupported,
    )
}

fn build_profile_steps_impl(
    profile: Profile,
    caps: &HardwareCapabilities,
    daemon_applied: bool,
    custom_raw: &CustomConfig,
    aspm_unsupported: bool,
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
                false,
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
        && caps.has_cores_online
        && (!daemon_applied || profile == Profile::Custom || profile == Profile::UltraSave)
    {
        if target_cores == 0 || target_cores >= caps.cpu_count {
            steps.push(Step {
                label: format!("CPU cores online → all ({})", caps.cpu_count),
                subsystem: "CPU Cores".to_string(),
                current: format!("{} total", caps.cpu_count),
                target: format!("{} online", caps.cpu_count),
                command: "applied=0; for f in /sys/devices/system/cpu/cpu[0-9]*/online; do if [ -w \"$f\" ] && echo 1 > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]".to_string(),
            });
        } else {
            let mut cmds = Vec::new();
            for i in 0..caps.cpu_count {
                let val = if i < target_cores { 1 } else { 0 };
                cmds.push(format!(
                    "f=/sys/devices/system/cpu/cpu{}/online; if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi",
                    i, val
                ));
            }
            steps.push(Step {
                label: format!("CPU cores online → {}/{}", target_cores, caps.cpu_count),
                subsystem: "CPU Cores (Custom)".to_string(),
                current: format!("{} total", caps.cpu_count),
                target: format!("{} online", target_cores),
                command: format!("applied=0; {}; [ \"$applied\" -eq 1 ]", cmds.join("; ")),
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
        let path = crate::backend::hardware::max_perf_pct_path()
            .unwrap_or("/sys/devices/system/cpu/intel_pstate/max_perf_pct");
        let cur_pct = read_sys(path);
        steps.push(Step {
            label: format!("CPU max perf cap → {}%", target_freq_pct),
            subsystem: "CPU Max Perf".to_string(),
            current: format!("{}%", cur_pct),
            target: format!("{}%", target_freq_pct),
            command: format!("echo {} > {}", target_freq_pct, path),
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
                "applied=0; for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_max_freq; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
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

    // 5. Intel MSR undervolting (Custom Setup only; verified readback in the helper binary).
    if profile == Profile::Custom && custom.undervolt_mv < 0 {
        let msr_blocked = matches!(
            crate::config::load_msr_status().as_deref(),
            Some("locked") | Some("unsupported")
        );
        if !caps.has_msr_undervolt {
            report
                .skipped
                .push("Undervolt (MSR): Intel MSR device is not available".to_string());
        } else if msr_blocked {
            report.skipped.push(
                "Undervolt (MSR): BIOS/MSR lock detected — skipping (run `sudo pwraxiom --msr-probe` to re-check)".to_string(),
            );
        } else {
            let mv = custom
                .undervolt_mv
                .clamp(crate::backend::undervolt::MIN_UNDERVOLT_MV, 0);
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| "/usr/local/bin/pwraxiom".to_string());
            steps.push(Step {
                label: format!("Intel undervolt (MSR 0x150) → {} mV", mv),
                subsystem: "Undervolt (MSR)".to_string(),
                current: "current OC mailbox offset".to_string(),
                target: format!("{} mV", mv),
                command: format!("{} --msr-undervolt {}", shell_quote(&exe), mv),
            });
        }
    } else if caps.has_msr_undervolt
        && crate::config::load_msr_status().as_deref() == Some("available")
    {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "/usr/local/bin/pwraxiom".to_string());
        steps.push(Step {
            label: "Intel undervolt reset → 0 mV".to_string(),
            subsystem: "Undervolt (MSR)".to_string(),
            current: "previously applied offset".to_string(),
            target: "0 mV".to_string(),
            command: format!("{} --msr-undervolt 0", shell_quote(&exe)),
        });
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
            let computed_mhz = (min_mhz + ((max_mhz.saturating_sub(min_mhz)) * pct) / 100)
                .clamp(min_mhz, max_mhz);
            let target_mhz = if profile == Profile::Custom {
                custom
                    .intel_gpu_max_mhz
                    .map(|mhz| mhz.clamp(min_mhz, max_mhz))
                    .unwrap_or(computed_mhz)
            } else {
                computed_mhz
            };
            if profile == Profile::Custom {
                let min_target = custom
                    .intel_gpu_min_mhz
                    .map(|mhz| mhz.clamp(min_mhz, max_mhz))
                    .unwrap_or(min_mhz)
                    .min(target_mhz);
                steps.push(Step {
                    label: format!("Intel iGPU min freq → {} MHz", min_target),
                    subsystem: "Intel GPU Min Freq".to_string(),
                    current: format!("min {} MHz", min_mhz),
                    target: format!("{} MHz", min_target),
                    command: format!(
                        "applied=0; for f in /sys/class/drm/card*/gt_min_freq_mhz /sys/class/drm/card*/gt/gt0/rps_min_freq_mhz; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                        min_target
                    ),
                });
            }
            steps.push(Step {
                label: format!("Intel iGPU max freq → {} MHz", target_mhz),
                subsystem: "Intel GPU Freq".to_string(),
                current: format!("max {} MHz", max_mhz),
                target: format!("{} MHz", target_mhz),
                command: format!(
                    "applied=0; for f in /sys/class/drm/card*/gt_max_freq_mhz /sys/class/drm/card*/gt/gt0/rps_max_freq_mhz; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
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
                "applied=0; for f in /sys/class/drm/card*/device/power_dpm_force_performance_level; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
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
            command: format!(
                "out=$(nvidia-smi -pl {target} 2>&1) || {{ printf '%s' \"$out\"; exit 1; }}; sleep 0.3; cur=$(nvidia-smi -q -d POWER 2>/dev/null | grep -m1 'Current Power Limit' | awk '{{print $5}}' | cut -d. -f1); if [ \"$cur\" = \"{target}\" ]; then exit 0; fi; printf '%s' \"$out\"; if [ -n \"$out\" ]; then printf ' '; fi; printf 'current power limit is %s W' \"$cur\"; exit 1",
                target = target_w
            ),
        });
    }
    if profile == Profile::Custom && caps.has_nvidia_runtime_pm {
        if let (Some(path), Some(auto)) = (
            crate::backend::hardware::nvidia_power_control_path(),
            custom.nvidia_autosuspend,
        ) {
            let target = if auto { "auto" } else { "on" };
            steps.push(Step {
                label: format!(
                    "NVIDIA runtime power → {}",
                    if auto { "auto suspend" } else { "always on" }
                ),
                subsystem: "NVIDIA Runtime PM".to_string(),
                current: read_sys(&path),
                target: target.to_string(),
                command: format!("echo {} > {}", target, shell_quote(&path)),
            });
        }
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
                "applied=0; for p in /sys/class/powercap/intel-rapl:* /sys/class/powercap/intel-rapl/intel-rapl:*; do [ -f \"$p/name\" ] || continue; grep -q '^package' \"$p/name\" || continue; if [ -w \"$p/constraint_0_power_limit_uw\" ] && echo {} > \"$p/constraint_0_power_limit_uw\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                target_uw
            ),
        });
    }

    if let Some(max_w) = caps.rapl_pl2_max_w {
        let target_w = if profile == Profile::Custom {
            if let Some(w) = custom.rapl_pl2_w {
                w.clamp(5, max_w)
            } else {
                max_w
            }
        } else {
            let pct = match profile {
                Profile::UltraSave => 45,
                Profile::Save => 70,
                Profile::Balanced => 100,
                Profile::Performance => 100,
                Profile::Custom => 100,
            };
            ((max_w * pct) / 100).clamp(5, max_w)
        };
        let target_uw = target_w as u64 * 1_000_000;
        steps.push(Step {
            label: format!("RAPL PL2 (short-term) → {} W", target_w),
            subsystem: "CPU Power Limit (PL2)".to_string(),
            current: format!("max {} W", max_w),
            target: format!("{} W", target_w),
            command: format!(
                "applied=0; for p in /sys/class/powercap/intel-rapl:* /sys/class/powercap/intel-rapl/intel-rapl:*; do [ -f \"$p/name\" ] || continue; grep -q '^package' \"$p/name\" || continue; if [ -w \"$p/constraint_1_power_limit_uw\" ] && echo {} > \"$p/constraint_1_power_limit_uw\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                target_uw
            ),
        });
    }

    // 7. PCIe ASPM policy.
    if caps.has_pcie_aspm
        && !caps.available_aspm_policies.is_empty()
        && !aspm_unsupported
    {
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
            command: "applied=0; for d in /sys/bus/usb/devices/*; do [ -f \"$d/power/control\" ] || continue; if grep -qs \"^03$\" \"$d\"/*/bInterfaceClass; then continue; fi; if echo auto > \"$d/power/control\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]".to_string(),
        });
    }

    // 11. Wi-Fi power save via `iw`.
    if caps.has_iw && caps.has_wifi_device {
        let mode = if target_wifi { "on" } else { "off" };
        let iw = shell_quote(crate::backend::hardware::iw_binary());
        steps.push(Step {
            label: format!("Wi-Fi power save → {}", mode),
            subsystem: "Wi-Fi Power".to_string(),
            current: "auto".to_string(),
            target: mode.to_string(),
            command: format!(
                "applied=0; for iface in $({iw} dev 2>/dev/null | awk '$1==\"Interface\"{{print $2}}'); do if {iw} dev \"$iface\" set power_save {mode} 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                iw = iw,
                mode = mode
            ),
        });
    }

    // 12. VM dirty writeback interval.
    if caps.has_writeback {
        steps.push(Step {
            label: format!("VM dirty writeback → {} cs", target_wb),
            subsystem: "VM Writeback".to_string(),
            current: read_sys("/proc/sys/vm/dirty_writeback_centisecs"),
            target: format!("{} cs", target_wb),
            command: format!("echo {} > /proc/sys/vm/dirty_writeback_centisecs", target_wb),
        });
    }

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
        if caps.has_swappiness {
            steps.push(Step {
                label: format!("VM swappiness → {}", custom.swappiness),
                subsystem: "VM Swappiness".to_string(),
                current: read_sys("/proc/sys/vm/swappiness"),
                target: format!("{}", custom.swappiness),
                command: format!("echo {} > /proc/sys/vm/swappiness", custom.swappiness),
            });
        }
        if let Some(min_path) = crate::backend::hardware::min_perf_pct_path() {
            steps.push(Step {
                label: format!("CPU min perf floor → {}%", custom.min_freq_pct),
                subsystem: "CPU Min Freq".to_string(),
                current: format!("{}%", read_sys(min_path)),
                target: format!("{}%", custom.min_freq_pct),
                command: format!("echo {} > {}", custom.min_freq_pct, min_path),
            });
        }
        if caps.has_charge_limit {
            if let Some(limit) = custom.battery_charge_limit_pct {
                let current = crate::backend::hardware::current_battery_charge_limit()
                    .map(|v| format!("{}%", v))
                    .unwrap_or_else(|| "auto".to_string());
                let (target, command) = if caps.charge_limit_conservation {
                    let mode = if limit < 100 { 1 } else { 0 };
                    let target = if mode == 1 {
                        "60% (Conservation Mode)".to_string()
                    } else {
                        "100%".to_string()
                    };
                    (
                        target,
                        format!(
                            "applied=0; for f in /sys/bus/platform/drivers/ideapad_acpi/*/conservation_mode /sys/bus/platform/devices/VPC2004:*/conservation_mode; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                            mode
                        ),
                    )
                } else {
                    (
                        format!("{}%", limit),
                        format!(
                            "applied=0; for f in /sys/class/power_supply/BAT*/charge_control_end_threshold; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                            limit
                        ),
                    )
                };
                steps.push(Step {
                    label: format!("Battery charge limit → {}", target),
                    subsystem: "Battery Charge Limit".to_string(),
                    current,
                    target,
                    command,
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
                        "applied=0; for f in /sys/devices/system/cpu/cpu*/power/energy_perf_bias; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                        epb
                    ),
                });
            }
        }
        if caps.has_hwp_dynamic_boost {
            if let (Some(path), Some(on)) = (
                crate::backend::hardware::intel_pstate_toggle_path("hwp_dynamic_boost"),
                custom.hwp_dynamic_boost,
            ) {
                let target = if on { "1" } else { "0" };
                steps.push(Step {
                    label: format!(
                        "HWP dynamic boost → {}",
                        if on { "enabled" } else { "disabled" }
                    ),
                    subsystem: "HWP Dynamic Boost".to_string(),
                    current: read_sys(&path),
                    target: target.to_string(),
                    command: format!("echo {} > {}", target, shell_quote(&path)),
                });
            }
        }
        if caps.has_intel_energy_efficiency {
            if let (Some(path), Some(on)) = (
                crate::backend::hardware::intel_pstate_toggle_path("energy_efficiency"),
                custom.intel_energy_efficiency,
            ) {
                let target = if on { "1" } else { "0" };
                steps.push(Step {
                    label: format!(
                        "Intel energy efficiency → {}",
                        if on { "enabled" } else { "disabled" }
                    ),
                    subsystem: "Energy Efficiency".to_string(),
                    current: read_sys(&path),
                    target: target.to_string(),
                    command: format!("echo {} > {}", target, shell_quote(&path)),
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
                    "applied=0; for f in /sys/block/sd*/queue/scheduler /sys/block/nvme*/queue/scheduler /sys/block/vd*/queue/scheduler; do if [ -w \"$f\" ] && echo {} > \"$f\" 2>/dev/null; then applied=1; fi; done; [ \"$applied\" -eq 1 ]",
                    sched
                ),
            });
        }
    }

    (steps, report)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyStatus {
    Ok,
    Mismatch(String),
    Skipped(String),
}

#[derive(Debug, Clone)]
pub struct VerifyItem {
    pub subsystem: String,
    pub expected: String,
    pub actual: String,
    pub status: VerifyStatus,
}

fn read_trim(path: &str) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_first_io_scheduler() -> Option<String> {
    let entries = fs::read_dir("/sys/block").ok()?;
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("sd") || n.starts_with("nvme") || n.starts_with("vd"))
        .collect();
    names.sort();
    for name in names {
        if let Some(raw) = read_trim(&format!("/sys/block/{}/queue/scheduler", name)) {
            for tok in raw.split_whitespace() {
                if tok.starts_with('[') && tok.ends_with(']') {
                    return Some(tok.trim_matches(|c| c == '[' || c == ']').to_string());
                }
            }
        }
    }
    None
}

fn read_intel_gpu_max_mhz() -> Option<u32> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    let mut dirs: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        for candidate in [
            dir.join("gt_max_freq_mhz"),
            dir.join("gt/gt0/rps_max_freq_mhz"),
        ] {
            if let Ok(raw) = fs::read_to_string(&candidate) {
                if let Ok(v) = raw.trim().parse::<u32>() {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn read_intel_gpu_min_mhz() -> Option<u32> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    let mut dirs: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        for candidate in [
            dir.join("gt_min_freq_mhz"),
            dir.join("gt/gt0/rps_min_freq_mhz"),
        ] {
            if let Ok(raw) = fs::read_to_string(&candidate) {
                if let Ok(v) = raw.trim().parse::<u32>() {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn read_amd_gpu_level() -> Option<String> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    let mut dirs: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        if let Some(v) = read_trim(
            &dir.join("device/power_dpm_force_performance_level")
                .to_string_lossy(),
        ) {
            return Some(v);
        }
    }
    None
}

fn read_rapl_constraint_uw(index: u8) -> Option<u64> {
    let file = format!("constraint_{}_power_limit_uw", index);
    for (p, name) in crate::backend::hardware::powercap_entries() {
        if !name.to_lowercase().starts_with("package") {
            continue;
        }
        if let Some(raw) = read_trim(&p.join(&file).to_string_lossy()) {
            if let Ok(uw) = raw.parse::<u64>() {
                return Some(uw);
            }
        }
    }
    None
}

fn read_rapl_pl1_uw() -> Option<u64> {
    read_rapl_constraint_uw(0)
}

fn read_rapl_pl2_uw() -> Option<u64> {
    read_rapl_constraint_uw(1)
}

fn read_all_sata_policies() -> Vec<String> {
    let Ok(entries) = fs::read_dir("/sys/class/scsi_host") else {
        return Vec::new();
    };
    let mut hosts: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    hosts.sort();
    let mut out = Vec::new();
    for host in hosts {
        if let Some(v) = read_trim(&format!(
            "/sys/class/scsi_host/{}/link_power_management_policy",
            host
        )) {
            out.push(v);
        }
    }
    out
}

fn evaluate_sata_policies(target: &str, policies: &[String]) -> VerifyItem {
    let matching = policies.iter().filter(|p| p.as_str() == target).count();
    let actual = if policies.is_empty() {
        "unreadable".to_string()
    } else if matching > 0 {
        format!("{} ({}/{} hosts)", target, matching, policies.len())
    } else {
        let mut unique: Vec<&str> = policies.iter().map(|s| s.as_str()).collect();
        unique.sort_unstable();
        unique.dedup();
        format!("{} (0/{} hosts)", unique.join("/"), policies.len())
    };
    if matching > 0 {
        VerifyItem {
            subsystem: "SATA ALPM".to_string(),
            expected: target.to_string(),
            actual,
            status: VerifyStatus::Ok,
        }
    } else {
        VerifyItem {
            subsystem: "SATA ALPM".to_string(),
            expected: target.to_string(),
            actual,
            status: if policies.is_empty() {
                VerifyStatus::Mismatch("could not read SATA ALPM policy".to_string())
            } else {
                VerifyStatus::Mismatch(String::new())
            },
        }
    }
}

fn read_wifi_power_save() -> Option<String> {
    let iw = crate::backend::hardware::iw_binary();
    let out = std::process::Command::new(iw).arg("dev").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let iface = text.lines().find_map(|line| {
        line.trim()
            .strip_prefix("Interface ")
            .map(|s| s.trim().to_string())
    })?;
    let out = std::process::Command::new(iw)
        .args(["dev", &iface, "get", "power_save"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    if text.contains("off") {
        Some("off".to_string())
    } else if text.contains("on") {
        Some("on".to_string())
    } else {
        None
    }
}

fn count_usb_autosuspend() -> usize {
    let Ok(entries) = fs::read_dir("/sys/bus/usb/devices") else {
        return 0;
    };
    let mut count = 0;
    for entry in entries.flatten() {
        let dir = entry.path();
        if read_trim(&dir.join("power/control").to_string_lossy()).as_deref() != Some("auto") {
            continue;
        }
        let mut hid = false;
        if let Ok(sub) = fs::read_dir(&dir) {
            for s in sub.flatten() {
                if let Some(class) =
                    read_trim(&s.path().join("bInterfaceClass").to_string_lossy())
                {
                    if class == "03" {
                        hid = true;
                        break;
                    }
                }
            }
        }
        if !hid {
            count += 1;
        }
    }
    count
}

fn count_online_cpus() -> Option<usize> {
    let entries = fs::read_dir("/sys/devices/system/cpu").ok()?;
    let mut count = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(rest) = name.strip_prefix("cpu") else {
            continue;
        };
        if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let online = entry.path().join("online");
        if online.exists() {
            if read_trim(&online.to_string_lossy()).as_deref() == Some("1") {
                count += 1;
            }
        } else {
            count += 1;
        }
    }
    Some(count)
}

fn cmp_text(subsystem: &str, expected: &str, actual: Option<String>) -> VerifyItem {
    match actual {
        Some(a) if a.trim() == expected.trim() => VerifyItem {
            subsystem: subsystem.to_string(),
            expected: expected.to_string(),
            actual: a,
            status: VerifyStatus::Ok,
        },
        Some(a) => VerifyItem {
            subsystem: subsystem.to_string(),
            expected: expected.to_string(),
            actual: a,
            status: VerifyStatus::Mismatch(String::new()),
        },
        None => VerifyItem {
            subsystem: subsystem.to_string(),
            expected: expected.to_string(),
            actual: "unreadable".to_string(),
            status: VerifyStatus::Mismatch("could not read current value".to_string()),
        },
    }
}

fn cmp_u64(subsystem: &str, expected: u64, actual: Option<u64>, unit: &str) -> VerifyItem {
    let expected_text = format!("{}{}", expected, unit);
    match actual {
        Some(a) if a == expected => VerifyItem {
            subsystem: subsystem.to_string(),
            expected: expected_text,
            actual: format!("{}{}", a, unit),
            status: VerifyStatus::Ok,
        },
        Some(a) => VerifyItem {
            subsystem: subsystem.to_string(),
            expected: expected_text,
            actual: format!("{}{}", a, unit),
            status: VerifyStatus::Mismatch(String::new()),
        },
        None => VerifyItem {
            subsystem: subsystem.to_string(),
            expected: expected_text,
            actual: "unreadable".to_string(),
            status: VerifyStatus::Mismatch("could not read current value".to_string()),
        },
    }
}

/// Reads back the kernel/hardware state after a profile is applied and compares
/// every control with the intended target. Items that cannot be checked on the
/// current hardware are skipped rather than reported as failures.
pub fn verify_profile(
    profile: Profile,
    caps: &HardwareCapabilities,
    custom_raw: &CustomConfig,
    daemon_applied: bool,
) -> Vec<VerifyItem> {
    let custom = custom_raw.clone().clamped(caps.cpu_count);
    let mut items = Vec::new();

    let is_active_pstate = matches!(
        caps.scaling_driver.as_deref(),
        Some("intel_pstate") | Some("amd-pstate-epp")
    ) || caps.has_intel_pstate;

    let (target_freq_pct, target_turbo, target_cores, target_gpu, target_sata, target_usb, target_audio, target_wifi, target_wb, target_nmi) =
        match profile {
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
                false,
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

    if daemon_applied {
        let target = match profile {
            Profile::Performance => "performance",
            Profile::Balanced => "balanced",
            Profile::Save | Profile::UltraSave => "power-saver",
            Profile::Custom => "balanced",
        };
        let actual = execute_command("powerprofilesctl", &["get"])
            .ok()
            .map(|s| s.trim().to_string());
        items.push(cmp_text("Power Daemon (PPD)", target, actual));
    }

    if caps.cpu_count > 1
        && caps.has_cores_online
        && (!daemon_applied || profile == Profile::Custom || profile == Profile::UltraSave)
    {
        let expected_cores = if target_cores == 0 || target_cores >= caps.cpu_count {
            caps.cpu_count
        } else {
            target_cores
        };
        let actual = count_online_cpus();
        let subsystem = if target_cores == 0 || target_cores >= caps.cpu_count {
            "CPU Cores"
        } else {
            "CPU Cores (Custom)"
        };
        items.push(cmp_u64(subsystem, expected_cores as u64, actual.map(|c| c as u64), " online"));
    }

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
            let actual = read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor");
            items.push(cmp_text("CPU Governor", gov, actual));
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
                let actual = read_trim(
                    "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference",
                );
                items.push(cmp_text("CPU EPP", epp, actual));
            }
        }
    }

    if caps.has_max_perf_pct {
        let path = crate::backend::hardware::max_perf_pct_path()
            .unwrap_or("/sys/devices/system/cpu/intel_pstate/max_perf_pct");
        let actual = read_trim(path).and_then(|v| v.parse::<u64>().ok());
        items.push(cmp_u64(
            "CPU Max Perf",
            target_freq_pct as u64,
            actual,
            "%",
        ));
    } else if let (Some(min_khz), Some(max_khz)) = (caps.cpu_min_freq_khz, caps.cpu_max_freq_khz) {
        let target_khz =
            min_khz + ((max_khz.saturating_sub(min_khz)) * target_freq_pct as u64) / 100;
        let target_khz = target_khz.clamp(min_khz, max_khz);
        let actual = read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_max_freq")
            .and_then(|v| v.parse::<u64>().ok());
        items.push(cmp_u64("CPU Max Freq", target_khz, actual, " kHz"));
    }

    if caps.has_intel_no_turbo {
        let actual_raw = read_trim("/sys/devices/system/cpu/intel_pstate/no_turbo");
        let actual = actual_raw.map(|raw| match raw.as_str() {
            "0" => "enabled".to_string(),
            "1" => "disabled".to_string(),
            other => other.to_string(),
        });
        let expected = if target_turbo { "enabled" } else { "disabled" };
        items.push(cmp_text("CPU Turbo Boost", expected, actual));
    } else if caps.has_cpufreq_boost {
        let actual_raw = read_trim("/sys/devices/system/cpu/cpufreq/boost");
        let actual = actual_raw.map(|raw| match raw.as_str() {
            "1" => "enabled".to_string(),
            "0" => "disabled".to_string(),
            other => other.to_string(),
        });
        let expected = if target_turbo { "enabled" } else { "disabled" };
        items.push(cmp_text("CPU Boost", expected, actual));
    }

    let msr_blocked = matches!(
        crate::config::load_msr_status().as_deref(),
        Some("locked") | Some("unsupported")
    );
    let expect_undervolt = if profile == Profile::Custom
        && custom.undervolt_mv < 0
        && caps.has_msr_undervolt
        && !msr_blocked
    {
        Some(
            custom
                .undervolt_mv
                .clamp(crate::backend::undervolt::MIN_UNDERVOLT_MV, 0),
        )
    } else if caps.has_msr_undervolt
        && crate::config::load_msr_status().as_deref() == Some("available")
    {
        Some(0)
    } else {
        None
    };
    if profile == Profile::Custom
        && custom.undervolt_mv < 0
        && caps.has_msr_undervolt
        && msr_blocked
    {
        items.push(VerifyItem {
            subsystem: "Undervolt (MSR)".to_string(),
            expected: format!("{} mV", custom.undervolt_mv),
            actual: "BIOS/MSR locked".to_string(),
            status: VerifyStatus::Skipped(
                "MSR 0x150 is locked/unsupported by BIOS; undervolt was not applied".to_string(),
            ),
        });
    }
    if let Some(mv) = expect_undervolt {
        let expected = format!("{} mV", mv);
        let item = match crate::backend::undervolt::read_offsets() {
            Ok((core, cache)) => {
                let actual = format!("core {} mV / cache {} mV", core, cache);
                if core == mv && cache == mv {
                    VerifyItem {
                        subsystem: "Undervolt (MSR)".to_string(),
                        expected,
                        actual,
                        status: VerifyStatus::Ok,
                    }
                } else {
                    VerifyItem {
                        subsystem: "Undervolt (MSR)".to_string(),
                        expected,
                        actual,
                        status: VerifyStatus::Mismatch(
                            "MSR readback does not match requested offset".to_string(),
                        ),
                    }
                }
            }
            Err(crate::backend::undervolt::MsrError::Permission(_))
            | Err(crate::backend::undervolt::MsrError::NoDevice(_)) => VerifyItem {
                subsystem: "Undervolt (MSR)".to_string(),
                expected,
                actual: "requires root".to_string(),
                status: VerifyStatus::Skipped("root privileges required to read MSR".to_string()),
            },
            Err(err) => VerifyItem {
                subsystem: "Undervolt (MSR)".to_string(),
                expected,
                actual: "unavailable".to_string(),
                status: VerifyStatus::Mismatch(err.to_string()),
            },
        };
        items.push(item);
    }

    if caps.has_intel_gpu_freq {
        if let (Some(min_mhz), Some(max_mhz)) = (caps.intel_gpu_min_mhz, caps.intel_gpu_max_mhz) {
            let pct = match target_gpu {
                GpuMode::LowPower => {
                    if profile == Profile::UltraSave {
                        45
                    } else {
                        65
                    }
                }
                GpuMode::Balanced => 90,
                GpuMode::HighPerformance => 100,
            };
            let computed_mhz = (min_mhz + ((max_mhz.saturating_sub(min_mhz)) * pct) / 100)
                .clamp(min_mhz, max_mhz);
            let target_mhz = if profile == Profile::Custom {
                custom
                    .intel_gpu_max_mhz
                    .map(|mhz| mhz.clamp(min_mhz, max_mhz))
                    .unwrap_or(computed_mhz)
            } else {
                computed_mhz
            };
            let actual = read_intel_gpu_max_mhz();
            let expected_text = format!("{} MHz", target_mhz);
            let item = match actual {
                Some(a) if (a as i64 - target_mhz as i64).abs() <= 15 => VerifyItem {
                    subsystem: "Intel GPU Freq".to_string(),
                    expected: expected_text,
                    actual: format!("{} MHz", a),
                    status: VerifyStatus::Ok,
                },
                Some(a) => VerifyItem {
                    subsystem: "Intel GPU Freq".to_string(),
                    expected: expected_text,
                    actual: format!("{} MHz", a),
                    status: VerifyStatus::Mismatch(String::new()),
                },
                None => VerifyItem {
                    subsystem: "Intel GPU Freq".to_string(),
                    expected: expected_text,
                    actual: "unreadable".to_string(),
                    status: VerifyStatus::Mismatch("could not read current value".to_string()),
                },
            };
            items.push(item);
            if profile == Profile::Custom {
                let min_target = custom
                    .intel_gpu_min_mhz
                    .map(|mhz| mhz.clamp(min_mhz, max_mhz))
                    .unwrap_or(min_mhz)
                    .min(target_mhz);
                let expected_text = format!("{} MHz", min_target);
                let actual_min = read_intel_gpu_min_mhz();
                items.push(match actual_min {
                    Some(a) if (a as i64 - min_target as i64).abs() <= 15 => VerifyItem {
                        subsystem: "Intel GPU Min Freq".to_string(),
                        expected: expected_text,
                        actual: format!("{} MHz", a),
                        status: VerifyStatus::Ok,
                    },
                    Some(a) => VerifyItem {
                        subsystem: "Intel GPU Min Freq".to_string(),
                        expected: expected_text,
                        actual: format!("{} MHz", a),
                        status: VerifyStatus::Mismatch(String::new()),
                    },
                    None => VerifyItem {
                        subsystem: "Intel GPU Min Freq".to_string(),
                        expected: expected_text,
                        actual: "unreadable".to_string(),
                        status: VerifyStatus::Mismatch("could not read current value".to_string()),
                    },
                });
            }
        }
    }

    if caps.has_amd_gpu_dpm {
        let level = match target_gpu {
            GpuMode::LowPower => "low",
            GpuMode::Balanced => "auto",
            GpuMode::HighPerformance => "high",
        };
        items.push(cmp_text("AMD GPU DPM", level, read_amd_gpu_level()));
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
        let expected_text = format!("{} W", target_w);
        let actual = crate::backend::hardware::current_nvidia_power_limit_w();
        let item = match actual {
            Some(a) if (a as i64 - target_w as i64).abs() <= 1 => VerifyItem {
                subsystem: "NVIDIA Power Limit".to_string(),
                expected: expected_text,
                actual: format!("{} W", a),
                status: VerifyStatus::Ok,
            },
            Some(a) => VerifyItem {
                subsystem: "NVIDIA Power Limit".to_string(),
                expected: expected_text,
                actual: format!("{} W", a),
                status: VerifyStatus::Mismatch(String::new()),
            },
            None => VerifyItem {
                subsystem: "NVIDIA Power Limit".to_string(),
                expected: expected_text,
                actual: "unreadable".to_string(),
                status: VerifyStatus::Mismatch("could not read power limit".to_string()),
            },
        };
        items.push(item);
    }
    if profile == Profile::Custom && caps.has_nvidia_runtime_pm {
        if let (Some(path), Some(auto)) = (
            crate::backend::hardware::nvidia_power_control_path(),
            custom.nvidia_autosuspend,
        ) {
            let expected = if auto { "auto" } else { "on" };
            items.push(cmp_text("NVIDIA Runtime PM", expected, read_trim(&path)));
        }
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
        let actual = read_rapl_pl1_uw().map(|uw| uw / 1_000_000);
        items.push(cmp_u64(
            "CPU Power Limit (PL1)",
            target_w as u64,
            actual,
            " W",
        ));
    }

    if let Some(max_w) = caps.rapl_pl2_max_w {
        let target_w = if profile == Profile::Custom {
            if let Some(w) = custom.rapl_pl2_w {
                w.clamp(5, max_w)
            } else {
                max_w
            }
        } else {
            let pct = match profile {
                Profile::UltraSave => 45,
                Profile::Save => 70,
                Profile::Balanced => 100,
                Profile::Performance => 100,
                Profile::Custom => 100,
            };
            ((max_w * pct) / 100).clamp(5, max_w)
        };
        let actual = read_rapl_pl2_uw().map(|uw| uw / 1_000_000);
        items.push(cmp_u64(
            "CPU Power Limit (PL2)",
            target_w as u64,
            actual,
            " W",
        ));
    }

    if caps.has_pcie_aspm
        && !caps.available_aspm_policies.is_empty()
        && crate::config::load_aspm_status().as_deref() != Some("unsupported")
    {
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
            let actual = read_trim("/sys/module/pcie_aspm/parameters/policy").map(|raw| {
                raw.split_whitespace()
                    .find(|tok| tok.starts_with('[') && tok.ends_with(']'))
                    .map(|tok| tok.trim_matches(|c| c == '[' || c == ']').to_string())
                    .unwrap_or_else(|| raw.clone())
            });
            items.push(cmp_text("PCIe ASPM", policy, actual));
        }
    }

    if caps.has_sata_storage {
        items.push(evaluate_sata_policies(
            target_sata,
            &read_all_sata_policies(),
        ));
    }

    if caps.has_intel_hda_audio {
        let expected = if target_audio { "1" } else { "0" };
        let actual = read_trim("/sys/module/snd_hda_intel/parameters/power_save");
        items.push(cmp_text("Audio Power", expected, actual));
    }

    if caps.has_usb_buses && target_usb {
        let auto_count = count_usb_autosuspend();
        let item = if auto_count > 0 {
            VerifyItem {
                subsystem: "USB Power".to_string(),
                expected: "auto (non-HID)".to_string(),
                actual: format!("{} device(s) auto", auto_count),
                status: VerifyStatus::Ok,
            }
        } else {
            VerifyItem {
                subsystem: "USB Power".to_string(),
                expected: "auto (non-HID)".to_string(),
                actual: "no non-HID device set to auto".to_string(),
                status: VerifyStatus::Mismatch(String::new()),
            }
        };
        items.push(item);
    }

    if caps.has_iw && caps.has_wifi_device {
        let expected = if target_wifi { "on" } else { "off" };
        items.push(cmp_text(
            "Wi-Fi Power",
            expected,
            read_wifi_power_save(),
        ));
    }

    if caps.has_writeback {
        let actual = read_trim("/proc/sys/vm/dirty_writeback_centisecs")
            .and_then(|v| v.parse::<u64>().ok());
        items.push(cmp_u64(
            "VM Writeback",
            target_wb as u64,
            actual,
            " cs",
        ));
    }

    if caps.has_nmi_watchdog {
        let expected = if target_nmi { 1u64 } else { 0u64 };
        let actual = read_trim("/proc/sys/kernel/nmi_watchdog").and_then(|v| v.parse::<u64>().ok());
        items.push(cmp_u64("NMI Watchdog", expected, actual, ""));
    }

    if profile == Profile::Custom {
        if caps.has_swappiness {
            let actual = read_trim("/proc/sys/vm/swappiness")
                .and_then(|v| v.parse::<u64>().ok());
            items.push(cmp_u64(
                "VM Swappiness",
                custom.swappiness as u64,
                actual,
                "",
            ));
        }
        if let Some(path) = crate::backend::hardware::min_perf_pct_path() {
            let actual = read_trim(path).and_then(|v| v.parse::<u64>().ok());
            items.push(cmp_u64(
                "CPU Min Freq",
                custom.min_freq_pct as u64,
                actual,
                "%",
            ));
        }
        if caps.has_charge_limit {
            if let Some(limit) = custom.battery_charge_limit_pct {
                let expected = if caps.charge_limit_conservation {
                    if limit < 100 {
                        60
                    } else {
                        100
                    }
                } else {
                    limit
                };
                let actual = crate::backend::hardware::current_battery_charge_limit();
                items.push(cmp_u64(
                    "Battery Charge Limit",
                    expected as u64,
                    actual.map(|v| v as u64),
                    "%",
                ));
            }
        }
        if caps.has_intel_epb {
            if let Some(epb) = custom.intel_epb {
                let actual = read_trim("/sys/devices/system/cpu/cpu0/power/energy_perf_bias")
                    .or_else(|| {
                        read_trim("/sys/devices/system/cpu/cpu0/cpufreq/energy_perf_bias")
                    })
                    .and_then(|v| v.parse::<u64>().ok());
                items.push(cmp_u64("Intel EPB", epb as u64, actual, ""));
            }
        }
        if caps.has_hwp_dynamic_boost {
            if let Some(on) = custom.hwp_dynamic_boost {
                let actual = crate::backend::hardware::intel_pstate_toggle_path("hwp_dynamic_boost")
                    .and_then(|p| read_trim(&p))
                    .and_then(|v| v.parse::<u64>().ok());
                items.push(cmp_u64(
                    "HWP Dynamic Boost",
                    u64::from(on),
                    actual,
                    "",
                ));
            }
        }
        if caps.has_intel_energy_efficiency {
            if let Some(on) = custom.intel_energy_efficiency {
                let actual =
                    crate::backend::hardware::intel_pstate_toggle_path("energy_efficiency")
                        .and_then(|p| read_trim(&p))
                        .and_then(|v| v.parse::<u64>().ok());
                items.push(cmp_u64(
                    "Energy Efficiency",
                    u64::from(on),
                    actual,
                    "",
                ));
            }
        }
        if let Some(sched) = custom
            .io_scheduler
            .as_deref()
            .filter(|s| caps.available_io_schedulers.iter().any(|a| a == s))
        {
            items.push(cmp_text(
                "I/O Scheduler",
                sched,
                read_first_io_scheduler(),
            ));
        }
    }

    items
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
            has_cores_online: true,
            ..Default::default()
        }
    }

    #[test]
    fn ultrasave_aggressively_caps_cpu_igpu_and_halves_cores() {
        let (steps, _report) = build_profile_steps_impl(
            Profile::UltraSave,
            &mock_intel_caps(),
            false,
            &CustomConfig::default(),
            false,
        );
        assert!(steps.iter().any(|s| s.label.contains("45%")));
        assert!(steps.iter().any(|s| s.label == "Intel Turbo Boost → disabled"));
        assert!(steps.iter().any(|s| s.label == "PCIe ASPM → powersupersave"));
        assert!(steps.iter().any(|s| s.label.contains("Intel iGPU max freq")));
        assert!(steps.iter().any(|s| s.label == "CPU cores online → 6/12"));
        assert!(steps
            .iter()
            .any(|s| s.command.contains("cpu6/online") && s.command.contains("echo 0")));
        assert!(!steps
            .iter()
            .any(|s| s.command.contains("cpu0/online; if [ -w \"$f\" ] && echo 0")));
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
        assert_eq!(cfg.undervolt_mv, -70);
        assert_eq!(cfg.max_online_cores, 2);
        assert_eq!(cfg.dirty_writeback_cs, 100);
    }

    #[test]
    fn custom_battery_limit_uses_conservation_mode_when_needed() {
        let mut caps = mock_intel_caps();
        caps.has_charge_limit = true;
        caps.charge_limit_conservation = true;
        let custom = CustomConfig {
            battery_charge_limit_pct: Some(60),
            ..Default::default()
        };
        let (steps, _) = build_profile_steps(Profile::Custom, &caps, false, &custom);
        assert!(steps.iter().any(|s| {
            s.label.contains("Conservation") && s.command.contains("conservation_mode")
        }));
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

    #[test]
    fn verify_profile_skips_unsupported_hardware() {
        let caps = HardwareCapabilities::default();
        let items = verify_profile(
            Profile::Balanced,
            &caps,
            &CustomConfig::default(),
            false,
        );
        assert!(items.is_empty());
    }

    #[test]
    fn verification_helpers_compare_values() {
        let ok = cmp_text("CPU Governor", "powersave", Some("powersave".to_string()));
        assert_eq!(ok.status, VerifyStatus::Ok);
        let mismatch = cmp_u64("CPU Max Perf", 75, Some(90), "%");
        assert!(matches!(mismatch.status, VerifyStatus::Mismatch(_)));
        assert_eq!(mismatch.expected, "75%");
        assert_eq!(mismatch.actual, "90%");
        let unreadable = cmp_text("CPU EPP", "power", None);
        assert!(matches!(unreadable.status, VerifyStatus::Mismatch(_)));
    }

    #[test]
    fn clean_shell_error_strips_shell_and_echo_prefixes() {
        assert_eq!(
            clean_shell_error("sh: 22: echo: echo: I/O error\n"),
            "I/O error"
        );
        assert_eq!(clean_shell_error("echo: permission denied"), "permission denied");
        assert_eq!(clean_shell_error("  plain failure  "), "plain failure");
    }

    #[test]
    fn aspm_write_errors_are_classified_as_unsupported() {
        assert!(is_aspm_unsupported_error("i/o error"));
        assert!(is_aspm_unsupported_error("invalid argument"));
        assert!(is_aspm_unsupported_error("operation not supported"));
        assert!(is_aspm_unsupported_error("permission denied"));
        assert!(!is_aspm_unsupported_error("no such file or directory"));
    }

    #[test]
    fn sata_verify_passes_when_any_host_matches() {
        let policies = vec![
            "keep_firmware_settings".to_string(),
            "keep_firmware_settings".to_string(),
            "keep_firmware_settings".to_string(),
            "keep_firmware_settings".to_string(),
            "max_performance".to_string(),
        ];
        let ok = evaluate_sata_policies("max_performance", &policies);
        assert_eq!(ok.status, VerifyStatus::Ok);
        assert_eq!(ok.actual, "max_performance (1/5 hosts)");

        let bad = evaluate_sata_policies("min_power", &policies);
        assert!(matches!(bad.status, VerifyStatus::Mismatch(_)));
        assert_eq!(bad.actual, "keep_firmware_settings/max_performance (0/5 hosts)");

        let empty = evaluate_sata_policies("min_power", &[]);
        assert!(matches!(empty.status, VerifyStatus::Mismatch(_)));
        assert_eq!(empty.actual, "unreadable");
    }

    fn full_mock_caps() -> HardwareCapabilities {
        let mut caps = mock_intel_caps();
        caps.has_intel_no_turbo = true;
        caps.has_max_perf_pct = true;
        caps.has_intel_gpu_freq = true;
        caps.has_intel_hda_audio = true;
        caps.has_usb_buses = true;
        caps.has_writeback = true;
        caps.has_nmi_watchdog = true;
        caps.has_swappiness = true;
        caps.has_intel_epb = true;
        caps.has_hwp_dynamic_boost = true;
        caps.has_intel_energy_efficiency = true;
        caps.available_io_schedulers = vec!["mq-deadline".to_string(), "bfq".to_string()];
        caps.rapl_pl1_max_w = Some(45);
        caps.rapl_pl2_max_w = Some(90);
        caps.has_pcie_aspm = false;
        caps.has_sata_storage = false;
        caps.has_charge_limit = false;
        caps.has_msr_undervolt = false;
        caps
    }

    #[test]
    fn save_profile_disables_turbo_boost() {
        let caps = full_mock_caps();
        let (steps, _) = build_profile_steps_impl(
            Profile::Save,
            &caps,
            false,
            &CustomConfig::default(),
            false,
        );
        let turbo = steps
            .iter()
            .find(|s| s.subsystem == "CPU Turbo Boost")
            .expect("Save turbo step missing");
        assert_eq!(turbo.label, "Intel Turbo Boost → disabled");
        assert!(turbo.command.contains("echo 1 > /sys/devices/system/cpu/intel_pstate/no_turbo"));
        let items = verify_profile(Profile::Save, &caps, &CustomConfig::default(), false);
        let turbo_v = items
            .iter()
            .find(|i| i.subsystem == "CPU Turbo Boost")
            .expect("Save turbo verify missing");
        assert_eq!(turbo_v.expected, "disabled");
    }

    #[test]
    fn profile_build_steps_are_real_and_verified() {
        let caps = full_mock_caps();
        let custom = CustomConfig {
            governor: Some("powersave".to_string()),
            epp: Some("balance_power".to_string()),
            max_freq_pct: 70,
            min_freq_pct: 20,
            turbo_enabled: false,
            max_online_cores: 6,
            gpu_mode: GpuMode::Balanced,
            aspm_policy: None,
            sata_alpm: "med_power_with_dipm".to_string(),
            usb_autosuspend: true,
            audio_power_save: true,
            wifi_power_save: false,
            dirty_writeback_cs: 1500,
            nmi_watchdog: true,
            swappiness: 60,
            rapl_pl1_w: Some(30),
            rapl_pl2_w: Some(60),
            intel_gpu_max_mhz: Some(800),
            intel_gpu_min_mhz: Some(500),
            nvidia_autosuspend: None,
            nvidia_pl_w: None,
            battery_charge_limit_pct: None,
            intel_epb: Some(6),
            io_scheduler: Some("mq-deadline".to_string()),
            hwp_dynamic_boost: Some(false),
            intel_energy_efficiency: Some(true),
            undervolt_mv: 0,
        };
        for profile in [
            Profile::UltraSave,
            Profile::Save,
            Profile::Balanced,
            Profile::Performance,
            Profile::Custom,
        ] {
            let (steps, _) = build_profile_steps_impl(profile, &caps, false, &custom, false);
            assert!(!steps.is_empty(), "{:?} produced no steps", profile);
            let items = verify_profile(profile, &caps, &custom, false);
            let verified: std::collections::HashSet<&str> =
                items.iter().map(|i| i.subsystem.as_str()).collect();
            for step in &steps {
                assert!(!step.label.is_empty(), "{:?} empty label", profile);
                assert!(!step.subsystem.is_empty(), "{:?} empty subsystem", profile);
                assert!(!step.command.trim().is_empty(), "{:?} empty command", profile);
                assert!(
                    !step.command.contains("{}") && !step.command.contains("{target"),
                    "{:?} has unresolved placeholder in {}",
                    profile,
                    step.command
                );
                assert!(
                    verified.contains(step.subsystem.as_str()),
                    "{:?} build step '{}' has no matching verify item",
                    profile,
                    step.subsystem
                );
            }
        }
    }

    fn assert_profile_parity(
        caps: &HardwareCapabilities,
        custom: &CustomConfig,
        profiles: &[Profile],
    ) {
        for &profile in profiles {
            let (steps, _) = build_profile_steps_impl(profile, caps, false, custom, false);
            assert!(!steps.is_empty(), "{:?} produced no steps", profile);
            let items = verify_profile(profile, caps, custom, false);
            let verified: std::collections::HashSet<&str> =
                items.iter().map(|i| i.subsystem.as_str()).collect();
            for step in &steps {
                assert!(!step.label.is_empty(), "{:?} empty label", profile);
                assert!(!step.subsystem.is_empty(), "{:?} empty subsystem", profile);
                assert!(!step.command.trim().is_empty(), "{:?} empty command", profile);
                assert!(
                    !step.command.contains("{}") && !step.command.contains("{target"),
                    "{:?} has unresolved placeholder in {}",
                    profile,
                    step.command
                );
                assert!(
                    verified.contains(step.subsystem.as_str()),
                    "{:?} build step '{}' has no matching verify item",
                    profile,
                    step.subsystem
                );
            }
        }
    }

    fn cpufreq_fallback_caps() -> HardwareCapabilities {
        HardwareCapabilities {
            cpu_count: 8,
            scaling_driver: Some("acpi-cpufreq".to_string()),
            available_governors: ["performance", "powersave", "schedutil", "conservative", "ondemand"]
                .into_iter()
                .map(str::to_string)
                .collect(),
            available_epp: Vec::new(),
            has_intel_pstate: false,
            has_intel_no_turbo: false,
            has_amd_pstate: false,
            has_cpufreq_boost: true,
            has_pcie_aspm: false,
            has_sata_storage: true,
            has_intel_hda_audio: true,
            has_usb_buses: true,
            has_nmi_watchdog: true,
            has_swappiness: true,
            has_writeback: true,
            has_cores_online: true,
            has_max_perf_pct: false,
            cpu_min_freq_khz: Some(400_000),
            cpu_max_freq_khz: Some(4_000_000),
            has_charge_limit: true,
            available_io_schedulers: vec!["mq-deadline".to_string(), "bfq".to_string()],
            rapl_pl1_max_w: Some(45),
            rapl_pl2_max_w: Some(90),
            ..Default::default()
        }
    }

    #[test]
    fn cpufreq_fallback_profiles_build_and_verify_real_steps() {
        let caps = cpufreq_fallback_caps();
        let custom = CustomConfig {
            governor: Some("powersave".to_string()),
            max_freq_pct: 70,
            turbo_enabled: false,
            max_online_cores: 6,
            sata_alpm: "min_power".to_string(),
            usb_autosuspend: true,
            audio_power_save: true,
            battery_charge_limit_pct: Some(80),
            rapl_pl1_w: Some(30),
            rapl_pl2_w: Some(60),
            io_scheduler: Some("mq-deadline".to_string()),
            ..Default::default()
        };
        let profiles = [
            Profile::UltraSave,
            Profile::Save,
            Profile::Balanced,
            Profile::Performance,
            Profile::Custom,
        ];
        assert_profile_parity(&caps, &custom, &profiles);

        let (save_steps, _) = build_profile_steps_impl(Profile::Save, &caps, false, &custom, false);
        let boost = save_steps
            .iter()
            .find(|s| s.subsystem == "CPU Boost")
            .expect("Save cpufreq boost step missing");
        assert_eq!(boost.label, "CPU Boost → disabled");
        assert!(boost.command.contains("echo 0 > /sys/devices/system/cpu/cpufreq/boost"));
        let save_items = verify_profile(Profile::Save, &caps, &custom, false);
        let boost_v = save_items
            .iter()
            .find(|i| i.subsystem == "CPU Boost")
            .expect("Save cpufreq boost verify missing");
        assert_eq!(boost_v.expected, "disabled");

        let (custom_steps, _) =
            build_profile_steps_impl(Profile::Custom, &caps, false, &custom, false);
        assert!(custom_steps.iter().any(|s| s.subsystem == "CPU Max Freq"
            && s.command.contains("scaling_max_freq")));
        assert!(custom_steps.iter().any(|s| s.subsystem == "SATA ALPM"));
        assert!(custom_steps.iter().any(|s| s.subsystem == "Battery Charge Limit"));
    }

    #[test]
    fn amd_pstate_profiles_build_and_verify_real_steps() {
        let caps = HardwareCapabilities {
            cpu_count: 16,
            scaling_driver: Some("amd-pstate-epp".to_string()),
            available_governors: vec!["powersave".to_string(), "performance".to_string()],
            available_epp: ["power", "balance_power", "balance_performance", "performance"]
                .into_iter()
                .map(str::to_string)
                .collect(),
            has_intel_pstate: false,
            has_amd_pstate: true,
            has_intel_no_turbo: false,
            has_cpufreq_boost: true,
            has_writeback: true,
            has_nmi_watchdog: true,
            has_cores_online: true,
            has_max_perf_pct: false,
            cpu_min_freq_khz: Some(400_000),
            cpu_max_freq_khz: Some(5_000_000),
            has_amd_gpu_dpm: true,
            rapl_pl1_max_w: Some(45),
            rapl_pl2_max_w: Some(90),
            ..Default::default()
        };
        let custom = CustomConfig {
            governor: Some("powersave".to_string()),
            epp: Some("balance_power".to_string()),
            max_freq_pct: 75,
            turbo_enabled: false,
            gpu_mode: GpuMode::LowPower,
            rapl_pl1_w: Some(30),
            rapl_pl2_w: Some(60),
            ..Default::default()
        };
        let profiles = [
            Profile::UltraSave,
            Profile::Save,
            Profile::Balanced,
            Profile::Performance,
            Profile::Custom,
        ];
        assert_profile_parity(&caps, &custom, &profiles);

        let (save_steps, _) = build_profile_steps_impl(Profile::Save, &caps, false, &custom, false);
        assert!(save_steps
            .iter()
            .any(|s| s.subsystem == "CPU Governor" && s.target == "powersave"));
        assert!(save_steps
            .iter()
            .any(|s| s.subsystem == "CPU EPP" && s.target == "balance_power"));
        assert!(save_steps
            .iter()
            .any(|s| s.subsystem == "CPU Boost" && s.target == "off"));
        assert!(save_steps
            .iter()
            .any(|s| s.subsystem == "AMD GPU DPM" && s.target == "low"));
        let save_items = verify_profile(Profile::Save, &caps, &custom, false);
        assert!(save_items
            .iter()
            .any(|i| i.subsystem == "CPU EPP" && i.expected == "balance_power"));
        assert!(save_items
            .iter()
            .any(|i| i.subsystem == "CPU Boost" && i.expected == "disabled"));
    }

    #[test]
    fn unavailable_hardware_skips_all_profile_steps() {
        let caps = HardwareCapabilities::default();
        let custom = CustomConfig::default();
        for profile in [
            Profile::UltraSave,
            Profile::Save,
            Profile::Balanced,
            Profile::Performance,
        ] {
            let (steps, _) = build_profile_steps_impl(profile, &caps, false, &custom, false);
            assert!(steps.is_empty(), "{:?} should skip unavailable hardware", profile);
            let items = verify_profile(profile, &caps, &custom, false);
            assert!(items.is_empty(), "{:?} verify should skip unavailable hardware", profile);
        }
    }

    #[test]
    fn custom_pl2_and_igpu_overrides_build_expected_steps() {
        let mut caps = mock_intel_caps();
        caps.rapl_pl1_max_w = Some(45);
        caps.rapl_pl2_max_w = Some(90);
        let custom = CustomConfig {
            rapl_pl1_w: Some(30),
            rapl_pl2_w: Some(60),
            intel_gpu_max_mhz: Some(800),
            intel_gpu_min_mhz: Some(500),
            ..Default::default()
        };
        let (steps, _) = build_profile_steps(Profile::Custom, &caps, false, &custom);
        let pl2 = steps
            .iter()
            .find(|s| s.subsystem == "CPU Power Limit (PL2)")
            .expect("PL2 step missing");
        assert_eq!(pl2.label, "RAPL PL2 (short-term) → 60 W");
        assert!(pl2.command.contains("constraint_1_power_limit_uw"));
        assert!(pl2.command.contains("60000000"));
        let igpu = steps
            .iter()
            .find(|s| s.subsystem == "Intel GPU Freq")
            .expect("iGPU step missing");
        assert_eq!(igpu.label, "Intel iGPU max freq → 800 MHz");
        assert!(igpu.command.contains("echo 800"));
        let igpu_min = steps
            .iter()
            .find(|s| s.subsystem == "Intel GPU Min Freq")
            .expect("iGPU min step missing");
        assert_eq!(igpu_min.label, "Intel iGPU min freq → 500 MHz");
        assert!(igpu_min.command.contains("gt_min_freq_mhz"));
    }

    #[test]
    fn nvidia_step_reads_current_limit_with_awk() {
        let mut caps = mock_intel_caps();
        caps.nvidia_min_w = Some(10);
        caps.nvidia_max_w = Some(50);
        let (steps, _) = build_profile_steps(Profile::Performance, &caps, false, &CustomConfig::default());
        let nv = steps
            .iter()
            .find(|s| s.subsystem == "NVIDIA Power Limit")
            .expect("NVIDIA step missing");
        assert!(nv.command.contains("nvidia-smi -pl 50"));
        assert!(nv.command.contains("awk '{print $5}'"));
        assert!(!nv.command.contains("cut -d' ' -f5"));
    }

    #[test]
    fn custom_hwp_and_energy_efficiency_build_and_verify() {
        let mut caps = mock_intel_caps();
        caps.has_hwp_dynamic_boost = true;
        caps.has_intel_energy_efficiency = true;
        let custom = CustomConfig {
            hwp_dynamic_boost: Some(true),
            intel_energy_efficiency: Some(false),
            ..Default::default()
        };
        let (steps, _) = build_profile_steps(Profile::Custom, &caps, false, &custom);
        let hwp = steps
            .iter()
            .find(|s| s.subsystem == "HWP Dynamic Boost")
            .expect("HWP step missing");
        assert_eq!(hwp.label, "HWP dynamic boost → enabled");
        assert!(hwp.command.contains("hwp_dynamic_boost"));
        assert!(hwp.command.contains("echo 1"));
        let ee = steps
            .iter()
            .find(|s| s.subsystem == "Energy Efficiency")
            .expect("efficiency step missing");
        assert_eq!(ee.label, "Intel energy efficiency → disabled");
        assert!(ee.command.contains("energy_efficiency"));
        assert!(ee.command.contains("echo 0"));
        let items = verify_profile(Profile::Custom, &caps, &custom, false);
        let hwp_v = items
            .iter()
            .find(|i| i.subsystem == "HWP Dynamic Boost")
            .expect("HWP verify missing");
        assert_eq!(hwp_v.expected, "1");
        let ee_v = items
            .iter()
            .find(|i| i.subsystem == "Energy Efficiency")
            .expect("efficiency verify missing");
        assert_eq!(ee_v.expected, "0");
    }

    #[test]
    fn custom_verify_expects_pl2_and_igpu_overrides() {
        let mut caps = mock_intel_caps();
        caps.rapl_pl1_max_w = Some(45);
        caps.rapl_pl2_max_w = Some(90);
        let custom = CustomConfig {
            rapl_pl1_w: Some(30),
            rapl_pl2_w: Some(60),
            intel_gpu_max_mhz: Some(800),
            intel_gpu_min_mhz: Some(500),
            ..Default::default()
        };
        let items = verify_profile(Profile::Custom, &caps, &custom, false);
        let pl2 = items
            .iter()
            .find(|i| i.subsystem == "CPU Power Limit (PL2)")
            .expect("PL2 verify missing");
        assert_eq!(pl2.expected, "60 W");
        let igpu = items
            .iter()
            .find(|i| i.subsystem == "Intel GPU Freq")
            .expect("iGPU verify missing");
        assert_eq!(igpu.expected, "800 MHz");
        let igpu_min = items
            .iter()
            .find(|i| i.subsystem == "Intel GPU Min Freq")
            .expect("iGPU min verify missing");
        assert_eq!(igpu_min.expected, "500 MHz");
    }
}
