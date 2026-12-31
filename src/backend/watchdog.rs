use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::notify::NotificationRequest;

const DEFAULT_CLK_TCK: f64 = 100.0;
const DEFAULT_MEMORY_THRESHOLD_PCT: f64 = 30.0;
const DEFAULT_GPU_THRESHOLD_PCT: f64 = 80.0;
const MIN_PLAUSIBLE_TEMP_C: f64 = 5.0;
const MAX_PLAUSIBLE_TEMP_C: f64 = 125.0;

#[derive(Debug, Clone, PartialEq)]
pub enum AlertKind {
    Cpu {
        /// CPU usage as a percentage of one core (same scale as `top`).
        usage_pct: f64,
        /// CPU usage normalized across all cores (percentage of total CPU).
        total_pct: f64,
    },
    Memory {
        pct_of_ram: f64,
        rss_mb: f64,
    },
    Gpu {
        usage_pct: f64,
        mem_pct: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalSource {
    Cpu,
    Gpu,
}

impl ThermalSource {
    pub fn label(self) -> &'static str {
        match self {
            ThermalSource::Cpu => "CPU",
            ThermalSource::Gpu => "GPU",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessAlert {
    pub pid: u32,
    pub name: String,
    pub kind: AlertKind,
    pub duration_secs: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessUsage {
    pub pid: u32,
    pub name: String,
    pub cpu_single_pct: f64,
    pub cpu_total_pct: f64,
    pub ram_pct: f64,
    pub ram_mb: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThermalAlert {
    pub temp_c: f64,
    pub sensor: String,
    pub source: ThermalSource,
    pub duration_secs: u64,
}

/// Parses a sysfs temperature value in millidegrees Celsius into degrees C.
pub fn parse_temp_millidegrees(raw: &str) -> Option<f64> {
    let milli: i64 = raw.trim().parse().ok()?;
    let celsius = milli as f64 / 1000.0;
    if (MIN_PLAUSIBLE_TEMP_C..=MAX_PLAUSIBLE_TEMP_C).contains(&celsius) {
        Some(celsius)
    } else {
        None
    }
}

fn max_temp_in_hwmon_dir(dir: &Path) -> Option<f64> {
    let entries = fs::read_dir(dir).ok()?;
    let mut max_temp: Option<f64> = None;
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let fname = fname.to_string_lossy();
        if !fname.starts_with("temp") || !fname.ends_with("_input") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(entry.path()) {
            if let Some(temp) = parse_temp_millidegrees(&raw) {
                max_temp = Some(max_temp.map_or(temp, |m: f64| m.max(temp)));
            }
        }
    }
    max_temp
}

fn read_hwmon_cpu_temp() -> Option<(f64, String)> {
    let entries = fs::read_dir("/sys/class/hwmon").ok()?;
    let mut best: Option<(f64, String)> = None;
    for entry in entries.flatten() {
        let dir = entry.path();
        let name = fs::read_to_string(dir.join("name"))
            .map(|s| s.trim().to_lowercase())
            .unwrap_or_default();
        let is_cpu_sensor = name.contains("coretemp")
            || name.contains("k10temp")
            || name.contains("zenpower")
            || name == "cpu_thermal"
            || name == "soc_thermal";
        if !is_cpu_sensor {
            continue;
        }
        if let Some(temp) = max_temp_in_hwmon_dir(&dir) {
            if best.as_ref().is_none_or(|(cur, _)| temp > *cur) {
                best = Some((temp, name.clone()));
            }
        }
    }
    best
}

fn read_thermal_zone_cpu_temp() -> Option<(f64, String)> {
    let entries = fs::read_dir("/sys/class/thermal").ok()?;
    let mut best: Option<(f64, String)> = None;
    let mut best_priority = 0u8;
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let fname = fname.to_string_lossy();
        if !fname.starts_with("thermal_zone") {
            continue;
        }
        let dir = entry.path();
        let zone_type = fs::read_to_string(dir.join("type"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let zt = zone_type.to_lowercase();
        let priority = if zt.contains("x86_pkg_temp") || zt.contains("pkg") {
            3u8
        } else if zt.contains("cpu") || zt.contains("soc") {
            2u8
        } else if zt.contains("acpitz") {
            1u8
        } else {
            0u8
        };
        if priority == 0 {
            continue;
        }
        let Some(temp) = fs::read_to_string(dir.join("temp"))
            .ok()
            .and_then(|raw| parse_temp_millidegrees(&raw))
        else {
            continue;
        };
        if priority > best_priority || (priority == best_priority && best.as_ref().is_none_or(|(cur, _)| temp > *cur)) {
            best_priority = priority;
            best = Some((temp, zone_type));
        }
    }
    best
}

/// Reads the hottest CPU package/core temperature from hwmon (coretemp,
/// k10temp, zenpower) with a fallback to `/sys/class/thermal` (x86_pkg_temp).
pub fn read_cpu_temp_c() -> Option<(f64, String)> {
    read_hwmon_cpu_temp().or_else(read_thermal_zone_cpu_temp)
}

fn read_gpu_temp_c() -> Option<(f64, String)> {
    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        let mut best: Option<(f64, String)> = None;
        for entry in entries.flatten() {
            let dir = entry.path();
            let name = fs::read_to_string(dir.join("name"))
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            let is_gpu_sensor = name.contains("amdgpu")
                || name.contains("nouveau")
                || name == "nvidia"
                || name.contains("i915")
                || name == "xe";
            if !is_gpu_sensor {
                continue;
            }
            if let Some(temp) = max_temp_in_hwmon_dir(&dir) {
                if best.as_ref().is_none_or(|(cur, _)| temp > *cur) {
                    best = Some((temp, name.clone()));
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    // NVIDIA GPUs without an exposed hwmon entry can still be queried via nvidia-smi.
    if Path::new("/sys/module/nvidia").exists() || Path::new("/proc/driver/nvidia/version").exists() {
        let output = Command::new("timeout")
            .args([
                "2",
                "nvidia-smi",
                "--query-gpu=temperature.gpu",
                "--format=csv,noheader,nounits",
            ])
            .output()
            .or_else(|_| {
                Command::new("nvidia-smi")
                    .args([
                        "--query-gpu=temperature.gpu",
                        "--format=csv,noheader,nounits",
                    ])
                    .output()
            });
        if let Ok(out) = output {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(temp) = text
                    .lines()
                    .next()
                    .and_then(|line| line.trim().parse::<f64>().ok())
                    .filter(|t| (MIN_PLAUSIBLE_TEMP_C..=MAX_PLAUSIBLE_TEMP_C).contains(t))
                {
                    return Some((temp, "nvidia".to_string()));
                }
            }
        }
    }
    None
}

fn select_hottest(
    cpu: Option<(f64, String)>,
    gpu: Option<(f64, String)>,
) -> Option<(f64, String, ThermalSource)> {
    match (cpu, gpu) {
        (Some((ct, cs)), Some((gt, gs))) => {
            if gt > ct {
                Some((gt, gs, ThermalSource::Gpu))
            } else {
                Some((ct, cs, ThermalSource::Cpu))
            }
        }
        (Some((ct, cs)), None) => Some((ct, cs, ThermalSource::Cpu)),
        (None, Some((gt, gs))) => Some((gt, gs, ThermalSource::Gpu)),
        (None, None) => None,
    }
}

/// Reads the hottest CPU or GPU temperature, whichever is higher.
pub fn read_hottest_temp_c() -> Option<(f64, String, ThermalSource)> {
    select_hottest(read_cpu_temp_c(), read_gpu_temp_c())
}

/// Monitors CPU and GPU temperature and raises an alert when it stays at or
/// above the configured threshold continuously for `sustain_secs`.
pub struct ThermalGuard {
    threshold_c: f64,
    hysteresis_c: f64,
    sustain_secs: u64,
    cooldown_secs: u64,
    high_since: Option<Instant>,
    last_alert: Option<Instant>,
}

impl ThermalGuard {
    pub fn new(threshold_c: f64, sustain_secs: u64, cooldown_secs: u64) -> Self {
        Self {
            threshold_c: threshold_c.clamp(40.0, 110.0),
            hysteresis_c: 5.0,
            sustain_secs,
            cooldown_secs,
            high_since: None,
            last_alert: None,
        }
    }

    pub fn set_threshold(&mut self, threshold_c: f64) {
        self.threshold_c = threshold_c.clamp(40.0, 110.0);
    }

    pub fn threshold(&self) -> f64 {
        self.threshold_c
    }

    pub fn check(&mut self) -> Option<ThermalAlert> {
        let (temp_c, sensor, source) = read_hottest_temp_c()?;
        self.check_reading_with_source(temp_c, &sensor, source)
    }

    pub fn check_reading(&mut self, temp_c: f64, sensor: &str) -> Option<ThermalAlert> {
        self.check_reading_with_source(temp_c, sensor, ThermalSource::Cpu)
    }

    pub fn check_reading_with_source(
        &mut self,
        temp_c: f64,
        sensor: &str,
        source: ThermalSource,
    ) -> Option<ThermalAlert> {
        let now = Instant::now();
        if temp_c < self.threshold_c - self.hysteresis_c {
            self.high_since = None;
            return None;
        }
        if temp_c < self.threshold_c {
            return None;
        }
        let since = *self.high_since.get_or_insert(now);
        let duration_secs = now.duration_since(since).as_secs();
        let in_cooldown = self
            .last_alert
            .map(|t| now.duration_since(t) < Duration::from_secs(self.cooldown_secs))
            .unwrap_or(false);
        if duration_secs >= self.sustain_secs && !in_cooldown {
            self.last_alert = Some(now);
            Some(ThermalAlert {
                temp_c,
                sensor: sensor.to_string(),
                source,
                duration_secs,
            })
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AlertCategory {
    Cpu,
    Memory,
    Gpu,
}

/// Monitors `/proc/<pid>/stat` CPU usage, `/proc/<pid>/status` RAM usage, and
/// (when `nvidia-smi` is available) GPU usage across polls, raising alerts for
/// processes that exceed thresholds continuously for `sustain_secs`.
/// Never kills or modifies any process.
pub struct ProcessWatchdog {
    threshold_pct: f64,
    memory_threshold_pct: f64,
    gpu_threshold_pct: f64,
    sustain_secs: u64,
    cooldown_secs: u64,
    clk_tck: f64,
    prev_samples: HashMap<u32, (u64, Instant)>,
    high_since: HashMap<(u32, AlertCategory), Instant>,
    last_alert: HashMap<(u32, AlertCategory), Instant>,
    gpu_enabled: Option<bool>,
}

/// Parses a single line from `/proc/<pid>/stat` and returns `(comm, utime + stime)`.
/// Correctly handles process names containing spaces and nested parentheses.
pub fn parse_proc_stat_line(content: &str) -> Option<(String, u64)> {
    let start = content.find('(')?;
    let end = content.rfind(')')?;
    if end <= start {
        return None;
    }

    let name = content[start + 1..end].to_string();
    let after = content[end + 1..].trim_start();
    let fields: Vec<&str> = after.split_whitespace().collect();

    // After the closing ')', index 0 is field 3 (state),
    // index 11 is field 14 (utime), and index 12 is field 15 (stime).
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some((name, utime.saturating_add(stime)))
}

fn parse_mem_total_kb(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("MemTotal:")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })
}

fn parse_vm_rss_kb(status: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("VmRSS:")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })
}

fn memory_usage_for_pid(total_mem_kb: Option<u64>, pid: u32) -> Option<(f64, f64)> {
    let total_kb = total_mem_kb.filter(|&t| t > 0)?;
    let rss_kb = fs::read_to_string(format!("/proc/{}/status", pid))
        .ok()
        .and_then(|content| parse_vm_rss_kb(&content))?;
    let pct = (rss_kb as f64 / total_kb as f64) * 100.0;
    Some((pct, rss_kb as f64 / 1024.0))
}

/// Parses `nvidia-smi pmon -c 1` output into `(pid, sm_pct, mem_pct, command)` rows.
fn parse_nvidia_pmon(output: &str) -> Vec<(u32, f64, f64, String)> {
    let mut rows = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.len() < 10 {
            continue;
        }
        let pid: u32 = match tokens[1].parse() {
            Ok(p) => p,
            Err(_) => continue,
        };
        let sm = tokens[3].parse::<f64>().unwrap_or(0.0);
        let mem = tokens[4].parse::<f64>().unwrap_or(0.0);
        let command = tokens[9..].join(" ");
        let name = if command.is_empty() {
            fs::read_to_string(format!("/proc/{}/comm", pid))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("pid {}", pid))
        } else {
            command
        };
        rows.push((pid, sm, mem, name));
    }
    rows
}

fn nvidia_smi_available() -> bool {
    if !Path::new("/sys/module/nvidia").exists()
        && !Path::new("/proc/driver/nvidia/version").exists()
    {
        return false;
    }
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|p| p.join("nvidia-smi").is_file())
        })
        .unwrap_or(false)
}

fn read_gpu_usage() -> Vec<(u32, f64, f64, String)> {
    let output = Command::new("timeout")
        .args(["3", "nvidia-smi", "pmon", "-c", "1"])
        .output()
        .or_else(|_| Command::new("nvidia-smi").args(["pmon", "-c", "1"]).output());
    match output {
        Ok(out) if out.status.success() => {
            parse_nvidia_pmon(&String::from_utf8_lossy(&out.stdout))
        }
        _ => Vec::new(),
    }
}

impl ProcessWatchdog {
    pub fn new(threshold_pct: f64, sustain_secs: u64, cooldown_secs: u64) -> Self {
        Self {
            threshold_pct: threshold_pct.max(0.0),
            memory_threshold_pct: DEFAULT_MEMORY_THRESHOLD_PCT,
            gpu_threshold_pct: DEFAULT_GPU_THRESHOLD_PCT,
            sustain_secs,
            cooldown_secs,
            clk_tck: DEFAULT_CLK_TCK,
            prev_samples: HashMap::new(),
            high_since: HashMap::new(),
            last_alert: HashMap::new(),
            gpu_enabled: None,
        }
    }

    pub fn with_memory_threshold(mut self, pct: f64) -> Self {
        self.memory_threshold_pct = pct.max(0.0);
        self
    }

    pub fn with_gpu_threshold(mut self, pct: f64) -> Self {
        self.gpu_threshold_pct = pct.max(0.0);
        self
    }

    pub fn set_cpu_threshold(&mut self, pct: f64) {
        self.threshold_pct = pct.clamp(5.0, 100.0);
    }

    pub fn set_memory_threshold(&mut self, pct: f64) {
        self.memory_threshold_pct = pct.clamp(1.0, 95.0);
    }

    pub fn set_gpu_threshold(&mut self, pct: f64) {
        self.gpu_threshold_pct = pct.clamp(5.0, 100.0);
    }

    fn maybe_raise(
        &mut self,
        pid: u32,
        name: &str,
        category: AlertCategory,
        kind: AlertKind,
        now: Instant,
        alerts: &mut Vec<ProcessAlert>,
    ) {
        let key = (pid, category);
        let since = *self.high_since.entry(key).or_insert(now);
        let duration_secs = now.duration_since(since).as_secs();

        let in_cooldown = self
            .last_alert
            .get(&key)
            .map(|t| now.duration_since(*t) < Duration::from_secs(self.cooldown_secs))
            .unwrap_or(false);

        if duration_secs >= self.sustain_secs && !in_cooldown {
            self.last_alert.insert(key, now);
            alerts.push(ProcessAlert {
                pid,
                name: name.to_string(),
                kind,
                duration_secs,
            });
        }
    }

    /// Polls `/proc` (and `nvidia-smi` when present) and returns alerts for
    /// processes that exceeded CPU, RAM, or GPU thresholds continuously for at
    /// least `sustain_secs` and are not currently in cooldown.
    pub fn check(&mut self, num_cores: usize) -> Vec<ProcessAlert> {
        self.check_with_top(num_cores).0
    }

    /// Like `check`, and also returns the top 3 CPU/RAM processes for periodic
    /// history snapshots even when they are below Guardian thresholds.
    pub fn check_with_top(&mut self, num_cores: usize) -> (Vec<ProcessAlert>, Vec<ProcessUsage>) {
        let now = Instant::now();
        let cores = num_cores.max(1) as f64;
        let total_mem_kb = fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|content| parse_mem_total_kb(&content));
        let mut alerts = Vec::new();
        let mut top_candidates: Vec<ProcessUsage> = Vec::new();
        let mut seen_pids = HashSet::new();

        let entries = match fs::read_dir("/proc") {
            Ok(e) => e,
            Err(_) => return (alerts, Vec::new()),
        };

        for entry in entries.flatten() {
            let pid: u32 = match entry.file_name().to_str().and_then(|s| s.parse().ok()) {
                Some(p) => p,
                None => continue,
            };

            let stat_path = entry.path().join("stat");
            let content = match fs::read_to_string(stat_path) {
                Ok(c) => c,
                Err(_) => continue,
            };

            let (name, total_ticks) = match parse_proc_stat_line(&content) {
                Some(parsed) => parsed,
                None => continue,
            };

            seen_pids.insert(pid);

            let prev = self.prev_samples.insert(pid, (total_ticks, now));
            let (prev_ticks, prev_time) = match prev {
                Some(p) => p,
                None => continue,
            };

            let dt_secs = now.duration_since(prev_time).as_secs_f64();
            if dt_secs <= 0.0 || total_ticks < prev_ticks {
                continue;
            }

            let delta_ticks = total_ticks - prev_ticks;
            let single_core_pct = (delta_ticks as f64 / (self.clk_tck * dt_secs)) * 100.0;
            let normalized_pct = single_core_pct / cores;

            // Trigger if either normalized or single-core CPU exceeds threshold.
            if normalized_pct > self.threshold_pct || single_core_pct > self.threshold_pct {
                self.maybe_raise(
                    pid,
                    &name,
                    AlertCategory::Cpu,
                    AlertKind::Cpu {
                        usage_pct: single_core_pct,
                        total_pct: normalized_pct,
                    },
                    now,
                    &mut alerts,
                );
            } else {
                self.high_since.remove(&(pid, AlertCategory::Cpu));
            }

            let memory = memory_usage_for_pid(total_mem_kb, pid);
            if let Some((pct_of_ram, rss_mb)) = memory {
                if pct_of_ram > self.memory_threshold_pct {
                    self.maybe_raise(
                        pid,
                        &name,
                        AlertCategory::Memory,
                        AlertKind::Memory {
                            pct_of_ram,
                            rss_mb,
                        },
                        now,
                        &mut alerts,
                    );
                } else {
                    self.high_since.remove(&(pid, AlertCategory::Memory));
                }
            }
            if pid > 1 && pid != std::process::id() {
                let (ram_pct, ram_mb) = memory.unwrap_or((0.0, 0.0));
                if single_core_pct >= 0.5 || normalized_pct >= 0.5 || ram_pct >= 0.5 {
                    top_candidates.push(ProcessUsage {
                        pid,
                        name: name.clone(),
                        cpu_single_pct: single_core_pct,
                        cpu_total_pct: normalized_pct,
                        ram_pct,
                        ram_mb,
                    });
                }
            }
        }

        let gpu_enabled = *self.gpu_enabled.get_or_insert_with(nvidia_smi_available);
        if gpu_enabled {
            for (pid, sm, mem, name) in read_gpu_usage() {
                if sm > self.gpu_threshold_pct || mem > self.gpu_threshold_pct {
                    self.maybe_raise(
                        pid,
                        &name,
                        AlertCategory::Gpu,
                        AlertKind::Gpu {
                            usage_pct: sm,
                            mem_pct: mem,
                        },
                        now,
                        &mut alerts,
                    );
                } else {
                    self.high_since.remove(&(pid, AlertCategory::Gpu));
                }
            }
        }

        // Clean up tracking state for exited processes.
        self.prev_samples.retain(|pid, _| seen_pids.contains(pid));
        self.high_since
            .retain(|(pid, _), _| seen_pids.contains(pid));
        self.last_alert
            .retain(|(pid, _), _| seen_pids.contains(pid));

        (alerts, top_usage(top_candidates, 3))
    }
}

fn usage_score(usage: &ProcessUsage) -> f64 {
    usage.cpu_single_pct.max(usage.ram_pct)
}

fn top_usage(mut candidates: Vec<ProcessUsage>, limit: usize) -> Vec<ProcessUsage> {
    candidates.sort_by(|a, b| {
        usage_score(b)
            .partial_cmp(&usage_score(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    candidates.truncate(limit);
    candidates
}

/// Builds a desktop notification request with Kill Process / Ignore actions
/// for a process resource alert.
pub fn process_alert_notification(alert: &ProcessAlert) -> NotificationRequest {
    let (summary, body) = match &alert.kind {
        AlertKind::Cpu {
            usage_pct,
            total_pct,
        } => (
            format!("High CPU Usage: {} (PID {})", alert.name, alert.pid),
            format!(
                "Process '{}' used {:.1}% of a single CPU core ({:.1}% of total CPU) for {}s.",
                alert.name, usage_pct, total_pct, alert.duration_secs
            ),
        ),
        AlertKind::Memory {
            pct_of_ram,
            rss_mb,
        } => (
            format!("High Memory Usage: {} (PID {})", alert.name, alert.pid),
            format!(
                "Process '{}' is using {:.1}% of RAM ({:.0} MB) for {}s.",
                alert.name, pct_of_ram, rss_mb, alert.duration_secs
            ),
        ),
        AlertKind::Gpu { usage_pct, mem_pct } => (
            format!("High GPU Usage: {} (PID {})", alert.name, alert.pid),
            format!(
                "Process '{}' used {:.0}% GPU (mem {:.0}%) for {}s.",
                alert.name, usage_pct, mem_pct, alert.duration_secs
            ),
        ),
    };
    NotificationRequest {
        summary,
        body,
        pid: Some((alert.pid, alert.name.clone())),
        urgency: 2,
    }
}

/// Builds a desktop notification request for a thermal alert.
pub fn thermal_alert_notification(alert: &ThermalAlert) -> NotificationRequest {
    let label = alert.source.label();
    NotificationRequest {
        summary: format!("High {} Temperature: {:.0}°C", label, alert.temp_c),
        body: format!(
            "{} reached {:.0}°C (sensor: {}) for {}s. Close heavy apps or switch to a cooler profile.",
            label, alert.temp_c, alert.sensor, alert.duration_secs
        ),
        pid: None,
        urgency: 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_proc_stat_line() {
        let line = "1234 (firefox) S 1 1234 1234 0 -1 4194304 100 0 0 0 250 150 0 0 20 0 1 0 1000 0 0";
        assert_eq!(parse_proc_stat_line(line), Some(("firefox".to_string(), 400)));
    }

    #[test]
    fn parses_comm_with_spaces_and_parens() {
        let line = "5678 (Web (Content) Worker) R 100 100 100 0 -1 0 0 0 0 0 1234 567 0 0 20 0 1 0 999";
        assert_eq!(
            parse_proc_stat_line(line),
            Some(("Web (Content) Worker".to_string(), 1801))
        );
    }

    #[test]
    fn rejects_malformed_lines() {
        assert_eq!(parse_proc_stat_line(""), None);
        assert_eq!(parse_proc_stat_line("1234 no parens here"), None);
        assert_eq!(parse_proc_stat_line("1234 (unclosed S 1 2 3"), None);
        assert_eq!(parse_proc_stat_line("1234 (short) S 1 2"), None);
    }

    #[test]
    fn parses_meminfo_and_vm_rss() {
        let meminfo = "MemTotal:       16303424 kB\nMemFree:         1234567 kB\n";
        assert_eq!(parse_mem_total_kb(meminfo), Some(16_303_424));
        let status = "Name:\tfirefox\nVmSize:\t 1000000 kB\nVmRSS:\t  524288 kB\nThreads:\t12\n";
        assert_eq!(parse_vm_rss_kb(status), Some(524_288));
        assert_eq!(parse_vm_rss_kb("Name:\tfoo\n"), None);
    }

    #[test]
    fn parses_nvidia_pmon_rows() {
        let output = "# gpu         pid   type     sm    mem    enc    dec    jpg    ofa    command\n\
# Idx           #    C/G      %      %      %      %      %      %    name\n\
    0       2571     G      -      -      -      -      -      -    niri\n\
    0       4321     C     92     45      0      0      -      -    blender\n";
        let rows = parse_nvidia_pmon(output);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], (2571, 0.0, 0.0, "niri".to_string()));
        assert_eq!(rows[1], (4321, 92.0, 45.0, "blender".to_string()));
    }

    #[test]
    fn parses_temperature_millidegrees() {
        assert_eq!(parse_temp_millidegrees("64000\n"), Some(64.0));
        assert_eq!(parse_temp_millidegrees("90500"), Some(90.5));
        assert_eq!(parse_temp_millidegrees("-127000"), None);
        assert_eq!(parse_temp_millidegrees("0"), None);
        assert_eq!(parse_temp_millidegrees("999000"), None);
        assert_eq!(parse_temp_millidegrees("not-a-number"), None);
    }

    #[test]
    fn thermal_guard_alerts_with_sustain_and_cooldown() {
        let mut guard = ThermalGuard::new(90.0, 0, 300);
        assert!(guard.check_reading(85.0, "coretemp").is_none());
        let alert = guard
            .check_reading(95.0, "coretemp")
            .expect("sustained high temperature raises alert");
        assert_eq!(alert.temp_c, 95.0);
        assert_eq!(alert.sensor, "coretemp");
        assert!(guard.check_reading(95.0, "coretemp").is_none());
        assert!(guard.check_reading(80.0, "coretemp").is_none());
    }

    #[test]
    fn thermal_guard_threshold_is_clamped_and_configurable() {
        let mut guard = ThermalGuard::new(90.0, 0, 300);
        guard.set_threshold(10.0);
        assert_eq!(guard.threshold(), 40.0);
        guard.set_threshold(82.0);
        assert_eq!(guard.threshold(), 82.0);
        assert!(guard.check_reading(80.0, "coretemp").is_none());
        assert!(guard.check_reading(83.0, "coretemp").is_some());
    }

    #[test]
    fn process_alert_notification_carries_kill_action_metadata() {
        let alert = ProcessAlert {
            pid: 4242,
            name: "blender".to_string(),
            kind: AlertKind::Cpu {
                usage_pct: 97.5,
                total_pct: 8.1,
            },
            duration_secs: 31,
        };
        let req = process_alert_notification(&alert);
        assert!(req.summary.contains("blender"));
        assert!(req.body.contains("97.5% of a single CPU core"));
        assert!(req.body.contains("8.1% of total CPU"));
        assert_eq!(req.pid, Some((4242, "blender".to_string())));
        assert_eq!(req.urgency, 2);
    }

    #[test]
    fn thermal_alert_notification_has_no_kill_action() {
        let alert = ThermalAlert {
            temp_c: 94.0,
            sensor: "coretemp".to_string(),
            source: ThermalSource::Cpu,
            duration_secs: 30,
        };
        let req = thermal_alert_notification(&alert);
        assert!(req.summary.contains("High CPU Temperature"));
        assert!(req.summary.contains("94°C"));
        assert!(req.body.contains("coretemp"));
        assert!(req.pid.is_none());
    }

    #[test]
    fn thermal_alert_notification_identifies_gpu_sensor() {
        let alert = ThermalAlert {
            temp_c: 86.0,
            sensor: "amdgpu".to_string(),
            source: ThermalSource::Gpu,
            duration_secs: 30,
        };
        let req = thermal_alert_notification(&alert);
        assert!(req.summary.contains("High GPU Temperature"));
        assert!(req.body.contains("GPU reached 86°C"));
        assert!(req.body.contains("amdgpu"));
    }

    #[test]
    fn top_usage_sorts_by_cpu_or_ram_score_and_limits() {
        let make = |pid, name: &str, cpu, ram| ProcessUsage {
            pid,
            name: name.to_string(),
            cpu_single_pct: cpu,
            cpu_total_pct: cpu / 4.0,
            ram_pct: ram,
            ram_mb: ram * 100.0,
        };
        let top = top_usage(
            vec![
                make(1, "low", 3.0, 1.0),
                make(2, "ram-heavy", 2.0, 40.0),
                make(3, "cpu-heavy", 75.0, 5.0),
                make(4, "mid", 20.0, 20.0),
            ],
            3,
        );
        assert_eq!(top.len(), 3);
        assert_eq!(top[0].name, "cpu-heavy");
        assert_eq!(top[1].name, "ram-heavy");
        assert_eq!(top[2].name, "mid");
    }

    #[test]
    fn selects_hottest_sensor_between_cpu_and_gpu() {
        let cpu = Some((75.0, "coretemp".to_string()));
        let gpu = Some((88.0, "amdgpu".to_string()));
        let (temp, sensor, source) = select_hottest(cpu.clone(), gpu).expect("sensor");
        assert_eq!(temp, 88.0);
        assert_eq!(sensor, "amdgpu");
        assert_eq!(source, ThermalSource::Gpu);
        let (temp, sensor, source) =
            select_hottest(cpu, Some((60.0, "nvidia".to_string()))).expect("sensor");
        assert_eq!(temp, 75.0);
        assert_eq!(sensor, "coretemp");
        assert_eq!(source, ThermalSource::Cpu);
        assert!(select_hottest(None, None).is_none());
    }
}
