use std::collections::{HashMap, HashSet};
use std::fs;
use std::process::Command;
use std::time::{Duration, Instant};

const DEFAULT_CLK_TCK: f64 = 100.0;

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessAlert {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f64,
    pub duration_secs: u64,
}

/// Monitors `/proc/<pid>/stat` CPU usage across polls and raises alerts for
/// processes exceeding a CPU threshold continuously for `sustain_secs`.
/// Never kills or modifies any process.
pub struct ProcessWatchdog {
    threshold_pct: f64,
    sustain_secs: u64,
    cooldown_secs: u64,
    clk_tck: f64,
    prev_samples: HashMap<u32, (u64, Instant)>,
    high_since: HashMap<u32, Instant>,
    last_alert: HashMap<u32, Instant>,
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

impl ProcessWatchdog {
    pub fn new(threshold_pct: f64, sustain_secs: u64, cooldown_secs: u64) -> Self {
        Self {
            threshold_pct: threshold_pct.max(0.0),
            sustain_secs,
            cooldown_secs,
            clk_tck: DEFAULT_CLK_TCK,
            prev_samples: HashMap::new(),
            high_since: HashMap::new(),
            last_alert: HashMap::new(),
        }
    }

    /// Polls `/proc` and returns alerts for processes that exceeded
    /// `threshold_pct` continuously for at least `sustain_secs` and are not
    /// currently in cooldown.
    pub fn check(&mut self, num_cores: usize) -> Vec<ProcessAlert> {
        let now = Instant::now();
        let cores = num_cores.max(1) as f64;
        let mut alerts = Vec::new();
        let mut seen_pids = HashSet::new();

        let entries = match fs::read_dir("/proc") {
            Ok(e) => e,
            Err(_) => return alerts,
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
                let since = *self.high_since.entry(pid).or_insert(now);
                let duration_secs = now.duration_since(since).as_secs();

                let in_cooldown = self
                    .last_alert
                    .get(&pid)
                    .map(|t| now.duration_since(*t) < Duration::from_secs(self.cooldown_secs))
                    .unwrap_or(false);

                if duration_secs >= self.sustain_secs && !in_cooldown {
                    self.last_alert.insert(pid, now);
                    alerts.push(ProcessAlert {
                        pid,
                        name,
                        cpu_pct: normalized_pct.max(single_core_pct),
                        duration_secs,
                    });
                }
            } else {
                self.high_since.remove(&pid);
            }
        }

        // Clean up tracking state for exited processes.
        self.prev_samples.retain(|pid, _| seen_pids.contains(pid));
        self.high_since.retain(|pid, _| seen_pids.contains(pid));
        self.last_alert.retain(|pid, _| seen_pids.contains(pid));

        alerts
    }
}

/// Sends a desktop notification via `notify-send` if available, ignoring errors.
pub fn send_desktop_notification(alert: &ProcessAlert) {
    let summary = format!("High CPU Usage: {} (PID {})", alert.name, alert.pid);
    let body = format!(
        "Process '{}' used {:.1}% CPU for {}s.",
        alert.name, alert.cpu_pct, alert.duration_secs
    );
    let _ = Command::new("notify-send")
        .arg("--app-name=PowerAxiom")
        .arg(&summary)
        .arg(&body)
        .spawn();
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
}
