use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::backend::{CustomConfig, Profile};

const APP_DIR_NAME: &str = "pwraxiom";
const THEME_FILE: &str = "theme";
const THEME_MODE_FILE: &str = "theme_mode";
const PROFILE_FILE: &str = "profile";
const CUSTOM_FILE: &str = "custom.json";
const PRESETS_FILE: &str = "presets.json";
const AUTOMATION_FILE: &str = "automation.json";
pub const DEFAULT_THEME_COLOR: &str = "#0a84ff";

fn default_notifications_enabled() -> bool {
    true
}

fn default_guardian_cpu_pct() -> u8 {
    85
}

fn default_guardian_ram_pct() -> u8 {
    30
}

fn default_guardian_gpu_pct() -> u8 {
    80
}

fn default_guardian_temp_c() -> u8 {
    90
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationConfig {
    pub auto_battery_enabled: bool,
    pub battery_threshold_pct: u8,
    pub ac_profile: String,
    pub battery_profile: String,
    pub low_battery_profile: String,
    pub per_app_enabled: bool,
    pub per_app_list: String,
    #[serde(default = "default_notifications_enabled")]
    pub notifications_enabled: bool,
    #[serde(default = "default_guardian_cpu_pct")]
    pub guardian_cpu_pct: u8,
    #[serde(default = "default_guardian_ram_pct")]
    pub guardian_ram_pct: u8,
    #[serde(default = "default_guardian_gpu_pct")]
    pub guardian_gpu_pct: u8,
    #[serde(default = "default_guardian_temp_c")]
    pub guardian_temp_c: u8,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            auto_battery_enabled: false,
            battery_threshold_pct: 25,
            ac_profile: "balanced".to_string(),
            battery_profile: "power-saver".to_string(),
            low_battery_profile: "power-saver".to_string(),
            per_app_enabled: false,
            per_app_list: "steam,blender,obs,lutris,ffmpeg".to_string(),
            notifications_enabled: true,
            guardian_cpu_pct: default_guardian_cpu_pct(),
            guardian_ram_pct: default_guardian_ram_pct(),
            guardian_gpu_pct: default_guardian_gpu_pct(),
            guardian_temp_c: default_guardian_temp_c(),
        }
    }
}

pub fn load_automation() -> AutomationConfig {
    load_automation_detailed().0
}

/// Loads automation config, returning a human-readable parse error when the
/// file exists but is malformed (callers fall back to defaults).
pub fn load_automation_detailed() -> (AutomationConfig, Option<String>) {
    let path = config_dir().join(AUTOMATION_FILE);
    match fs::read_to_string(&path) {
        Ok(content) => match serde_json::from_str::<AutomationConfig>(&content) {
            Ok(cfg) => (cfg, None),
            Err(err) => (
                AutomationConfig::default(),
                Some(format!("Invalid automation.json ({}): {}", path.display(), err)),
            ),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            (AutomationConfig::default(), None)
        }
        Err(err) => (
            AutomationConfig::default(),
            Some(format!("Could not read automation.json ({}): {}", path.display(), err)),
        ),
    }
}

pub fn msr_status_path() -> PathBuf {
    config_dir().join("msr_status")
}

fn system_state_dir() -> PathBuf {
    PathBuf::from("/var/lib/pwraxiom")
}

pub fn system_msr_status_path() -> PathBuf {
    system_state_dir().join("msr_status")
}

fn load_cached_status(file: &str) -> Option<String> {
    // The root-owned system cache is authoritative when present; fall back to
    // the user's cache for statuses recorded by non-root applies/probes.
    let mut content = fs::read_to_string(system_state_dir().join(file)).ok();
    if content
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        content = fs::read_to_string(config_dir().join(file)).ok();
    }
    let content = content?;
    let trimmed = content.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn save_cached_status(file: &str, status: &str) -> std::io::Result<()> {
    let trimmed = status.trim();
    let res = fs::write(config_dir().join(file), trimmed);
    if crate::backend::executor::is_root() {
        let _ = fs::create_dir_all(system_state_dir());
        let _ = fs::write(system_state_dir().join(file), trimmed);
    }
    res
}

/// System-wide copy of the last applied profile/custom settings so the
/// root-owned boot/suspend reapply service works regardless of which user
/// applied the profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReapplyState {
    pub profile: Profile,
    pub custom: CustomConfig,
}

pub fn reapply_state_path() -> PathBuf {
    system_state_dir().join("reapply.json")
}

pub fn load_system_reapply_state() -> Option<ReapplyState> {
    let content = fs::read_to_string(reapply_state_path()).ok()?;
    serde_json::from_str::<ReapplyState>(&content).ok()
}

/// Cached result of the Intel MSR/OC-mailbox probe: "available", "locked" or "unsupported".
/// Checks the user's config first, then the system-wide cache written by root.
pub fn load_msr_status() -> Option<String> {
    load_cached_status("msr_status")
}

pub fn save_msr_status(status: &str) -> std::io::Result<()> {
    save_cached_status("msr_status", status)
}

/// Cached result of the PCIe ASPM runtime write probe: "available" or "unsupported".
pub fn load_aspm_status() -> Option<String> {
    load_cached_status("aspm_status")
}

pub fn save_aspm_status(status: &str) -> std::io::Result<()> {
    save_cached_status("aspm_status", status)
}

/// Cached result of the NVIDIA power-limit write probe: "unsupported" when
/// the driver reports that changing the limit is not supported.
pub fn load_nvidia_pl_status() -> Option<String> {
    load_cached_status("nvidia_pl_status")
}

pub fn save_nvidia_pl_status(status: &str) -> std::io::Result<()> {
    save_cached_status("nvidia_pl_status", status)
}

pub fn save_automation(cfg: &AutomationConfig) {
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(config_dir().join(AUTOMATION_FILE), json);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPreset {
    pub name: String,
    pub config: CustomConfig,
}

/// Returns the XDG-compliant configuration directory for Power Axiom,
/// falling back to `~/.config/pwraxiom` or the system temp directory.
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .unwrap_or_else(std::env::temp_dir);

    let dir = base.join(APP_DIR_NAME);
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn theme_config_path() -> PathBuf {
    config_dir().join(THEME_FILE)
}

pub fn profile_config_path() -> PathBuf {
    config_dir().join(PROFILE_FILE)
}

pub fn save_theme(color: &str) {
    let trimmed = color.trim();
    if is_valid_hex_color(trimmed) {
        let _ = fs::write(theme_config_path(), trimmed);
    }
}

pub fn load_theme() -> String {
    if let Ok(content) = fs::read_to_string(theme_config_path()) {
        let trimmed = content.trim();
        if is_valid_hex_color(trimmed) {
            let migration_marker = config_dir().join("theme_v2");
            if trimmed.eq_ignore_ascii_case("#ffaa00") && !migration_marker.exists() {
                let _ = fs::write(migration_marker, "1");
                save_theme(DEFAULT_THEME_COLOR);
                return DEFAULT_THEME_COLOR.to_string();
            }
            return trimmed.to_string();
        }
    }
    DEFAULT_THEME_COLOR.to_string()
}

pub fn save_theme_mode(mode: &str) {
    let m = if mode == "light" { "light" } else { "dark" };
    let _ = fs::write(config_dir().join(THEME_MODE_FILE), m);
}

pub fn load_theme_mode() -> String {
    if let Ok(content) = fs::read_to_string(config_dir().join(THEME_MODE_FILE)) {
        if content.trim() == "light" {
            return "light".to_string();
        }
    }
    "dark".to_string()
}

pub fn save_profile(profile: Profile) {
    let label = match profile {
        Profile::Custom => "Custom",
        Profile::Balanced => "Balanced",
        Profile::Performance => "Performance",
        Profile::Save => "Save",
        Profile::UltraSave => "UltraSave",
    };
    let _ = fs::write(profile_config_path(), label);
}

pub fn load_profile() -> Profile {
    if let Ok(content) = fs::read_to_string(profile_config_path()) {
        match content.trim() {
            "Custom" => Profile::Custom,
            "Performance" => Profile::Performance,
            "UltraSave" => Profile::UltraSave,
            "Save" => Profile::Save,
            _ => Profile::Balanced,
        }
    } else {
        Profile::Balanced
    }
}

pub fn save_custom_config(cfg: &CustomConfig) {
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(config_dir().join(CUSTOM_FILE), json);
    }
}

pub fn load_custom_config() -> CustomConfig {
    if let Ok(content) = fs::read_to_string(config_dir().join(CUSTOM_FILE)) {
        if let Ok(cfg) = serde_json::from_str::<CustomConfig>(&content) {
            return cfg;
        }
    }
    CustomConfig::default()
}

pub fn default_presets() -> Vec<SavedPreset> {
    use crate::backend::GpuMode;
    vec![
        SavedPreset {
            name: "Silent Coding".to_string(),
            config: CustomConfig {
                governor: Some("powersave".to_string()),
                epp: Some("balance_power".to_string()),
                max_freq_pct: 70,
                min_freq_pct: 15,
                turbo_enabled: false,
                max_online_cores: 0,
                undervolt_mv: 0,
                gpu_mode: GpuMode::LowPower,
                aspm_policy: Some("powersave".to_string()),
                sata_alpm: "min_power".to_string(),
                usb_autosuspend: false,
                audio_power_save: true,
                wifi_power_save: true,
                dirty_writeback_cs: 3000,
                nmi_watchdog: true,
                swappiness: 40,
                rapl_pl1_w: None,
                rapl_pl2_w: None,
                intel_gpu_max_mhz: None,
                intel_gpu_min_mhz: None,
                nvidia_autosuspend: None,
                nvidia_pl_w: None,
                battery_charge_limit_pct: None,
                intel_epb: Some(10),
                io_scheduler: None,
                hwp_dynamic_boost: Some(false),
                intel_energy_efficiency: Some(true),
            },
        },
        SavedPreset {
            name: "Gaming".to_string(),
            config: CustomConfig {
                governor: Some("performance".to_string()),
                epp: Some("performance".to_string()),
                max_freq_pct: 100,
                min_freq_pct: 40,
                turbo_enabled: true,
                max_online_cores: 0,
                undervolt_mv: 0,
                gpu_mode: GpuMode::HighPerformance,
                aspm_policy: Some("performance".to_string()),
                sata_alpm: "max_performance".to_string(),
                usb_autosuspend: false,
                audio_power_save: false,
                wifi_power_save: false,
                dirty_writeback_cs: 500,
                nmi_watchdog: true,
                swappiness: 10,
                rapl_pl1_w: None,
                rapl_pl2_w: None,
                intel_gpu_max_mhz: None,
                intel_gpu_min_mhz: None,
                nvidia_autosuspend: None,
                nvidia_pl_w: None,
                battery_charge_limit_pct: None,
                intel_epb: Some(0),
                io_scheduler: None,
                hwp_dynamic_boost: Some(true),
                intel_energy_efficiency: Some(false),
            },
        },
        SavedPreset {
            name: "Long Travel".to_string(),
            config: CustomConfig {
                governor: Some("powersave".to_string()),
                epp: Some("power".to_string()),
                max_freq_pct: 50,
                min_freq_pct: 10,
                turbo_enabled: false,
                max_online_cores: 0,
                undervolt_mv: 0,
                gpu_mode: GpuMode::LowPower,
                aspm_policy: Some("powersupersave".to_string()),
                sata_alpm: "min_power".to_string(),
                usb_autosuspend: true,
                audio_power_save: true,
                wifi_power_save: true,
                dirty_writeback_cs: 6000,
                nmi_watchdog: false,
                swappiness: 70,
                rapl_pl1_w: None,
                rapl_pl2_w: None,
                intel_gpu_max_mhz: None,
                intel_gpu_min_mhz: None,
                nvidia_autosuspend: None,
                nvidia_pl_w: None,
                battery_charge_limit_pct: Some(80),
                intel_epb: Some(15),
                io_scheduler: None,
                hwp_dynamic_boost: Some(false),
                intel_energy_efficiency: Some(true),
            },
        },
    ]
}

fn merge_builtin_presets(
    mut existing: Vec<SavedPreset>,
    defaults: Vec<SavedPreset>,
) -> (Vec<SavedPreset>, bool) {
    let has_any_builtin = existing.iter().any(|p| {
        defaults
            .iter()
            .any(|d| d.name.eq_ignore_ascii_case(&p.name))
    });
    if has_any_builtin {
        return (existing, false);
    }
    let mut changed = false;
    for preset in defaults {
        if !existing
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&preset.name))
        {
            existing.push(preset);
            changed = true;
        }
    }
    (existing, changed)
}

pub fn load_presets() -> Vec<SavedPreset> {
    let path = config_dir().join(PRESETS_FILE);
    let defaults = default_presets();
    if let Ok(content) = fs::read_to_string(&path) {
        if let Ok(list) = serde_json::from_str::<Vec<SavedPreset>>(&content) {
            let (merged, changed) = merge_builtin_presets(list, defaults);
            if changed {
                save_presets(&merged);
            }
            return merged;
        }
    }
    save_presets(&defaults);
    defaults
}

pub fn save_presets(presets: &[SavedPreset]) {
    if let Ok(json) = serde_json::to_string_pretty(presets) {
        let _ = fs::write(config_dir().join(PRESETS_FILE), json);
    }
}

pub fn upsert_preset(name: &str, config: CustomConfig) -> Vec<SavedPreset> {
    let clean = name.trim();
    let mut presets = load_presets();
    if clean.is_empty() {
        return presets;
    }
    if let Some(existing) = presets.iter_mut().find(|p| p.name.eq_ignore_ascii_case(clean)) {
        existing.name = clean.to_string();
        existing.config = config;
    } else {
        presets.push(SavedPreset {
            name: clean.to_string(),
            config,
        });
    }
    save_presets(&presets);
    presets
}

pub fn delete_preset(name: &str) -> Vec<SavedPreset> {
    let clean = name.trim();
    let mut presets = load_presets();
    presets.retain(|p| !p.name.eq_ignore_ascii_case(clean));
    save_presets(&presets);
    presets
}

pub fn parse_hex_rgb(color: &str) -> (u8, u8, u8) {
    let clean = color.trim().trim_start_matches('#');
    if clean.len() == 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(0);
        let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(229);
        let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(255);
        return (r, g, b);
    }
    (0, 229, 255)
}

pub fn is_valid_hex_color(color: &str) -> bool {
    let clean = color.trim();
    clean.len() == 7
        && clean.starts_with('#')
        && clean[1..].chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_hex_colors() {
        assert!(is_valid_hex_color("#00e5ff"));
        assert!(is_valid_hex_color("#FFFFFF"));
        assert!(!is_valid_hex_color("00e5ff"));
        assert!(!is_valid_hex_color("#123"));
        assert!(!is_valid_hex_color("#zzzzzz"));
    }

    #[test]
    fn parses_hex_rgb() {
        assert_eq!(parse_hex_rgb("#00e5ff"), (0, 229, 255));
        assert_eq!(parse_hex_rgb("#ff3366"), (255, 51, 102));
        assert_eq!(parse_hex_rgb("invalid"), (0, 229, 255));
    }

    #[test]
    fn automation_config_backfills_guardian_thresholds() {
        let legacy = r#"{
            "auto_battery_enabled": false,
            "battery_threshold_pct": 25,
            "ac_profile": "balanced",
            "battery_profile": "power-saver",
            "low_battery_profile": "power-saver",
            "per_app_enabled": false,
            "per_app_list": "steam"
        }"#;
        let cfg: AutomationConfig = serde_json::from_str(legacy).expect("legacy config parses");
        assert!(cfg.notifications_enabled);
        assert_eq!(cfg.guardian_cpu_pct, 85);
        assert_eq!(cfg.guardian_ram_pct, 30);
        assert_eq!(cfg.guardian_gpu_pct, 80);
        assert_eq!(cfg.guardian_temp_c, 90);
    }

    #[test]
    fn automation_config_roundtrips_guardian_thresholds() {
        let mut cfg = AutomationConfig::default();
        cfg.guardian_cpu_pct = 70;
        cfg.guardian_ram_pct = 45;
        cfg.guardian_gpu_pct = 65;
        cfg.guardian_temp_c = 82;
        let json = serde_json::to_string(&cfg).expect("serialize");
        let parsed: AutomationConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.guardian_cpu_pct, 70);
        assert_eq!(parsed.guardian_ram_pct, 45);
        assert_eq!(parsed.guardian_gpu_pct, 65);
        assert_eq!(parsed.guardian_temp_c, 82);
    }

    #[test]
    fn builtin_presets_cover_modern_controls() {
        let defaults = default_presets();
        let names: Vec<&str> = defaults.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["Silent Coding", "Gaming", "Long Travel"]);
        assert_eq!(defaults[0].config.hwp_dynamic_boost, Some(false));
        assert_eq!(defaults[0].config.intel_energy_efficiency, Some(true));
        assert_eq!(defaults[1].config.hwp_dynamic_boost, Some(true));
        assert_eq!(defaults[1].config.intel_energy_efficiency, Some(false));
        assert!(!defaults[0].config.turbo_enabled);
        assert!(!defaults[2].config.turbo_enabled);
        assert!(defaults[1].config.turbo_enabled);
    }

    #[test]
    fn merge_presets_preserves_user_and_adds_examples() {
        let existing = vec![SavedPreset {
            name: "T".to_string(),
            config: CustomConfig::default(),
        }];
        let (merged, changed) = merge_builtin_presets(existing, default_presets());
        assert!(changed);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].name, "T");
        assert!(merged.iter().any(|p| p.name == "Gaming"));
    }

    #[test]
    fn merge_presets_does_not_duplicate_or_readd_deleted_examples() {
        let mut existing = default_presets();
        existing.retain(|p| p.name != "Gaming");
        existing.push(SavedPreset {
            name: "Mine".to_string(),
            config: CustomConfig::default(),
        });
        let (merged, changed) = merge_builtin_presets(existing.clone(), default_presets());
        assert!(!changed);
        assert_eq!(merged.len(), existing.len());
        assert!(!merged.iter().any(|p| p.name == "Gaming"));
    }

    #[test]
    fn legacy_saved_presets_deserialize_without_new_fields() {
        let legacy = r#"[{"name":"Old","config":{"max_freq_pct":80,"turbo_enabled":false,"max_online_cores":0,"undervolt_mv":0,"gpu_mode":"Balanced","sata_alpm":"min_power","usb_autosuspend":false,"audio_power_save":true,"wifi_power_save":true,"dirty_writeback_cs":3000,"nmi_watchdog":true,"swappiness":40}}]"#;
        let parsed: Vec<SavedPreset> = serde_json::from_str(legacy).expect("legacy presets parse");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Old");
        assert_eq!(parsed[0].config.hwp_dynamic_boost, None);
        assert_eq!(parsed[0].config.intel_energy_efficiency, None);
    }

    #[test]
    fn reports_invalid_automation_json() {
        let content = "{ not valid json";
        assert!(serde_json::from_str::<AutomationConfig>(content).is_err());
    }
}
