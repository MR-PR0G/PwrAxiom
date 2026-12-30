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
const DEFAULT_THEME_COLOR: &str = "#ffaa00";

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
                nvidia_pl_w: None,
                battery_charge_limit_pct: None,
                intel_epb: Some(10),
                io_scheduler: None,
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
                nvidia_pl_w: None,
                battery_charge_limit_pct: None,
                intel_epb: Some(0),
                io_scheduler: None,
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
                nvidia_pl_w: None,
                battery_charge_limit_pct: Some(80),
                intel_epb: Some(15),
                io_scheduler: None,
            },
        },
    ]
}

pub fn load_presets() -> Vec<SavedPreset> {
    let path = config_dir().join(PRESETS_FILE);
    if let Ok(content) = fs::read_to_string(&path) {
        if let Ok(list) = serde_json::from_str::<Vec<SavedPreset>>(&content) {
            return list;
        }
    }
    let defaults = default_presets();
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
}
