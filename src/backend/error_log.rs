use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_MESSAGE_CHARS: usize = 600;
const MAX_ENTRIES: usize = 300;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorEntry {
    pub timestamp: u64,
    pub source: String,
    pub message: String,
}

fn errors_path() -> PathBuf {
    crate::config::config_dir().join("errors.jsonl")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sanitize_message(message: &str) -> String {
    let flat: String = message
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    let trimmed = flat.trim();
    if trimmed.chars().count() > MAX_MESSAGE_CHARS {
        let mut out: String = trimmed.chars().take(MAX_MESSAGE_CHARS).collect();
        out.push('…');
        out
    } else {
        trimmed.to_string()
    }
}

/// Appends an error entry to the recent-errors log (JSON Lines).
pub fn record(source: &str, message: &str) {
    let entry = ErrorEntry {
        timestamp: now_unix(),
        source: source.to_string(),
        message: sanitize_message(message),
    };
    let path = errors_path();
    if let Ok(line) = serde_json::to_string(&entry) {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(file, "{}", line);
        }
    }
    trim_if_needed(&path);
}

fn trim_if_needed(path: &PathBuf) {
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = content.lines().collect();
    if lines.len() <= MAX_ENTRIES {
        return;
    }
    let start = lines.len() - MAX_ENTRIES;
    let trimmed = lines[start..].join("\n") + "\n";
    let _ = fs::write(path, trimmed);
}

/// Returns recent errors, newest first.
pub fn recent(limit: usize) -> Vec<ErrorEntry> {
    let Ok(content) = fs::read_to_string(errors_path()) else {
        return Vec::new();
    };
    let mut entries: Vec<ErrorEntry> = content
        .lines()
        .filter_map(|line| serde_json::from_str::<ErrorEntry>(line).ok())
        .collect();
    if entries.len() > limit {
        entries = entries.split_off(entries.len() - limit);
    }
    entries.reverse();
    entries
}

pub fn count() -> usize {
    let Ok(content) = fs::read_to_string(errors_path()) else {
        return 0;
    };
    content
        .lines()
        .filter(|line| serde_json::from_str::<ErrorEntry>(line).is_ok())
        .count()
}

pub fn clear() {
    let _ = fs::remove_file(errors_path());
}

/// Human-friendly relative timestamp ("just now", "5m ago", "2h ago", ...).
pub fn relative_time(timestamp: u64) -> String {
    let now = now_unix();
    if timestamp >= now {
        return "just now".to_string();
    }
    let secs = now - timestamp;
    if secs < 60 {
        format!("{}s ago", secs)
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_multiline_messages() {
        assert_eq!(sanitize_message("line1\nline2\t x "), "line1 line2  x");
    }

    #[test]
    fn formats_relative_times() {
        let now = now_unix();
        assert_eq!(relative_time(now + 5), "just now");
        assert_eq!(relative_time(now.saturating_sub(10)), "10s ago");
        assert_eq!(relative_time(now.saturating_sub(120)), "2m ago");
        assert_eq!(relative_time(now.saturating_sub(7200)), "2h ago");
    }
}
