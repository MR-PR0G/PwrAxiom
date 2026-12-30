use std::fs;

use crate::backend::executor::{execute_privileged, execute_with_sudo, ExecError};

#[derive(Debug, Clone, Default)]
pub struct MemoryStats {
    pub total_mb: f64,
    pub free_mb: f64,
    pub available_mb: f64,
    pub buffers_mb: f64,
    pub cached_mb: f64,
    pub reclaimable_mb: f64,
    pub swap_total_mb: f64,
    pub swap_free_mb: f64,
}

impl MemoryStats {
    pub fn used_mb(&self) -> f64 {
        (self.total_mb - self.available_mb).max(0.0)
    }

    pub fn estimated_reclaimable_mb(&self) -> f64 {
        (self.buffers_mb + self.cached_mb + self.reclaimable_mb).max(0.0)
    }

    pub fn read() -> Self {
        let mut s = Self::default();
        if let Ok(content) = fs::read_to_string("/proc/meminfo") {
            for line in content.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() < 2 {
                    continue;
                }
                let mb = parts[1].parse::<f64>().unwrap_or(0.0) / 1024.0;
                match parts[0] {
                    "MemTotal:" => s.total_mb = mb,
                    "MemFree:" => s.free_mb = mb,
                    "MemAvailable:" => s.available_mb = mb,
                    "Buffers:" => s.buffers_mb = mb,
                    "Cached:" => s.cached_mb = mb,
                    "SReclaimable:" => s.reclaimable_mb = mb,
                    "SwapTotal:" => s.swap_total_mb = mb,
                    "SwapFree:" => s.swap_free_mb = mb,
                    _ => {}
                }
            }
        }
        s
    }
}

#[derive(Debug, Clone)]
pub struct BoostReport {
    pub before_used_mb: f64,
    pub after_used_mb: f64,
    pub before_cache_mb: f64,
    pub after_cache_mb: f64,
}

impl BoostReport {
    pub fn freed_cache_mb(&self) -> f64 {
        (self.before_cache_mb - self.after_cache_mb).max(0.0)
    }

    pub fn freed_used_mb(&self) -> f64 {
        (self.before_used_mb - self.after_used_mb).max(0.0)
    }

    pub fn summary(&self) -> String {
        format!(
            "Safe cache cleanup completed.\n\n• Active Used: {:.0} MB → {:.0} MB (freed {:.0} MB)\n• Page/Slab Cache: {:.0} MB → {:.0} MB (reclaimed {:.0} MB)\n\nNote: Running user applications were NOT closed.",
            self.before_used_mb,
            self.after_used_mb,
            self.freed_used_mb(),
            self.before_cache_mb,
            self.after_cache_mb,
            self.freed_cache_mb()
        )
    }
}

#[derive(Debug, Clone)]
pub struct TopProcess {
    pub pid: u32,
    pub name: String,
    pub rss_mb: f64,
}

impl TopProcess {
    /// Returns the top `limit` processes by resident memory (RSS) read from `/proc`.
    pub fn list_top(limit: usize) -> Vec<Self> {
        let mut procs = Vec::new();
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let Some(pid_str) = file_name.to_str() else {
                    continue;
                };
                let Ok(pid) = pid_str.parse::<u32>() else {
                    continue;
                };
                let status_path = entry.path().join("status");
                let Ok(content) = fs::read_to_string(status_path) else {
                    continue;
                };
                let mut name = String::new();
                let mut rss_kb: f64 = 0.0;
                for line in content.lines() {
                    if let Some(v) = line.strip_prefix("Name:") {
                        name = v.trim().to_string();
                    } else if let Some(v) = line.strip_prefix("VmRSS:") {
                        if let Some(num) = v.split_whitespace().next() {
                            rss_kb = num.parse::<f64>().unwrap_or(0.0);
                        }
                    }
                }
                if !name.is_empty() && rss_kb > 1024.0 {
                    procs.push(Self {
                        pid,
                        name,
                        rss_mb: rss_kb / 1024.0,
                    });
                }
            }
        }
        procs.sort_by(|a, b| b.rss_mb.partial_cmp(&a.rss_mb).unwrap_or(std::cmp::Ordering::Equal));
        procs.truncate(limit);
        procs
    }
}

/// Performs a safe, deep, non-destructive memory optimization:
/// flushes dirty pages (`sync`), drops pagecache/dentries/inodes (`drop_caches=3`),
/// and compacts fragmented pages (`compact_memory=1`).
pub fn run_safe_boost(sudo_password: Option<&str>) -> Result<BoostReport, ExecError> {
    let before = MemoryStats::read();
    let script = "sync && echo 3 > /proc/sys/vm/drop_caches && if [ -w /proc/sys/vm/compact_memory ]; then echo 1 > /proc/sys/vm/compact_memory; fi; true";

    match sudo_password {
        Some(pwd) => {
            execute_with_sudo(pwd, script)?;
        }
        None => {
            execute_privileged(script)?;
        }
    }

    let after = MemoryStats::read();
    Ok(BoostReport {
        before_used_mb: before.used_mb(),
        after_used_mb: after.used_mb(),
        before_cache_mb: before.estimated_reclaimable_mb(),
        after_cache_mb: after.estimated_reclaimable_mb(),
    })
}
