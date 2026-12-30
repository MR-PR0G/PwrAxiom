use std::fs;
use std::path::Path;

const POWER_SUPPLY_DIR: &str = "/sys/class/power_supply";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BatteryInfo {
    pub present: bool,
    pub on_ac: bool,
    pub status: String,
    pub capacity_pct: Option<u8>,
    pub power_watts: Option<f64>,
    pub time_remaining_mins: Option<u64>,
    pub health_pct: Option<f64>,
    pub cycle_count: Option<u32>,
}

/// Computes battery health percentage from full-charge vs design capacity,
/// clamped to `0.0..=120.0`.
pub fn compute_health_pct(full: f64, design: f64) -> Option<f64> {
    if !full.is_finite() || !design.is_finite() || design <= 0.0 || full < 0.0 {
        return None;
    }
    Some(((full / design) * 100.0).clamp(0.0, 120.0))
}

/// Estimates time remaining in minutes for discharging or charging batteries.
/// Returns `None` if power draw is zero/invalid or status is neither
/// `Discharging` nor `Charging`.
pub fn compute_time_remaining_mins(
    status: &str,
    energy_wh: f64,
    full_wh: f64,
    power_w: f64,
) -> Option<u64> {
    if !energy_wh.is_finite() || !full_wh.is_finite() || !power_w.is_finite() || power_w <= 0.0 {
        return None;
    }

    let hours = if status.eq_ignore_ascii_case("discharging") {
        energy_wh.max(0.0) / power_w
    } else if status.eq_ignore_ascii_case("charging") {
        (full_wh - energy_wh).max(0.0) / power_w
    } else {
        return None;
    };

    if !hours.is_finite() || hours < 0.0 {
        return None;
    }
    Some((hours * 60.0).round() as u64)
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_f64(dir: &Path, file: &str) -> Option<f64> {
    read_trimmed(&dir.join(file))?.parse::<f64>().ok()
}

fn read_u8(dir: &Path, file: &str) -> Option<u8> {
    read_trimmed(&dir.join(file))?.parse::<u8>().ok()
}

fn read_u32(dir: &Path, file: &str) -> Option<u32> {
    read_trimmed(&dir.join(file))?.parse::<u32>().ok()
}

/// Reads battery and AC adapter state from `/sys/class/power_supply/*`.
/// Supports both energy/power (`energy_*`, `power_now`) and charge/current
/// (`charge_*`, `current_now`, `voltage_now`) sysfs interfaces.
pub fn read_battery_info() -> BatteryInfo {
    let mut info = BatteryInfo::default();
    let entries = match fs::read_dir(POWER_SUPPLY_DIR) {
        Ok(e) => e,
        Err(_) => return info,
    };

    let mut battery_found = false;

    for entry in entries.flatten() {
        let path = entry.path();
        let supply_type = match read_trimmed(&path.join("type")) {
            Some(t) => t,
            None => continue,
        };

        match supply_type.as_str() {
            "Mains" | "AC" => {
                if read_u8(&path, "online") == Some(1) {
                    info.on_ac = true;
                }
            }
            "Battery" if !battery_found => {
                // Skip non-present battery slots if reported.
                if read_u8(&path, "present") == Some(0) {
                    continue;
                }

                battery_found = true;
                info.present = true;
                info.status = read_trimmed(&path.join("status")).unwrap_or_default();
                info.capacity_pct = read_u8(&path, "capacity").map(|c| c.min(100));
                info.cycle_count = read_u32(&path, "cycle_count");

                let voltage_v = read_f64(&path, "voltage_now")
                    .or_else(|| read_f64(&path, "voltage_min_design"))
                    .map(|uv| uv / 1_000_000.0);

                // Power in Watts: prefer power_now (µW), fallback to current_now (µA) * voltage_now (µV).
                let power_w = read_f64(&path, "power_now")
                    .map(|uw| uw / 1_000_000.0)
                    .or_else(|| {
                        let current_a = read_f64(&path, "current_now").map(|ua| ua / 1_000_000.0)?;
                        let v = voltage_v?;
                        Some(current_a * v)
                    })
                    .map(f64::abs);
                info.power_watts = power_w;

                // Energy in Wh: prefer energy_* (µWh), fallback to charge_* (µAh) * voltage (V).
                let energy_now_wh = read_f64(&path, "energy_now")
                    .map(|uwh| uwh / 1_000_000.0)
                    .or_else(|| {
                        let charge_ah = read_f64(&path, "charge_now").map(|uah| uah / 1_000_000.0)?;
                        let v = voltage_v?;
                        Some(charge_ah * v)
                    });

                let energy_full_wh = read_f64(&path, "energy_full")
                    .map(|uwh| uwh / 1_000_000.0)
                    .or_else(|| {
                        let charge_ah =
                            read_f64(&path, "charge_full").map(|uah| uah / 1_000_000.0)?;
                        let v = voltage_v?;
                        Some(charge_ah * v)
                    });

                let energy_design_raw =
                    read_f64(&path, "energy_full_design").or_else(|| read_f64(&path, "charge_full_design"));
                let energy_full_raw =
                    read_f64(&path, "energy_full").or_else(|| read_f64(&path, "charge_full"));

                if let (Some(full), Some(design)) = (energy_full_raw, energy_design_raw) {
                    info.health_pct = compute_health_pct(full, design);
                }

                if let (Some(now), Some(full), Some(p)) = (energy_now_wh, energy_full_wh, power_w) {
                    info.time_remaining_mins =
                        compute_time_remaining_mins(&info.status, now, full, p);
                }
            }
            _ => {}
        }
    }

    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_pct_normal_and_clamped() {
        let pct = compute_health_pct(45.0, 50.0).unwrap();
        assert!((pct - 90.0).abs() < 1e-6);

        // Over 120% should clamp to 120.0.
        assert_eq!(compute_health_pct(150.0, 100.0), Some(120.0));

        // Zero or negative design capacity is invalid.
        assert_eq!(compute_health_pct(45.0, 0.0), None);
        assert_eq!(compute_health_pct(45.0, -10.0), None);
        assert_eq!(compute_health_pct(-5.0, 50.0), None);
    }

    #[test]
    fn time_remaining_discharging() {
        // 30 Wh remaining at 15 W draw = 2 hours = 120 mins.
        assert_eq!(
            compute_time_remaining_mins("Discharging", 30.0, 60.0, 15.0),
            Some(120)
        );
    }

    #[test]
    fn time_remaining_charging() {
        // 45 Wh / 60 Wh at 30 W charge = 0.5 hours = 30 mins.
        assert_eq!(
            compute_time_remaining_mins("Charging", 45.0, 60.0, 30.0),
            Some(30)
        );
    }

    #[test]
    fn time_remaining_zero_power_and_full() {
        assert_eq!(
            compute_time_remaining_mins("Discharging", 30.0, 60.0, 0.0),
            None
        );
        assert_eq!(
            compute_time_remaining_mins("Charging", 30.0, 60.0, -5.0),
            None
        );
        assert_eq!(
            compute_time_remaining_mins("Full", 60.0, 60.0, 10.0),
            None
        );
    }
}
