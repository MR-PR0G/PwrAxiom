use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use super::watchdog::{AlertKind, ProcessAlert, ProcessUsage};

const HISTORY_FILE: &str = "usage_history.json";
const MAX_ENTRIES: usize = 200;
const RETENTION_SECS: u64 = 7 * 86_400;
const ALERT_DEDUP_WINDOW_SECS: u64 = 600;
const TOP_DEDUP_WINDOW_SECS: u64 = 1800;
const TOP_MIN_SCORE: f64 = 2.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageEntry {
    pub timestamp: u64,
    pub pid: u32,
    pub name: String,
    pub category: String,
    pub detail: String,
}

fn history_path() -> PathBuf {
    crate::config::config_dir().join(HISTORY_FILE)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn entry_from_alert(alert: &ProcessAlert) -> UsageEntry {
    let (category, detail) = match &alert.kind {
        AlertKind::Cpu {
            usage_pct,
            total_pct,
        } => (
            "CPU",
            format!(
                "{:.1}% single core · {:.1}% total CPU · {}s",
                usage_pct, total_pct, alert.duration_secs
            ),
        ),
        AlertKind::Memory {
            pct_of_ram,
            rss_mb,
        } => (
            "RAM",
            format!(
                "{:.1}% RAM · {:.0} MB · {}s",
                pct_of_ram, rss_mb, alert.duration_secs
            ),
        ),
        AlertKind::Gpu { usage_pct, mem_pct } => (
            "GPU",
            format!(
                "{:.0}% GPU · {:.0}% VRAM · {}s",
                usage_pct, mem_pct, alert.duration_secs
            ),
        ),
    };
    UsageEntry {
        timestamp: now_unix(),
        pid: alert.pid,
        name: alert.name.clone(),
        category: category.to_string(),
        detail,
    }
}

pub fn entry_from_usage(usage: &ProcessUsage) -> Option<UsageEntry> {
    let score = usage.cpu_single_pct.max(usage.ram_pct);
    if score < TOP_MIN_SCORE {
        return None;
    }
    Some(UsageEntry {
        timestamp: now_unix(),
        pid: usage.pid,
        name: usage.name.clone(),
        category: "TOP".to_string(),
        detail: format!(
            "{:.1}% single core · {:.1}% total CPU · {:.0} MB RAM",
            usage.cpu_single_pct, usage.cpu_total_pct, usage.ram_mb
        ),
    })
}

fn dedup_window(category: &str) -> u64 {
    if category == "TOP" {
        TOP_DEDUP_WINDOW_SECS
    } else {
        ALERT_DEDUP_WINDOW_SECS
    }
}

fn push_entry(entries: &mut Vec<UsageEntry>, entry: UsageEntry, now: u64) {
    entries.retain(|e| now.saturating_sub(e.timestamp) <= RETENTION_SECS);
    let window = dedup_window(&entry.category);
    if let Some(last) = entries.iter_mut().rev().find(|e| {
        e.category == entry.category
            && e.name == entry.name
            && (e.category == "TOP" || e.pid == entry.pid)
            && now.saturating_sub(e.timestamp) <= window
    }) {
        last.timestamp = entry.timestamp;
        last.pid = entry.pid;
        last.detail = entry.detail;
    } else {
        entries.push(entry);
    }
    if entries.len() > MAX_ENTRIES {
        let excess = entries.len() - MAX_ENTRIES;
        entries.drain(0..excess);
    }
}

fn load_raw() -> Vec<UsageEntry> {
    let Ok(content) = fs::read_to_string(history_path()) else {
        return Vec::new();
    };
    let mut entries = serde_json::from_str::<Vec<UsageEntry>>(&content).unwrap_or_default();
    entries.sort_by_key(|e| e.timestamp);
    entries
}

fn save_entries(entries: &[UsageEntry]) {
    let path = history_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(json) = serde_json::to_string_pretty(entries) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

/// Records a high-usage process alert in the 7-day history.
pub fn record_alert(alert: &ProcessAlert) {
    let now = now_unix();
    let mut entries = load_raw();
    push_entry(&mut entries, entry_from_alert(alert), now);
    save_entries(&entries);
}

/// Records a periodic top-process snapshot (deduplicated per app for 30 min).
pub fn record_usage(usage: &ProcessUsage) {
    let Some(entry) = entry_from_usage(usage) else {
        return;
    };
    let now = now_unix();
    let mut entries = load_raw();
    push_entry(&mut entries, entry, now);
    save_entries(&entries);
}

/// Returns recent high-usage entries, newest first, pruned to 7 days.
pub fn recent(limit: usize) -> Vec<UsageEntry> {
    let now = now_unix();
    let mut entries = load_raw();
    entries.retain(|e| now.saturating_sub(e.timestamp) <= RETENTION_SECS);
    if entries.len() > limit {
        let start = entries.len() - limit;
        entries = entries.split_off(start);
    }
    entries.reverse();
    entries
}

pub fn count() -> usize {
    let now = now_unix();
    load_raw()
        .into_iter()
        .filter(|e| now.saturating_sub(e.timestamp) <= RETENTION_SECS)
        .count()
}

pub fn clear() {
    let _ = fs::remove_file(history_path());
    let _ = fs::remove_file(history_path().with_extension("json.tmp"));
}

fn name_matches_comm(expected_name: &str, comm: &str) -> bool {
    if expected_name.is_empty() || comm.is_empty() {
        return false;
    }
    let expected = expected_name.to_lowercase();
    let comm = comm.to_lowercase();
    expected == comm || expected.contains(&comm) || comm.contains(&expected)
}

pub fn process_is_running(pid: u32, expected_name: &str) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    fs::read_to_string(format!("/proc/{}/comm", pid))
        .map(|comm| name_matches_comm(expected_name, comm.trim()))
        .unwrap_or(false)
}

/// Sends SIGTERM (or SIGKILL when `force` is true) to a recorded process only
/// if the PID still belongs to the recorded process name.
pub fn stop_process(pid: u32, expected_name: &str, force: bool) -> Result<(), String> {
    if pid <= 1 || pid == std::process::id() {
        return Err("Refusing to stop a protected process".to_string());
    }
    let comm = fs::read_to_string(format!("/proc/{}/comm", pid))
        .map_err(|_| format!("PID {} is no longer running", pid))?;
    let comm = comm.trim();
    if !name_matches_comm(expected_name, comm) {
        return Err(format!(
            "PID {} is '{}', not '{}'",
            pid, comm, expected_name
        ));
    }
    let signal = if force { "-KILL" } else { "-TERM" };
    let status = Command::new("kill")
        .arg(signal)
        .arg(pid.to_string())
        .status()
        .map_err(|e| format!("Failed to run kill: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("kill {} failed for PID {}", signal, pid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_alert(pid: u32, name: &str, duration_secs: u64) -> ProcessAlert {
        ProcessAlert {
            pid,
            name: name.to_string(),
            kind: AlertKind::Cpu {
                usage_pct: 97.5,
                total_pct: 8.1,
            },
            duration_secs,
        }
    }

    fn sample_usage(pid: u32, name: &str) -> ProcessUsage {
        ProcessUsage {
            pid,
            name: name.to_string(),
            cpu_single_pct: 45.2,
            cpu_total_pct: 3.8,
            ram_pct: 12.5,
            ram_mb: 2048.0,
        }
    }

    #[test]
    fn converts_alerts_to_readable_entries() {
        let entry = entry_from_alert(&sample_alert(4242, "blender", 31));
        assert_eq!(entry.category, "CPU");
        assert_eq!(entry.name, "blender");
        assert_eq!(entry.pid, 4242);
        assert!(entry.detail.contains("97.5% single core"));
        assert!(entry.detail.contains("8.1% total CPU"));
        assert!(entry.detail.contains("31s"));
        let mem = entry_from_alert(&ProcessAlert {
            pid: 10,
            name: "chrome".into(),
            kind: AlertKind::Memory {
                pct_of_ram: 34.2,
                rss_mb: 5120.0,
            },
            duration_secs: 45,
        });
        assert_eq!(mem.category, "RAM");
        assert!(mem.detail.contains("34.2% RAM"));
        assert!(mem.detail.contains("5120 MB"));
        let gpu = entry_from_alert(&ProcessAlert {
            pid: 11,
            name: "game".into(),
            kind: AlertKind::Gpu {
                usage_pct: 92.0,
                mem_pct: 45.0,
            },
            duration_secs: 30,
        });
        assert_eq!(gpu.category, "GPU");
        assert!(gpu.detail.contains("92% GPU"));
        assert!(gpu.detail.contains("45% VRAM"));
    }

    #[test]
    fn converts_top_usage_and_skips_tiny_values() {
        let entry = entry_from_usage(&sample_usage(55, "firefox")).expect("top entry");
        assert_eq!(entry.category, "TOP");
        assert_eq!(entry.name, "firefox");
        assert!(entry.detail.contains("45.2% single core"));
        assert!(entry.detail.contains("3.8% total CPU"));
        assert!(entry.detail.contains("2048 MB"));
        let tiny = ProcessUsage {
            pid: 56,
            name: "idle".into(),
            cpu_single_pct: 0.1,
            cpu_total_pct: 0.01,
            ram_pct: 0.2,
            ram_mb: 20.0,
        };
        assert!(entry_from_usage(&tiny).is_none());
    }

    #[test]
    fn deduplicates_and_prunes_old_entries() {
        let mut entries = Vec::new();
        let now = 1_000_000;
        let mut first = entry_from_alert(&sample_alert(42, "firefox", 30));
        first.timestamp = now - 300;
        entries.push(first);
        let mut recent = entry_from_alert(&sample_alert(42, "firefox", 35));
        recent.timestamp = now;
        recent.detail = "updated".to_string();
        push_entry(&mut entries, recent, now);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].detail, "updated");
        assert_eq!(entries[0].timestamp, now);

        let mut top1 = entry_from_usage(&sample_usage(99, "blender")).unwrap();
        top1.timestamp = now - 1000;
        entries.push(top1);
        let mut top2 = entry_from_usage(&sample_usage(100, "blender")).unwrap();
        top2.timestamp = now;
        top2.detail = "top updated".to_string();
        push_entry(&mut entries, top2, now);
        assert_eq!(entries.iter().filter(|e| e.name == "blender").count(), 1);

        let mut old = entry_from_alert(&sample_alert(7, "old-app", 10));
        old.timestamp = now - RETENTION_SECS - 1;
        let mut stale = vec![old];
        let mut fresh = entry_from_alert(&sample_alert(8, "new-app", 10));
        fresh.timestamp = now;
        push_entry(&mut stale, fresh, now);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].name, "new-app");
    }

    #[test]
    fn caps_history_length() {
        let mut entries = Vec::new();
        let now = 2_000_000;
        for i in 0..(MAX_ENTRIES as u32 + 20) {
            let mut entry = entry_from_alert(&sample_alert(1000 + i, "app", 1));
            entry.timestamp = now - 1000 + i as u64;
            entries.push(entry);
        }
        let mut more = entry_from_alert(&sample_alert(9999, "latest", 1));
        more.timestamp = now;
        push_entry(&mut entries, more, now);
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(entries.last().unwrap().name, "latest");
    }

    #[test]
    fn matches_process_names_safely() {
        assert!(name_matches_comm("firefox", "firefox"));
        assert!(name_matches_comm("Web Content", "Web Content"));
        assert!(name_matches_comm("chrome", "chrome_crashpad"));
        assert!(!name_matches_comm("firefox", "bash"));
        assert!(!name_matches_comm("", "bash"));
        assert!(!process_is_running(1, "systemd"));
        assert!(!process_is_running(std::process::id(), "test"));
    }
}
