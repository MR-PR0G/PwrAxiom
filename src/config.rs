use std::fs;
use std::path::PathBuf;

use crate::backend::{CustomConfig, Profile};

const APP_DIR_NAME: &str = "pwraxiom";
const THEME_FILE: &str = "theme";
const THEME_MODE_FILE: &str = "theme_mode";
const PROFILE_FILE: &str = "profile";
const CUSTOM_FILE: &str = "custom.json";
const DEFAULT_THEME_COLOR: &str = "#ffaa00";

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
