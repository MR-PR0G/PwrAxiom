use serde::{Deserialize, Serialize};
use std::fs;

use crate::backend::executor::{
    execute_privileged, execute_privileged_streaming, execute_with_sudo,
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
        self.sata_alpm = match self.sata_alpm.as_str() {
            "min_power" | "med_power_with_dipm" | "max_performance" => self.sata_alpm,
            _ => "med_power_with_dipm".to_string(),
        };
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
    Conflict {
        services: Vec<String>,
        message: String,
    },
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

fn optional_skip_patterns(subsystem: &str) -> Option<&'static [&'static str]> {
    match subsystem {
        "PCIe ASPM" => Some(&[
            "i/o error",
            "input/output error",
            "invalid argument",
            "operation not supported",
            "permission denied",
        ]),
        "NVIDIA Power Limit" => Some(&["not supported", "unsupported", "not permitted"]),
        _ => None,
    }
}

fn step_script_line(idx: usize, step: &Step) -> String {
    if let Some(patterns) = optional_skip_patterns(&step.subsystem) {
        let case_patterns = patterns
            .iter()
            .map(|p| format!("*\"{}\"*", p))
            .collect::<Vec<_>>()
            .join("|");
        format!(
            "echo \"__PWRAXIOM_START__:{idx}\"\nerr=\"$( {{ {cmd}; }} 2>&1 )\"\nrc=$?\nif [ \"$rc\" -eq 0 ]; then echo \"__PWRAXIOM_OK__:{idx}\"; else err_lc=$(printf '%s' \"$err\" | tr '[:upper:]' '[:lower:]'); case \"$err_lc\" in {patterns}) printf '__PWRAXIOM_SKIP__:%s:%s\\n' '{idx}' \"$(printf '%s' \"$err\" | tr '\\n' ' ' | cut -c1-240)\" ;; *) printf '__PWRAXIOM_ERR__:%s:%s\\n' '{idx}' \"$(printf '%s' \"$err\" | tr '\\n' ' ' | cut -c1-240)\" ; fail=1 ;; esac; fi\n",
            idx = idx,
            cmd = step.command,
            patterns = case_patterns,
        )
    } else {
        format!(
            "echo \"__PWRAXIOM_START__:{idx}\"\nerr=\"$( {{ {cmd}; }} 2>&1 )\"\nrc=$?\nif [ \"$rc\" -eq 0 ]; then echo \"__PWRAXIOM_OK__:{idx}\"; else printf '__PWRAXIOM_ERR__:%s:%s\\n' '{idx}' \"$(printf '%s' \"$err\" | tr '\\n' ' ' | cut -c1-240)\" ; fail=1; fi\n",
            idx = idx,
            cmd = step.command,
        )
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

fn conflict_unit_for(daemon: &str) -> String {
    match daemon {
        "power-profiles-daemon" => "power-profiles-daemon",
        "tuned" => "tuned",
        "tuned-ppd" => "tuned-ppd",
        "tlp" => "tlp",
        "auto-cpufreq" => "auto-cpufreq",
        "auto-cpufreq (snap)" => "snap.auto-cpufreq.daemon",
        "system76-power" => "system76-power",
        "cpupower" => "cpupower",
        "laptop-mode-tools" => "laptop-mode",
        "nvidia-powerd" => "nvidia-powerd",
        "thermald" => "thermald",
        other => other,
    }
    .to_string()
}

pub fn conflict_error_message(active: &[String]) -> String {
    let names = active.join(", ");
    let commands: Vec<String> = active
        .iter()
        .map(|d| format!("  sudo systemctl disable --now {}", conflict_unit_for(d)))
        .collect();
    format!(
        "Conflicting power management service(s) are active: {}.

Power Axiom needs exclusive control of CPU cores, governor/EPP, Turbo, RAPL, GPU and bus power settings; applying while these services run would be overwritten or only partially applied. Stop and disable them first, then retry (or press Stop & Apply in the app):
{}

If you need to keep these services, do not apply Power Axiom profiles.",
        names,
        commands.join("
")
    )
}

fn stop_service_step(daemon: &str) -> Option<Step> {
    let unit = conflict_unit_for(daemon);
    if unit.is_empty()
        || !unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | ':'))
    {
        return None;
    }
    Some(Step {
        label: format!("Stop & disable conflicting service → {}", daemon),
        subsystem: "Conflicting Service".to_string(),
        current: "active".to_string(),
        target: "stopped & disabled".to_string(),
        command: format!("systemctl disable --now {}", shell_quote(&unit)),
    })
}

fn conflict_gate(active: &[String], stop_services: &[String]) -> Result<Vec<Step>, ApplyError> {
    let remaining: Vec<String> = active
        .iter()
        .filter(|daemon| !stop_services.iter().any(|s| s == *daemon))
        .cloned()
        .collect();
    if !remaining.is_empty() {
        return Err(ApplyError::Conflict {
            message: conflict_error_message(active),
            services: active.to_vec(),
        });
    }
    let mut steps = Vec::new();
    for daemon in active {
        if !stop_services.iter().any(|s| s == daemon) {
            continue;
        }
        let step = stop_service_step(daemon).ok_or_else(|| {
            ApplyError::Failed(format!(
                "Refusing to stop service with an unsafe unit name: {}",
                daemon
            ))
        })?;
        steps.push(step);
    }
    Ok(steps)
}

impl ProfileRegistry {
    /// Generates a human-readable before/after preview of every setting
    /// that applying the profile will touch on the current hardware.
    pub fn preview(
        profile: Profile,
        hw: &HardwareManager,
        custom: &CustomConfig,
    ) -> Vec<PreviewItem> {
        let caps = caps_with_baseline_rapl(hw.probe());
        let mut items = Vec::new();
        if !caps.active_daemons.is_empty() {
            items.push(PreviewItem {
                subsystem: "Conflicting service(s)".to_string(),
                current: caps.active_daemons.join(", "),
                target: "stop/disable before applying".to_string(),
            });
        }
        let (steps, _report) = build_profile_steps(profile, &caps, false, custom);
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
        on_progress: impl FnMut(usize, usize, &str),
    ) -> Result<ApplyReport, ApplyError> {
        Self::apply_with_progress_inner(
            profile,
            hw,
            custom,
            sudo_password,
            &[],
            on_progress,
        )
    }

    pub fn apply_with_progress_stopping(
        profile: Profile,
        hw: &HardwareManager,
        custom: &CustomConfig,
        sudo_password: Option<&str>,
        stop_services: &[String],
        on_progress: impl FnMut(usize, usize, &str),
    ) -> Result<ApplyReport, ApplyError> {
        Self::apply_with_progress_inner(
            profile,
            hw,
            custom,
            sudo_password,
            stop_services,
            on_progress,
        )
    }

    fn apply_with_progress_inner(
        profile: Profile,
        hw: &HardwareManager,
        custom: &CustomConfig,
        sudo_password: Option<&str>,
        stop_services: &[String],
        mut on_progress: impl FnMut(usize, usize, &str),
    ) -> Result<ApplyReport, ApplyError> {
        let caps = caps_with_baseline_rapl(hw.probe());
        let stop_steps = match conflict_gate(&caps.active_daemons, stop_services) {
            Ok(steps) => steps,
            Err(ApplyError::Conflict { services, message }) => {
                crate::backend::error_log::record("Apply", &message);
                return Err(ApplyError::Conflict { services, message });
            }
            Err(err) => return Err(err),
        };

        let mut report = ApplyReport::default();
        on_progress(0, 1, "Saving baseline snapshot...");
        let _ = crate::backend::snapshot::ensure_saved();

        if caps.is_vm {
            report.warnings.push(
                "Virtual machine detected; hardware-level power controls may be limited."
                    .to_string(),
            );
        }

        let (profile_steps, sysfs_report) = build_profile_steps(profile, &caps, false, custom);
        report.skipped.extend(sysfs_report.skipped);
        report.warnings.extend(sysfs_report.warnings);
        let mut steps = stop_steps;
        steps.extend(profile_steps);

        let nvidia_pl_unsupported =
            crate::config::load_nvidia_pl_status().as_deref() == Some("unsupported");
        if nvidia_pl_unsupported {
            let before = steps.len();
            steps.retain(|s| s.subsystem != "NVIDIA Power Limit");
            if steps.len() < before {
                report.skipped.push(
                    "NVIDIA Power Limit — this GPU/driver does not support changing the power limit"
                        .to_string(),
                );
            }
        }

        let total = steps.len();
        if total == 0 {
            on_progress(1, 1, "Saving profile state...");
        }

        let mut script = String::from("fail=0
rm -f /var/lib/pwraxiom/reapply.json /var/lib/pwraxiom/reapply.json.partial 2>/dev/null || true
");
        for (idx, step) in steps.iter().enumerate() {
            script.push_str(&step_script_line(idx, step));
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
                return Err(ApplyError::NeedsSudoPassword(
                    "No Polkit authentication agent is running in this session. Enter your administrator password once to apply these changes."
                        .to_string(),
                ));
            }
            Err(ExecError::AuthCancelled(msg)) => {
                return Err(ApplyError::NeedsSudoPassword(msg));
            }
            Err(err) => {
                crate::backend::error_log::record(
                    "Apply",
                    &format!("Privileged apply failed: {}", err.message()),
                );
                return Err(ApplyError::Failed(err.message()));
            }
        };

        let mut ok_indices: Vec<usize> = Vec::new();
        let mut failed_reasons: std::collections::HashMap<usize, String> =
            std::collections::HashMap::new();
        let mut skipped_reasons: std::collections::HashMap<usize, String> =
            std::collections::HashMap::new();
        let mut skipped_indices: Vec<usize> = Vec::new();
        let mut failed_indices: Vec<usize> = Vec::new();
        for line in stdout.lines() {
            if let Some(id_str) = line.strip_prefix("__PWRAXIOM_OK__:") {
                if let Ok(idx) = id_str.parse::<usize>() {
                    ok_indices.push(idx);
                }
            } else if let Some(rest) = line.strip_prefix("__PWRAXIOM_SKIP__:") {
                if let Some((id_str, msg)) = rest.split_once(':') {
                    if let Ok(idx) = id_str.parse::<usize>() {
                        skipped_reasons.insert(idx, msg.trim().to_string());
                        skipped_indices.push(idx);
                    }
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
        skipped_indices.sort_unstable();
        skipped_indices.dedup();

        let mut failed_subsystems = std::collections::HashSet::new();
        let mut skipped_subsystems = std::collections::HashSet::new();
        for idx in skipped_indices {
            if let Some(step) = steps.get(idx) {
                let cleaned_reason = skipped_reasons
                    .get(&idx)
                    .map(|r| clean_shell_error(r))
                    .filter(|r| !r.is_empty());
                if step.subsystem == "PCIe ASPM" {
                    let _ = crate::config::save_aspm_status("unsupported");
                    skipped_subsystems.insert(step.subsystem.clone());
                    report.skipped.push(format!(
                        "{} — firmware/kernel rejected the policy change ({}); control marked unsupported",
                        step.label,
                        cleaned_reason.unwrap_or_else(|| "I/O error".to_string())
                    ));
                } else if step.subsystem == "NVIDIA Power Limit" {
                    let _ = crate::config::save_nvidia_pl_status("unsupported");
                    skipped_subsystems.insert(step.subsystem.clone());
                    report.skipped.push(format!(
                        "{} — this GPU/driver does not support changing the power limit; control marked unsupported",
                        step.label
                    ));
                }
            }
        }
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
                if step.subsystem == "NVIDIA Power Limit"
                    && (lowered.contains("not supported")
                        || lowered.contains("unsupported")
                        || lowered.contains("not permitted"))
                {
                    let _ = crate::config::save_nvidia_pl_status("unsupported");
                    skipped_subsystems.insert(step.subsystem.clone());
                    report.skipped.push(format!(
                        "{} — this GPU/driver does not support changing the power limit; control marked unsupported",
                        step.label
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

        for item in verify_profile(profile, &caps, custom, false) {
            if item.subsystem == "NVIDIA Power Limit"
                && (nvidia_pl_unsupported
                    || skipped_subsystems.contains(&item.subsystem)
                    || failed_subsystems.contains(&item.subsystem))
            {
                continue;
            }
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

        if !report.failed.is_empty() {
            let cleanup = "rm -f /var/lib/pwraxiom/reapply.json /var/lib/pwraxiom/reapply.json.tmp /var/lib/pwraxiom/reapply.json.partial 2>/dev/null || true";
            if let Some(pwd) = sudo_password {
                let _ = execute_with_sudo(pwd, cleanup);
            } else if crate::backend::executor::is_root() {
                let _ = execute_privileged(cleanup);
            }
            return Err(ApplyError::Failed(format!(
                "Profile was not fully applied; the saved profile was not changed.\n\n{}",
                report.summary()
            )));
        }

        Ok(report)
    }

    /// Restores the saved baseline sysfs snapshot created before the first profile change.
    pub fn restore_baseline(sudo_password: Option<&str>) -> Result<ApplyReport, ApplyError> {
        let hw = HardwareManager::new();
        let caps = hw.probe();
        if !caps.active_daemons.is_empty() {
            let msg = conflict_error_message(&caps.active_daemons);
            crate::backend::error_log::record("Restore", &msg);
            return Err(ApplyError::Failed(msg));
        }
        let baseline = match crate::backend::snapshot::load() {
            Some(b) => b,
            None => {
                let msg = "No baseline snapshot found yet. Apply a profile first to capture one.";
                crate::backend::error_log::record("Restore", msg);
                return Err(ApplyError::Failed(msg.to_string()));
            }
        };
        let mut script = crate::backend::snapshot::build_restore_script(&baseline);
        script.push_str(
            "rm -f /var/lib/pwraxiom/reapply.json /var/lib/pwraxiom/reapply.json.partial 2>/dev/null || true\n",
        );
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
            Err(ExecError::AuthCancelled(msg)) => Err(ApplyError::NeedsSudoPassword(msg)),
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

fn cpu_ids_for(caps: &HardwareCapabilities) -> Vec<usize> {
    if caps.cpu_ids.is_empty() {
        (0..caps.cpu_count).collect()
    } else {
        caps.cpu_ids.clone()
    }
}

fn target_swappiness(profile: Profile, custom: &CustomConfig) -> u8 {
    if profile == Profile::Custom { custom.swappiness } else { 60 }
}

fn target_min_freq_pct(profile: Profile, custom: &CustomConfig) -> u8 {
    if profile == Profile::Custom { custom.min_freq_pct } else { 20 }
}

fn target_epb(profile: Profile, custom: &CustomConfig) -> Option<u8> {
    if profile == Profile::Custom { custom.intel_epb } else { Some(6) }
}

fn target_hwp_dynamic_boost(profile: Profile, custom: &CustomConfig) -> Option<bool> {
    if profile == Profile::Custom { custom.hwp_dynamic_boost } else { Some(false) }
}

fn target_energy_efficiency(profile: Profile, custom: &CustomConfig) -> Option<bool> {
    if profile == Profile::Custom { custom.intel_energy_efficiency } else { Some(false) }
}

fn target_battery_limit(profile: Profile, custom: &CustomConfig) -> Option<u8> {
    if profile == Profile::Custom { custom.battery_charge_limit_pct } else { Some(100) }
}

fn target_io_scheduler(profile: Profile, custom: &CustomConfig, caps: &HardwareCapabilities) -> Option<String> {
    if profile == Profile::Custom {
        custom
            .io_scheduler
            .as_deref()
            .filter(|s| caps.available_io_schedulers.iter().any(|a| a == s))
            .map(str::to_string)
    } else {
        pick_first(&caps.available_io_schedulers, &["mq-deadline", "none"])
            .or_else(|| caps.available_io_schedulers.first().map(String::as_str))
            .map(str::to_string)
    }
}

fn caps_with_baseline_rapl(mut caps: HardwareCapabilities) -> HardwareCapabilities {
    if let Some(baseline) = crate::backend::snapshot::load() {
        if let Some(w) = baseline.rapl_pl1_w {
            caps.rapl_pl1_max_w = Some(caps.rapl_pl1_max_w.map_or(w, |m| m.max(w)));
        }
        if let Some(w) = baseline.rapl_pl2_w {
            caps.rapl_pl2_max_w = Some(caps.rapl_pl2_max_w.map_or(w, |m| m.max(w)));
        }
    }
    caps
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
    _daemon_applied: bool,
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

    // 1. CPU Core lifecycle: always managed by Power Axiom for every profile.
    // Non-capped profiles must online every core again after Custom/UltraSave.
    if caps.cpu_count > 1 && caps.has_cores_online {
        let ids = cpu_ids_for(caps);
        let online_now = count_online_cpus().unwrap_or(caps.cpu_count);
        let mut cmds = Vec::new();
        let mut checks = Vec::new();
        if target_cores == 0 || target_cores >= caps.cpu_count {
            for &id in &ids {
                if id == 0 {
                    continue;
                }
                cmds.push(format!(
                    "f=/sys/devices/system/cpu/cpu{}/online; if [ -w \"$f\" ]; then applied=1; cur=$(cat \"$f\" 2>/dev/null || echo 0); if [ \"$cur\" != \"1\" ]; then echo 1 > \"$f\" 2>/dev/null || failed=1; fi; fi",
                    id
                ));
                checks.push(format!(
                    "v=$(cat /sys/devices/system/cpu/cpu{}/online 2>/dev/null || echo 1); [ \"$v\" = \"1\" ] || ok=0",
                    id
                ));
            }
            steps.push(Step {
                label: format!("CPU cores online → all ({})", caps.cpu_count),
                subsystem: "CPU Cores".to_string(),
                current: format!("{} online / {} total", online_now, caps.cpu_count),
                target: format!("{} online", caps.cpu_count),
                command: format!(
                    "applied=0; failed=0; {}; ok=1; {}; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ] && [ \"$ok\" -eq 1 ]",
                    cmds.join("; "),
                    checks.join("; ")
                ),
            });
        } else {
            for (pos, &id) in ids.iter().enumerate() {
                if id == 0 {
                    continue;
                }
                let val = if pos < target_cores { 1 } else { 0 };
                cmds.push(format!(
                    "f=/sys/devices/system/cpu/cpu{}/online; if [ -w \"$f\" ]; then applied=1; cur=$(cat \"$f\" 2>/dev/null || echo 0); if [ \"$cur\" != \"{val}\" ]; then echo {val} > \"$f\" 2>/dev/null || failed=1; fi; fi",
                    id,
                    val = val
                ));
                checks.push(format!(
                    "v=$(cat /sys/devices/system/cpu/cpu{}/online 2>/dev/null || echo 1); [ \"$v\" = \"{val}\" ] || ok=0",
                    id,
                    val = val
                ));
            }
            steps.push(Step {
                label: format!("CPU cores online → {}/{}", target_cores, caps.cpu_count),
                subsystem: "CPU Cores (Custom)".to_string(),
                current: format!("{} online / {} total", online_now, caps.cpu_count),
                target: format!("{} online", target_cores),
                command: format!(
                    "applied=0; failed=0; {}; ok=1; {}; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ] && [ \"$ok\" -eq 1 ]",
                    cmds.join("; "),
                    checks.join("; ")
                ),
            });
        }
    }

    // 2. CPU Scaling Governor & EPP (always managed by Power Axiom).
    {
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
                    "applied=0; failed=0; for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do [ -w \"$f\" ] || continue; cpu_dir=$(dirname \"$(dirname \"$f\")\"); online=\"$cpu_dir/online\"; if [ -r \"$online\" ] && [ \"$(cat \"$online\" 2>/dev/null)\" != \"1\" ]; then continue; fi; if echo {} > \"$f\" 2>/dev/null; then applied=1; else failed=1; fi; done; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ]",
                    gov
                ),
            });
        }

        let skip_epp_for_intel_perf = caps.has_intel_pstate && profile == Profile::Performance;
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
                        "applied=0; failed=0; for f in /sys/devices/system/cpu/cpu*/cpufreq/energy_performance_preference; do [ -w \"$f\" ] || continue; cpu_dir=$(dirname \"$(dirname \"$f\")\"); online=\"$cpu_dir/online\"; if [ -r \"$online\" ] && [ \"$(cat \"$online\" 2>/dev/null)\" != \"1\" ]; then continue; fi; if echo {} > \"$f\" 2>/dev/null; then applied=1; else failed=1; fi; done; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ]",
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
            let min_target = if profile == Profile::Custom {
                custom
                    .intel_gpu_min_mhz
                    .map(|mhz| mhz.clamp(min_mhz, max_mhz))
                    .unwrap_or(min_mhz)
                    .min(target_mhz)
            } else {
                min_mhz
            };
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
    if caps.has_nvidia_runtime_pm {
        let target_auto = if profile == Profile::Custom {
            custom.nvidia_autosuspend
        } else {
            Some(false)
        };
        if let (Some(path), Some(auto)) = (
            crate::backend::hardware::nvidia_power_control_path(),
            target_auto,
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

    // 10. USB autosuspend (never touches HID keyboards/mice); explicitly
    // restores all devices to on for profiles that disable autosuspend.
    if caps.has_usb_buses {
        if target_usb {
            steps.push(Step {
                label: "USB autosuspend → auto (HID excluded)".to_string(),
                subsystem: "USB Power".to_string(),
                current: "default".to_string(),
                target: "auto (no HID)".to_string(),
                command: "applied=0; failed=0; for d in /sys/bus/usb/devices/*; do [ -f \"$d/power/control\" ] || continue; is_hid=0; if [ -r \"$d/bInterfaceClass\" ] && [ \"$(cat \"$d/bInterfaceClass\" 2>/dev/null)\" = \"03\" ]; then is_hid=1; else for icls in \"$d\"/*/bInterfaceClass; do [ -r \"$icls\" ] || continue; if [ \"$(cat \"$icls\" 2>/dev/null)\" = \"03\" ]; then is_hid=1; break; fi; done; fi; [ \"$is_hid\" -eq 1 ] && continue; if echo auto > \"$d/power/control\" 2>/dev/null; then applied=1; else failed=1; fi; done; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ]".to_string(),
            });
        } else {
            steps.push(Step {
                label: "USB autosuspend → off (all devices on)".to_string(),
                subsystem: "USB Power".to_string(),
                current: "auto".to_string(),
                target: "on".to_string(),
                command: "applied=0; failed=0; for d in /sys/bus/usb/devices/*; do [ -f \"$d/power/control\" ] || continue; if echo on > \"$d/power/control\" 2>/dev/null; then applied=1; else failed=1; fi; done; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ]".to_string(),
            });
        }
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

    // 14. All-profile completeness: reset/apply VM, CPU floor, battery, EPB,
    // HWP/EE, I/O scheduler. This prevents Custom-only settings from leaking
    // into Performance/Balanced/Save/UltraSave.
    if caps.has_swappiness {
        let sw = target_swappiness(profile, &custom);
        steps.push(Step {
            label: format!("VM swappiness → {}", sw),
            subsystem: "VM Swappiness".to_string(),
            current: read_sys("/proc/sys/vm/swappiness"),
            target: sw.to_string(),
            command: format!("echo {} > /proc/sys/vm/swappiness", sw),
        });
    }
    if caps.has_max_perf_pct {
        if let Some(min_path) = crate::backend::hardware::min_perf_pct_path() {
            let min_pct = target_min_freq_pct(profile, &custom);
            steps.push(Step {
                label: format!("CPU min perf floor → {}%", min_pct),
                subsystem: "CPU Min Freq".to_string(),
                current: format!("{}%", read_sys(min_path)),
                target: format!("{}%", min_pct),
                command: format!("echo {} > {}", min_pct, min_path),
            });
        }
    }
    if caps.has_charge_limit {
        if let Some(limit) = target_battery_limit(profile, &custom) {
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
        if let Some(epb) = target_epb(profile, &custom) {
            let cur = read_sys("/sys/devices/system/cpu/cpu0/power/energy_perf_bias");
            let cur = if cur.is_empty() {
                read_sys("/sys/devices/system/cpu/cpu0/cpufreq/energy_perf_bias")
            } else {
                cur
            };
            steps.push(Step {
                label: format!("Intel EPB → {}", epb),
                subsystem: "Intel EPB".to_string(),
                current: cur,
                target: epb.to_string(),
                command: format!(
                    "applied=0; failed=0; for f in /sys/devices/system/cpu/cpu*/power/energy_perf_bias /sys/devices/system/cpu/cpu*/cpufreq/energy_perf_bias; do [ -w \"$f\" ] || continue; if echo {} > \"$f\" 2>/dev/null; then applied=1; else failed=1; fi; done; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ]",
                    epb
                ),
            });
        }
    }
    if caps.has_hwp_dynamic_boost {
        if let (Some(path), Some(on)) = (
            crate::backend::hardware::intel_pstate_toggle_path("hwp_dynamic_boost"),
            target_hwp_dynamic_boost(profile, &custom),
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
            target_energy_efficiency(profile, &custom),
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
    if let Some(sched) = target_io_scheduler(profile, &custom, caps) {
        steps.push(Step {
            label: format!("I/O scheduler → {}", sched),
            subsystem: "I/O Scheduler".to_string(),
            current: "auto".to_string(),
            target: sched.clone(),
            command: format!(
                "applied=0; failed=0; for f in /sys/block/sd*/queue/scheduler /sys/block/nvme*/queue/scheduler /sys/block/vd*/queue/scheduler; do [ -w \"$f\" ] || continue; if echo {} > \"$f\" 2>/dev/null; then applied=1; else failed=1; fi; done; [ \"$applied\" -eq 1 ] && [ \"$failed\" -eq 0 ]",
                sched
            ),
        });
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
    let text = crate::backend::executor::execute_command(iw, &["dev"]).ok()?;
    let iface = text.lines().find_map(|line| {
        line.trim()
            .strip_prefix("Interface ")
            .map(|s| s.trim().to_string())
    })?;
    let text = crate::backend::executor::execute_command(iw, &["dev", &iface, "get", "power_save"])
        .ok()?;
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
    _daemon_applied: bool,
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

    if caps.cpu_count > 1 && caps.has_cores_online {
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

    {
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

        let skip_epp_for_intel_perf = caps.has_intel_pstate && profile == Profile::Performance;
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
            let min_target = if profile == Profile::Custom {
                custom
                    .intel_gpu_min_mhz
                    .map(|mhz| mhz.clamp(min_mhz, max_mhz))
                    .unwrap_or(min_mhz)
                    .min(target_mhz)
            } else {
                min_mhz
            };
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
    if caps.has_nvidia_runtime_pm {
        let target_auto = if profile == Profile::Custom {
            custom.nvidia_autosuspend
        } else {
            Some(false)
        };
        if let (Some(path), Some(auto)) = (
            crate::backend::hardware::nvidia_power_control_path(),
            target_auto,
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

    if caps.has_usb_buses {
        let auto_count = count_usb_autosuspend();
        let item = if target_usb {
            if auto_count > 0 {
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
            }
        } else if auto_count == 0 {
            VerifyItem {
                subsystem: "USB Power".to_string(),
                expected: "on".to_string(),
                actual: "all devices awake".to_string(),
                status: VerifyStatus::Ok,
            }
        } else {
            VerifyItem {
                subsystem: "USB Power".to_string(),
                expected: "on".to_string(),
                actual: format!("{} device(s) auto", auto_count),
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

    if caps.has_swappiness {
        let actual = read_trim("/proc/sys/vm/swappiness").and_then(|v| v.parse::<u64>().ok());
        items.push(cmp_u64(
            "VM Swappiness",
            target_swappiness(profile, &custom) as u64,
            actual,
            "",
        ));
    }
    if caps.has_max_perf_pct {
        if let Some(path) = crate::backend::hardware::min_perf_pct_path() {
            let actual = read_trim(path).and_then(|v| v.parse::<u64>().ok());
            items.push(cmp_u64(
                "CPU Min Freq",
                target_min_freq_pct(profile, &custom) as u64,
                actual,
                "%",
            ));
        }
    }
    if caps.has_charge_limit {
        if let Some(limit) = target_battery_limit(profile, &custom) {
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
        if let Some(epb) = target_epb(profile, &custom) {
            let actual = read_trim("/sys/devices/system/cpu/cpu0/power/energy_perf_bias")
                .or_else(|| read_trim("/sys/devices/system/cpu/cpu0/cpufreq/energy_perf_bias"))
                .and_then(|v| v.parse::<u64>().ok());
            items.push(cmp_u64("Intel EPB", epb as u64, actual, ""));
        }
    }
    if caps.has_hwp_dynamic_boost {
        if let Some(on) = target_hwp_dynamic_boost(profile, &custom) {
            let actual = crate::backend::hardware::intel_pstate_toggle_path("hwp_dynamic_boost")
                .and_then(|p| read_trim(&p))
                .and_then(|v| v.parse::<u64>().ok());
            items.push(cmp_u64("HWP Dynamic Boost", u64::from(on), actual, ""));
        }
    }
    if caps.has_intel_energy_efficiency {
        if let Some(on) = target_energy_efficiency(profile, &custom) {
            let actual = crate::backend::hardware::intel_pstate_toggle_path("energy_efficiency")
                .and_then(|p| read_trim(&p))
                .and_then(|v| v.parse::<u64>().ok());
            items.push(cmp_u64("Energy Efficiency", u64::from(on), actual, ""));
        }
    }
    if let Some(sched) = target_io_scheduler(profile, &custom, caps) {
        items.push(cmp_text(
            "I/O Scheduler",
            &sched,
            read_first_io_scheduler(),
        ));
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
    fn conflict_message_lists_exact_stop_commands() {
        let msg = conflict_error_message(&[
            "power-profiles-daemon".to_string(),
            "tlp".to_string(),
        ]);
        assert!(msg.contains("power-profiles-daemon"));
        assert!(msg.contains("tlp"));
        assert!(msg.contains("sudo systemctl disable --now power-profiles-daemon"));
        assert!(msg.contains("sudo systemctl disable --now tlp"));
    }

    #[test]
    fn conflict_gate_builds_stop_steps_or_returns_remaining_conflict() {
        let active = vec![
            "power-profiles-daemon".to_string(),
            "auto-cpufreq (snap)".to_string(),
        ];
        let err = conflict_gate(&active, &[]).expect_err("active daemons must block");
        match err {
            ApplyError::Conflict { services, message } => {
                assert_eq!(services, active);
                assert!(message.contains("power-profiles-daemon"));
            }
            other => panic!("unexpected error: {:?}", other),
        }

        let err = conflict_gate(&active, &["power-profiles-daemon".to_string()])
            .expect_err("remaining daemon must block");
        match err {
            ApplyError::Conflict { services, message } => {
                assert_eq!(services, active);
                assert!(message.contains("auto-cpufreq (snap)"));
            }
            other => panic!("unexpected error: {:?}", other),
        }

        let steps = conflict_gate(&active, &active).expect("all conflicts can be stopped");
        assert_eq!(steps.len(), 2);
        assert!(steps[0].command.contains("systemctl disable --now 'power-profiles-daemon'"));
        assert!(steps[1].command.contains("systemctl disable --now 'snap.auto-cpufreq.daemon'"));
        assert!(steps.iter().all(|s| s.subsystem == "Conflicting Service"));
    }

    #[test]
    fn performance_restores_all_cores_even_with_legacy_daemon_flag() {
        let caps = mock_intel_caps();
        let (steps, _) = build_profile_steps_impl(
            Profile::Performance,
            &caps,
            true,
            &CustomConfig::default(),
            false,
        );
        let core = steps
            .iter()
            .find(|s| s.subsystem == "CPU Cores")
            .expect("Performance must include CPU core restore");
        assert_eq!(core.label, "CPU cores online → all (12)");
        assert!(core.command.contains("cpu1/online"));
        assert!(core.command.contains("echo 1"));
        let items = verify_profile(Profile::Performance, &caps, &CustomConfig::default(), true);
        assert!(items.iter().any(|i| i.subsystem == "CPU Cores" && i.expected == "12 online"));
    }

    #[test]
    fn custom_core_cap_then_performance_online_all_builds_both_steps() {
        let caps = mock_intel_caps();
        let custom = CustomConfig {
            max_online_cores: 6,
            ..Default::default()
        };
        let (custom_steps, _) = build_profile_steps(Profile::Custom, &caps, false, &custom);
        let cap = custom_steps
            .iter()
            .find(|s| s.subsystem == "CPU Cores (Custom)")
            .expect("Custom core cap missing");
        assert!(cap.command.contains("cpu6/online"));
        assert!(cap.command.contains("echo 0"));
        let (perf_steps, _) = build_profile_steps_impl(Profile::Performance, &caps, true, &custom, false);
        assert!(perf_steps.iter().any(|s| s.label == "CPU cores online → all (12)"));
    }

    #[test]
    fn non_custom_profiles_reset_custom_only_settings() {
        let mut caps = full_mock_caps();
        caps.has_charge_limit = true;
        caps.charge_limit_conservation = false;
        let custom = CustomConfig {
            max_freq_pct: 70,
            min_freq_pct: 40,
            swappiness: 10,
            usb_autosuspend: true,
            battery_charge_limit_pct: Some(80),
            intel_epb: Some(0),
            hwp_dynamic_boost: Some(true),
            intel_energy_efficiency: Some(true),
            io_scheduler: Some("mq-deadline".to_string()),
            ..Default::default()
        };
        let (steps, _) = build_profile_steps_impl(Profile::Performance, &caps, false, &custom, false);
        let has = |sub: &str, target: &str| {
            steps
                .iter()
                .any(|s| s.subsystem == sub && (s.target == target || s.label.contains(target)))
        };
        assert!(has("VM Swappiness", "60"), "swappiness must reset");
        assert!(has("CPU Min Freq", "20%"), "min perf floor must reset");
        assert!(has("Intel EPB", "6"), "EPB must reset");
        assert!(steps.iter().any(|s| s.subsystem == "HWP Dynamic Boost" && s.target == "0"));
        assert!(steps.iter().any(|s| s.subsystem == "Energy Efficiency" && s.target == "0"));
        assert!(steps.iter().any(|s| s.subsystem == "USB Power" && s.target == "on"));
        assert!(steps.iter().any(|s| s.subsystem == "Battery Charge Limit" && s.target == "100%"));
        assert!(steps.iter().any(|s| s.subsystem == "I/O Scheduler"));
        let items = verify_profile(Profile::Performance, &caps, &custom, false);
        assert!(items.iter().any(|i| i.subsystem == "VM Swappiness" && i.expected == "60"));
        assert!(items.iter().any(|i| i.subsystem == "Intel EPB" && i.expected == "6"));
        assert!(items.iter().any(|i| i.subsystem == "USB Power" && i.expected == "on"));
    }

    #[test]
    fn custom_epp_is_not_skipped_when_governor_is_performance() {
        let caps = mock_intel_caps();
        let custom = CustomConfig {
            governor: Some("performance".to_string()),
            epp: Some("power".to_string()),
            ..Default::default()
        };
        let (steps, _) = build_profile_steps(Profile::Custom, &caps, false, &custom);
        assert!(steps
            .iter()
            .any(|s| s.subsystem == "CPU EPP" && s.target == "power"));
    }

    #[test]
    fn sata_alpm_is_validated_before_privileged_shell_use() {
        let cfg = CustomConfig {
            sata_alpm: "min_power; touch /tmp/pwn".to_string(),
            ..Default::default()
        }
        .clamped(12);
        assert_eq!(cfg.sata_alpm, "med_power_with_dipm");
    }

    #[test]
    fn optional_skip_patterns_cover_only_aspm_and_nvidia() {
        let aspm = optional_skip_patterns("PCIe ASPM").expect("ASPM patterns");
        assert!(aspm.contains(&"i/o error"));
        assert!(aspm.contains(&"permission denied"));
        let nv = optional_skip_patterns("NVIDIA Power Limit").expect("NVIDIA patterns");
        assert!(nv.contains(&"not supported"));
        assert!(nv.contains(&"not permitted"));
        assert!(optional_skip_patterns("CPU Governor").is_none());
        assert!(optional_skip_patterns("USB Power").is_none());
    }

    #[test]
    fn apply_step_wrappers_emit_skip_without_failing_script() {
        let step = Step {
            label: "PCIe ASPM".to_string(),
            subsystem: "PCIe ASPM".to_string(),
            current: "x".to_string(),
            target: "y".to_string(),
            command: "echo 'i/o error' >&2; exit 1".to_string(),
        };
        let line = step_script_line(0, &step);
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("fail=0; {}\necho \"fail=$fail\"", line)])
            .output()
            .expect("run shell");
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("__PWRAXIOM_SKIP__:0:i/o error"), "{stdout}");
        assert!(stdout.contains("fail=0"), "{stdout}");

        let normal = Step {
            label: "CPU Governor".to_string(),
            subsystem: "CPU Governor".to_string(),
            current: "x".to_string(),
            target: "y".to_string(),
            command: "echo hard failure >&2; exit 1".to_string(),
        };
        let line = step_script_line(1, &normal);
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("fail=0; {}\necho \"fail=$fail\"", line)])
            .output()
            .expect("run shell");
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("__PWRAXIOM_ERR__:1:hard failure"), "{stdout}");
        assert!(stdout.contains("fail=1"), "{stdout}");
    }

    #[test]
    fn generated_step_commands_are_shell_syntax_valid() {
        let caps = full_mock_caps();
        let custom = CustomConfig {
            governor: Some("powersave".to_string()),
            epp: Some("power".to_string()),
            max_freq_pct: 70,
            min_freq_pct: 20,
            max_online_cores: 6,
            swappiness: 30,
            ..Default::default()
        };
        for profile in [
            Profile::Custom,
            Profile::Balanced,
            Profile::Performance,
            Profile::Save,
            Profile::UltraSave,
        ] {
            let (steps, _) = build_profile_steps_impl(profile, &caps, false, &custom, false);
            for step in steps {
                let out = std::process::Command::new("sh")
                    .args(["-n", "-c", &step.command])
                    .output()
                    .expect("run sh -n");
                assert!(
                    out.status.success(),
                    "invalid shell for {:?} / {}: {} ({})",
                    profile,
                    step.label,
                    step.command,
                    String::from_utf8_lossy(&out.stderr)
                );
                let wrapper = step_script_line(0, &step);
                let out = std::process::Command::new("sh")
                    .args(["-n", "-c", &wrapper])
                    .output()
                    .expect("run sh -n wrapper");
                assert!(
                    out.status.success(),
                    "invalid wrapper for {:?} / {}: {}",
                    profile,
                    step.label,
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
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
