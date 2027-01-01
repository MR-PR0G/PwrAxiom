use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

const MSR_OC_MAILBOX: u64 = 0x150;
const OC_CMD_READ: u64 = 0x10;
const OC_CMD_WRITE: u64 = 0x11;
const OC_BUSY_BIT: u64 = 1 << 63;
const OC_CMD_SHIFT: u64 = 32;
const OC_DOMAIN_SHIFT: u64 = 40;
const OFFSET_MASK: u32 = 0x800;
const MAILBOX_RETRIES: usize = 50;
const MAILBOX_POLL: Duration = Duration::from_micros(500);

/// CPU core and CPU cache voltage domains in the Intel OC mailbox.
const VOLTAGE_DOMAINS: [u8; 2] = [0, 2];

pub const MIN_UNDERVOLT_MV: i32 = -70;
pub const MAX_UNDERVOLT_MV: i32 = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MsrError {
    NoDevice(String),
    Permission(String),
    Unsupported(String),
    Locked(String),
    Io(String),
}

impl fmt::Display for MsrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MsrError::NoDevice(msg)
            | MsrError::Permission(msg)
            | MsrError::Unsupported(msg)
            | MsrError::Locked(msg)
            | MsrError::Io(msg) => write!(f, "{}", msg),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MsrStatus {
    Available,
    Locked(String),
    Unsupported(String),
    NoPermission(String),
}

impl MsrStatus {
    pub fn as_key(&self) -> &'static str {
        match self {
            MsrStatus::Available => "available",
            MsrStatus::Locked(_) => "locked",
            MsrStatus::Unsupported(_) => "unsupported",
            MsrStatus::NoPermission(_) => "permission",
        }
    }

    pub fn message(&self) -> String {
        match self {
            MsrStatus::Available => "Intel MSR undervolting is available".to_string(),
            MsrStatus::Locked(msg)
            | MsrStatus::Unsupported(msg)
            | MsrStatus::NoPermission(msg) => msg.clone(),
        }
    }
}

fn map_io_error(err: io::Error, path: &str) -> MsrError {
    match err.kind() {
        io::ErrorKind::PermissionDenied => {
            MsrError::Permission(format!(
                "Permission denied accessing {} (run as root and ensure /sys/module/msr/parameters/allow_writes is on)",
                path
            ))
        }
        io::ErrorKind::NotFound => MsrError::NoDevice(format!("{} does not exist", path)),
        _ => {
            let raw = err.raw_os_error();
            if raw == Some(5) {
                MsrError::Locked(format!(
                    "MSR access failed with EIO ({}); MSR 0x150 is locked or unsupported",
                    path
                ))
            } else {
                MsrError::Unsupported(format!("Failed to access {}: {}", path, err))
            }
        }
    }
}

/// Best-effort: permit MSR writes when running as root. The installer also
/// persists `options msr allow_writes=on`; this covers systems where the module
/// was already loaded with a restrictive setting.
pub fn enable_msr_writes() {
    let path = "/sys/module/msr/parameters/allow_writes";
    if Path::new(path).exists() {
        let _ = std::fs::write(path, "on\n");
    }
}

fn open_msr(cpu: u32) -> Result<File, MsrError> {
    let path = format!("/dev/cpu/{}/msr", cpu);
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|err| map_io_error(err, &path))
}

fn read_msr(file: &File, msr: u64) -> Result<u64, MsrError> {
    let mut buf = [0u8; 8];
    // Linux /dev/cpu/N/msr uses the MSR number itself as the file offset
    // (not the byte offset), so pread/pwrite at `msr`.
    let read = file
        .read_at(&mut buf, msr)
        .map_err(|err| map_io_error(err, "read_msr"))?;
    if read != 8 {
        return Err(MsrError::Unsupported(format!(
            "Short read from MSR 0x{:x} ({} bytes)",
            msr, read
        )));
    }
    Ok(u64::from_le_bytes(buf))
}

fn write_msr(file: &File, msr: u64, value: u64) -> Result<(), MsrError> {
    let written = file
        .write_at(&value.to_le_bytes(), msr)
        .map_err(|err| map_io_error(err, "write_msr"))?;
    if written != 8 {
        return Err(MsrError::Unsupported(format!(
            "Short write to MSR 0x{:x} ({} bytes)",
            msr, written
        )));
    }
    Ok(())
}

/// Encodes a negative voltage offset (mV) into the 11-bit OC mailbox data field.
pub fn encode_offset(mv: i32) -> u32 {
    let magnitude = mv.unsigned_abs() as f64;
    let value = ((OFFSET_MASK as f64 - magnitude * 1.024 + 0.5) as u64) << 21;
    (value & 0xffff_ffff) as u32
}

/// Decodes the low 32-bit OC mailbox data field into a signed offset in mV.
pub fn decode_offset(data_low32: u32) -> i32 {
    let raw = (data_low32 >> 21) & 0x7ff;
    let magnitude = ((OFFSET_MASK.wrapping_sub(raw)) & 0x7ff) as f64 / 1.024;
    -(magnitude.round() as i32)
}

fn command_word(cmd: u64, domain: u8) -> u64 {
    OC_BUSY_BIT | (cmd << OC_CMD_SHIFT) | ((domain as u64) << OC_DOMAIN_SHIFT)
}

fn wait_not_busy(file: &File) -> Result<u64, MsrError> {
    for _ in 0..MAILBOX_RETRIES {
        let value = read_msr(file, MSR_OC_MAILBOX)?;
        if value & OC_BUSY_BIT == 0 {
            return Ok(value);
        }
        thread::sleep(MAILBOX_POLL);
    }
    Err(MsrError::Io(
        "OC mailbox stayed busy (timeout waiting for MSR 0x150)".to_string(),
    ))
}

fn read_domain_offset(file: &File, domain: u8) -> Result<i32, MsrError> {
    write_msr(file, MSR_OC_MAILBOX, command_word(OC_CMD_READ, domain))?;
    let value = wait_not_busy(file)?;
    Ok(decode_offset((value & 0xffff_ffff) as u32))
}

fn write_domain_offset(file: &File, domain: u8, mv: i32) -> Result<(), MsrError> {
    let data = encode_offset(mv);
    let write_cmd = command_word(OC_CMD_WRITE, domain) | data as u64;
    write_msr(file, MSR_OC_MAILBOX, write_cmd)?;
    let _ = wait_not_busy(file)?;
    write_msr(file, MSR_OC_MAILBOX, command_word(OC_CMD_READ, domain))?;
    let readback = wait_not_busy(file)?;
    if (readback & 0xffff_ffff) as u32 != data {
        return Err(MsrError::Locked(format!(
            "MSR 0x150 write did not stick (domain {}: expected 0x{:08x}, got 0x{:08x}); BIOS/Plundervolt lock is likely active",
            domain,
            data,
            (readback & 0xffff_ffff) as u32
        )));
    }
    Ok(())
}

fn cpu_ids() -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/dev/cpu") else {
        return Vec::new();
    };
    let mut ids: Vec<u32> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .collect();
    ids.sort_unstable();
    ids
}

/// Probes whether the Intel OC mailbox is writable (BIOS lock check).
/// Writes back the current offset value, so it never changes the actual voltage.
pub fn probe() -> MsrStatus {
    enable_msr_writes();
    if !Path::new("/dev/cpu/0/msr").exists() {
        return MsrStatus::Unsupported(
            "Intel MSR device /dev/cpu/0/msr not available (load the msr module)".to_string(),
        );
    }
    let file = match open_msr(0) {
        Ok(f) => f,
        Err(MsrError::Permission(msg)) => return MsrStatus::NoPermission(msg),
        Err(MsrError::NoDevice(msg)) | Err(MsrError::Unsupported(msg)) => {
            return MsrStatus::Unsupported(msg)
        }
        Err(MsrError::Locked(msg)) | Err(MsrError::Io(msg)) => return MsrStatus::Locked(msg),
    };
    let current = match read_domain_offset(&file, VOLTAGE_DOMAINS[0]) {
        Ok(v) => v,
        Err(MsrError::Permission(msg)) => return MsrStatus::NoPermission(msg),
        Err(MsrError::Locked(msg)) => return MsrStatus::Locked(msg),
        Err(err) => return MsrStatus::Unsupported(err.to_string()),
    };
    match write_domain_offset(&file, VOLTAGE_DOMAINS[0], current) {
        Ok(()) => MsrStatus::Available,
        Err(MsrError::Locked(msg)) => MsrStatus::Locked(msg),
        Err(MsrError::Permission(msg)) => MsrStatus::NoPermission(msg),
        Err(err) => MsrStatus::Unsupported(err.to_string()),
    }
}

/// Reads current CPU core/cache offsets (mV) from CPU 0. Requires root.
pub fn read_offsets() -> Result<(i32, i32), MsrError> {
    let file = open_msr(0)?;
    let core = read_domain_offset(&file, VOLTAGE_DOMAINS[0])?;
    let cache = read_domain_offset(&file, VOLTAGE_DOMAINS[1])?;
    Ok((core, cache))
}

/// Applies an undervolt offset (clamped to -70..=0 mV) to all online CPUs and
/// verifies the readback. Rolls back on any failure. Requires root.
pub fn apply_undervolt(mv: i32) -> Result<(), MsrError> {
    enable_msr_writes();
    if !(MIN_UNDERVOLT_MV..=MAX_UNDERVOLT_MV).contains(&mv) {
        return Err(MsrError::Unsupported(format!(
            "Undervolt offset {} mV is outside the safe range ({}..={} mV)",
            mv, MIN_UNDERVOLT_MV, MAX_UNDERVOLT_MV
        )));
    }
    let ids = cpu_ids();
    if ids.is_empty() {
        return Err(MsrError::NoDevice(
            "/dev/cpu/*/msr not found (load the msr module)".to_string(),
        ));
    }

    let mut applied: Vec<(u32, Vec<(u8, i32)>)> = Vec::new();
    for cpu in ids {
        if !crate::backend::hardware::is_cpu_online(cpu as usize) {
            continue;
        }
        let file = match open_msr(cpu) {
            Ok(f) => f,
            Err(MsrError::Permission(msg)) => return Err(MsrError::Permission(msg)),
            Err(_) => continue,
        };
        let mut previous = Vec::new();
        for domain in VOLTAGE_DOMAINS {
            let old = match read_domain_offset(&file, domain) {
                Ok(v) => v,
                Err(err) => {
                    rollback(&applied);
                    return Err(err);
                }
            };
            previous.push((domain, old));
            if let Err(err) = write_domain_offset(&file, domain, mv) {
                rollback(&applied);
                let _ = write_domain_offset(&file, domain, old);
                return Err(err);
            }
        }
        applied.push((cpu, previous));
    }

    if applied.is_empty() {
        return Err(MsrError::NoDevice(
            "No writable /dev/cpu/*/msr devices found".to_string(),
        ));
    }
    Ok(())
}

fn rollback(applied: &[(u32, Vec<(u8, i32)>)]) {
    for (cpu, offsets) in applied {
        if let Ok(file) = open_msr(*cpu) {
            for (domain, old) in offsets {
                let _ = write_domain_offset(&file, *domain, *old);
            }
        }
    }
}

pub fn reset_undervolt() -> Result<(), MsrError> {
    apply_undervolt(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_voltage_offsets() {
        for mv in [0, -5, -10, -25, -50, -70] {
            let encoded = encode_offset(mv);
            assert_eq!(decode_offset(encoded), mv, "offset {} mV", mv);
        }
    }

    #[test]
    fn rejects_out_of_range_offsets() {
        assert!(matches!(
            apply_undervolt(-75),
            Err(MsrError::Unsupported(_))
        ));
        assert!(matches!(
            apply_undervolt(5),
            Err(MsrError::Unsupported(_))
        ));
    }

    #[test]
    fn status_keys_distinguish_permission_from_unsupported() {
        assert_eq!(MsrStatus::Available.as_key(), "available");
        assert_eq!(MsrStatus::Locked("locked".into()).as_key(), "locked");
        assert_eq!(MsrStatus::Unsupported("no".into()).as_key(), "unsupported");
        assert_eq!(MsrStatus::NoPermission("root".into()).as_key(), "permission");
    }
}
