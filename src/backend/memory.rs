use std::fs;

use crate::backend::executor::{execute_privileged, execute_with_sudo, ExecError};

/// Maximum pending dirty + writeback MB before we refuse cache drops so we
/// never risk stalling Btrfs/HDD/USB writes.
pub const MAX_SAFE_DIRTY_MB: f64 = 256.0;

#[derive(Debug, Clone, Default)]
pub struct MemoryStats {
    pub total_mb: f64,
    pub free_mb: f64,
    pub available_mb: f64,
    pub buffers_mb: f64,
    pub cached_mb: f64,
    pub reclaimable_mb: f64,
    pub dirty_mb: f64,
    pub writeback_mb: f64,
    pub swap_total_mb: f64,
    pub swap_free_mb: f64,
    pub psi_some_avg10: Option<f64>,
    pub fuse_mount_count: usize,
    pub shmem_mb: f64,
    pub deep_boost_blockers: Vec<String>,
}

impl MemoryStats {
    pub fn used_mb(&self) -> f64 {
        (self.total_mb - self.available_mb).max(0.0)
    }

    pub fn estimated_reclaimable_mb(&self) -> f64 {
        (self.buffers_mb + self.cached_mb + self.reclaimable_mb
            - self.shmem_mb
            - self.dirty_pending_mb())
        .max(0.0)
    }

    pub fn dirty_pending_mb(&self) -> f64 {
        (self.dirty_mb + self.writeback_mb).max(0.0)
    }

    pub fn swap_used_mb(&self) -> f64 {
        (self.swap_total_mb - self.swap_free_mb).max(0.0)
    }

    pub fn parse_meminfo(content: &str) -> Self {
        let mut s = Self::default();
        for line in content.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else {
                continue;
            };
            let Some(raw) = parts.next() else {
                continue;
            };
            let mb = raw.parse::<f64>().unwrap_or(0.0) / 1024.0;
            match key {
                "MemTotal:" => s.total_mb = mb,
                "MemFree:" => s.free_mb = mb,
                "MemAvailable:" => s.available_mb = mb,
                "Buffers:" => s.buffers_mb = mb,
                "Cached:" => s.cached_mb = mb,
                "SReclaimable:" => s.reclaimable_mb = mb,
                "Dirty:" => s.dirty_mb = mb,
                "Writeback:" => s.writeback_mb = mb,
                "SwapTotal:" => s.swap_total_mb = mb,
                "SwapFree:" => s.swap_free_mb = mb,
                "Shmem:" => s.shmem_mb = mb,
                _ => {}
            }
        }
        s
    }

    pub fn parse_psi_some_avg10(content: &str) -> Option<f64> {
        for line in content.lines() {
            if line.starts_with("some ") {
                for tok in line.split_whitespace() {
                    if let Some(val) = tok.strip_prefix("avg10=") {
                        return val.parse::<f64>().ok();
                    }
                }
            }
        }
        None
    }

    pub fn count_fuse_or_net_mounts(mounts_content: &str) -> usize {
        analyze_mounts(mounts_content).fuse_net()
    }

    pub fn deep_boost_blockers_from_mounts(mounts_content: &str) -> Vec<String> {
        analyze_mounts(mounts_content).deep_boost_blockers()
    }

    pub fn read() -> Self {
        let mut s = fs::read_to_string("/proc/meminfo")
            .map(|c| Self::parse_meminfo(&c))
            .unwrap_or_default();
        s.psi_some_avg10 = fs::read_to_string("/proc/pressure/memory")
            .ok()
            .and_then(|c| Self::parse_psi_some_avg10(&c));
        if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
            let summary = analyze_mounts(&mounts);
            s.fuse_mount_count = summary.fuse_net();
            s.deep_boost_blockers = summary.deep_boost_blockers();
        }
        s
    }
}


#[derive(Debug, Clone, Default)]
struct MountSummary {
    fuse: usize,
    net: usize,
    btrfs: usize,
    overlay: usize,
    zfs: usize,
}

impl MountSummary {
    fn fuse_net(&self) -> usize {
        self.fuse + self.net
    }

    fn deep_boost_blockers(&self) -> Vec<String> {
        let mut blockers = Vec::new();
        if self.fuse > 0 {
            blockers.push(format!("FUSE ({} mounts)", self.fuse));
        }
        if self.net > 0 {
            blockers.push(format!("network ({} mounts)", self.net));
        }
        if self.btrfs > 0 {
            blockers.push(format!("Btrfs ({} mounts)", self.btrfs));
        }
        if self.overlay > 0 {
            blockers.push(format!("overlay ({} mounts)", self.overlay));
        }
        if self.zfs > 0 {
            blockers.push(format!("ZFS ({} mounts)", self.zfs));
        }
        blockers
    }
}

fn analyze_mounts(mounts_content: &str) -> MountSummary {
    let mut out = MountSummary::default();
    for line in mounts_content.lines() {
        let mut cols = line.split_whitespace();
        let _src = cols.next();
        let _dst = cols.next();
        let Some(fstype) = cols.next() else {
            continue;
        };
        if fstype == "fuse" || fstype.starts_with("fuse.") {
            out.fuse += 1;
        } else if matches!(fstype, "nfs" | "nfs4" | "cifs" | "smbfs" | "sshfs") {
            out.net += 1;
        } else if fstype == "btrfs" {
            out.btrfs += 1;
        } else if fstype == "overlay" {
            out.overlay += 1;
        } else if fstype == "zfs" {
            out.zfs += 1;
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct BoostReport {
    pub before_used_mb: f64,
    pub after_used_mb: f64,
    pub before_cache_mb: f64,
    pub after_cache_mb: f64,
    pub before_available_mb: f64,
    pub after_available_mb: f64,
    pub skipped_sync_for_safety: bool,
}

impl BoostReport {
    pub fn freed_cache_mb(&self) -> f64 {
        (self.before_cache_mb - self.after_cache_mb).max(0.0)
    }

    pub fn freed_used_mb(&self) -> f64 {
        (self.before_used_mb - self.after_used_mb).max(0.0)
    }

    pub fn summary(&self) -> String {
        let sync_note = if self.skipped_sync_for_safety {
            "Global sync was skipped to avoid stalling FUSE/remote or Btrfs mounts."
        } else {
            "Only clean unreferenced caches were released; active apps were not touched."
        };
        format!(
            "Cache cleanup completed.\n\n• Available: {:.0} MB → {:.0} MB\n• Page/Slab Cache: {:.0} MB → {:.0} MB (reclaimed {:.0} MB)\n\n{}",
            self.before_available_mb,
            self.after_available_mb,
            self.before_cache_mb,
            self.after_cache_mb,
            self.freed_cache_mb(),
            sync_note
        )
    }
}

fn check_dirty_safety(stats: &MemoryStats) -> Result<(), ExecError> {
    let dirty = stats.dirty_pending_mb();
    if dirty > MAX_SAFE_DIRTY_MB {
        return Err(ExecError::Failed(format!(
            "Skipped to protect system stability: {:.0} MB of dirty disk writes are pending (limit {:.0} MB). Try again in a few seconds.",
            dirty, MAX_SAFE_DIRTY_MB
        )));
    }
    Ok(())
}

/// Builds a non-blocking, idle-priority `drop_caches` command for a single
/// safe level (`"1"` = clean pagecache only, `"2"` = reclaimable dentries/inodes).
/// Intentionally NEVER runs:
/// - global `sync` (blocks in uninterruptible D-state on FUSE/network/Btrfs mounts)
/// - `swapoff -a && swapon -a` (causes severe thrashing / OOM lockups)
/// - `compact_memory=1` (stalls interactive desktop compositors)
/// - `drop_caches=3` (double full-scan under heavy Btrfs metadata)
pub fn build_drop_caches_script(level: u8) -> String {
    let lvl = match level {
        2 => 2,
        _ => 1,
    };
    format!(
        "if command -v ionice >/dev/null 2>&1 && command -v nice >/dev/null 2>&1; then \
            timeout 10 ionice -c3 nice -n 19 sh -c 'echo {lvl} > /proc/sys/vm/drop_caches'; \
         elif command -v nice >/dev/null 2>&1; then \
            timeout 10 nice -n 19 sh -c 'echo {lvl} > /proc/sys/vm/drop_caches'; \
         else \
            timeout 10 sh -c 'echo {lvl} > /proc/sys/vm/drop_caches'; \
         fi"
    )
}

fn deep_boost_safety_error(stats: &MemoryStats) -> Result<(), ExecError> {
    check_dirty_safety(stats)?;
    if !stats.deep_boost_blockers.is_empty() {
        return Err(ExecError::Failed(format!(
            "Deep Clean (Stage 2) was skipped to protect system stability: {} detected. Global dentry/inode cache dropping (drop_caches=2) can block in the kernel on these mounts. Use Safe Clean instead, or close those mounts/filesystems before retrying.",
            stats.deep_boost_blockers.join(", ")
        )));
    }
    if let Some(psi) = stats.psi_some_avg10 {
        if psi > 25.0 {
            return Err(ExecError::Failed(format!(
                "Deep Clean (Stage 2) was skipped: memory pressure is high ({:.1}% PSI). Try again when the system is less busy.",
                psi
            )));
        }
    }
    Ok(())
}

fn run_cache_level(level: u8, sudo_password: Option<&str>) -> Result<BoostReport, ExecError> {
    let before = MemoryStats::read();
    if level >= 2 {
        deep_boost_safety_error(&before)?;
    } else {
        check_dirty_safety(&before)?;
    }
    let script = build_drop_caches_script(level);

    match sudo_password {
        Some(pwd) => {
            execute_with_sudo(pwd, &script)?;
        }
        None => {
            execute_privileged(&script)?;
        }
    }

    let after = MemoryStats::read();
    Ok(BoostReport {
        before_used_mb: before.used_mb(),
        after_used_mb: after.used_mb(),
        before_cache_mb: before.estimated_reclaimable_mb(),
        after_cache_mb: after.estimated_reclaimable_mb(),
        before_available_mb: before.available_mb,
        after_available_mb: after.available_mb,
        skipped_sync_for_safety: before.fuse_mount_count > 0,
    })
}

/// Performs Stage 1: safe, non-blocking clean pagecache release (`drop_caches=1`)
/// at idle I/O and CPU priority without calling global `sync`.
pub fn run_safe_boost(sudo_password: Option<&str>) -> Result<BoostReport, ExecError> {
    run_cache_level(1, sudo_password)
}

/// Performs Stage 2: safe dentry/inode slab cache release (`drop_caches=2`)
/// separately from pagecache so large Btrfs/FUSE desktop systems never freeze.
pub fn run_deep_boost(sudo_password: Option<&str>) -> Result<BoostReport, ExecError> {
    run_cache_level(2, sudo_password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_dirty_and_swap() {
        let sample = "\
MemTotal:       16384000 kB
MemFree:         4096000 kB
MemAvailable:   10240000 kB
Buffers:           65536 kB
Cached:          4096000 kB
SReclaimable:     524288 kB
Dirty:             10240 kB
Writeback:          2048 kB
SwapTotal:       8192000 kB
SwapFree:        7168000 kB
";
        let s = MemoryStats::parse_meminfo(sample);
        assert!((s.dirty_pending_mb() - 12.0).abs() < 0.1);
        assert!((s.swap_used_mb() - 1000.0).abs() < 0.1);
    }

    #[test]
    fn counts_fuse_and_network_mounts() {
        let sample = "\
/dev/nvme0n1p2 / btrfs rw 0 0
capy-drive /home/u/.capy/drive/a fuse.capydrive rw 0 0
gvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw 0 0
server:/export /mnt/data nfs4 rw 0 0
tmpfs /tmp tmpfs rw 0 0
";
        assert_eq!(MemoryStats::count_fuse_or_net_mounts(sample), 3);
    }

    #[test]
    fn scripts_never_call_sync_swapoff_or_compact_memory() {
        for lvl in [1u8, 2u8] {
            let script = build_drop_caches_script(lvl);
            assert!(!script.contains("sync"));
            assert!(!script.contains("swapoff"));
            assert!(!script.contains("compact_memory"));
            assert!(script.contains(&format!("echo {lvl} > /proc/sys/vm/drop_caches")));
            assert!(script.contains("ionice -c3"));
        }
    }

    #[test]
    fn parses_psi_memory_pressure() {
        let sample = "some avg10=1.25 avg60=0.40 avg300=0.10 total=99\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        assert_eq!(MemoryStats::parse_psi_some_avg10(sample), Some(1.25));
    }

    #[test]
    fn estimates_clean_reclaimable_excluding_shmem_and_dirty() {
        let sample = "\
MemTotal: 16384000 kB
MemFree: 4096000 kB
MemAvailable: 10240000 kB
Buffers: 65536 kB
Cached: 4096000 kB
SReclaimable: 524288 kB
Shmem: 524288 kB
Dirty: 102400 kB
Writeback: 0 kB
";
        let s = MemoryStats::parse_meminfo(sample);
        let expected: f64 = (64.0_f64 + 4000.0 + 512.0 - 512.0 - 100.0).max(0.0);
        assert!((s.estimated_reclaimable_mb() - expected).abs() < 1.0);
    }

    #[test]
    fn deep_boost_is_blocked_on_btrfs_fuse_overlay_and_network() {
        let mounts = "\
/dev/nvme0n1p2 / btrfs rw 0 0
capy-drive /home/u/drive fuse.capydrive rw 0 0
server:/export /mnt/data nfs4 rw 0 0
overlay /var/lib/docker/overlay2/merged overlay rw 0 0
tmpfs /tmp tmpfs rw 0 0
";
        let blockers = MemoryStats::deep_boost_blockers_from_mounts(mounts);
        assert!(blockers.iter().any(|b| b.starts_with("Btrfs")));
        assert!(blockers.iter().any(|b| b.starts_with("FUSE")));
        assert!(blockers.iter().any(|b| b.starts_with("network")));
        assert!(blockers.iter().any(|b| b.starts_with("overlay")));
        assert_eq!(MemoryStats::count_fuse_or_net_mounts(mounts), 2);
    }

    #[test]
    fn deep_boost_safety_allows_clean_ext4_like_mounts() {
        let mut stats = MemoryStats::default();
        stats.deep_boost_blockers = MemoryStats::deep_boost_blockers_from_mounts(
            "/dev/sda1 / ext4 rw 0 0
tmpfs /tmp tmpfs rw 0 0
",
        );
        assert!(deep_boost_safety_error(&stats).is_ok());
    }

    #[test]
    fn refuses_high_dirty_pending_writes() {
        let mut s = MemoryStats::default();
        s.dirty_mb = 300.0;
        assert!(check_dirty_safety(&s).is_err());
        s.dirty_mb = 12.0;
        assert!(check_dirty_safety(&s).is_ok());
    }
}
