use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub enum ExecError {
    /// Polkit has no active authentication agent in this desktop session (common on Niri/Hyprland/Sway).
    NoPolkitAgent,
    AuthCancelled(String),
    Failed(String),
}

impl ExecError {
    pub fn message(&self) -> String {
        match self {
            ExecError::NoPolkitAgent => {
                "No Polkit authentication agent is running in this session.".to_string()
            }
            ExecError::AuthCancelled(msg) => msg.clone(),
            ExecError::Failed(msg) => msg.clone(),
        }
    }
}

/// Checks whether the current process is already running as root (UID 0).
pub fn is_root() -> bool {
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(euid) = rest.split_whitespace().nth(1) {
                    return euid == "0";
                }
            }
        }
    }
    false
}

/// Runs a non-privileged command (e.g., `powerprofilesctl set balanced`).
pub fn execute_command(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to run {}: {}", program, e))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("{} exited with {}", program, output.status)
        } else {
            stderr
        });
    }
    Ok(stdout)
}

/// Executes a shell script with elevated privileges using `pkexec` (Polkit)
/// when not already running as root. If no Polkit agent is available in the
/// desktop session, returns `ExecError::NoPolkitAgent` so the caller can
/// fall back to a one-time sudo prompt.
pub fn execute_privileged(script: &str) -> Result<String, ExecError> {
    if script.trim().is_empty() {
        return Ok(String::new());
    }

    if is_root() {
        let output = Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .map_err(|e| ExecError::Failed(format!("Failed to spawn shell: {}", e)))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(ExecError::Failed(if stderr.is_empty() {
                format!("Execution failed with status {}", output.status)
            } else {
                stderr
            }));
        }
        return Ok(stdout);
    }

    let output = Command::new("pkexec")
        .arg("sh")
        .arg("-c")
        .arg(script)
        .output()
        .map_err(|_| ExecError::NoPolkitAgent)?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let lower = stderr.to_lowercase();
        if lower.contains("no authentication agent")
            || lower.contains("no session for cookie")
            || lower.contains("cannot get connection to")
            || lower.contains("not authorized") && lower.contains("polkit")
            || (output.status.code() == Some(127) && stderr.is_empty())
        {
            return Err(ExecError::NoPolkitAgent);
        }
        if output.status.code() == Some(126) || output.status.code() == Some(127) {
            return Err(ExecError::AuthCancelled(if stderr.is_empty() {
                "Authentication cancelled or denied.".to_string()
            } else {
                stderr
            }));
        }
        return Err(ExecError::Failed(if stderr.is_empty() {
            format!("Execution failed with status {}", output.status)
        } else {
            stderr
        }));
    }

    Ok(stdout)
}

/// Executes a shell script via `sudo -S` using a one-time password provided by
/// the user. The password is written directly to stdin and never stored.
pub fn execute_with_sudo(password: &str, script: &str) -> Result<String, ExecError> {
    if script.trim().is_empty() {
        return Ok(String::new());
    }

    let mut child = Command::new("sudo")
        .args(["-S", "-p", "", "sh", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ExecError::Failed(format!("Failed to launch sudo: {}", e)))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{}", password);
    }

    let output = child
        .wait_with_output()
        .map_err(|e| ExecError::Failed(format!("Failed waiting for sudo: {}", e)))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let lower = stderr.to_lowercase();
        if lower.contains("incorrect password") || lower.contains("sorry, try again") {
            return Err(ExecError::AuthCancelled(
                "Incorrect administrator password.".to_string(),
            ));
        }
        return Err(ExecError::Failed(if stderr.is_empty() {
            format!("sudo exited with status {}", output.status)
        } else {
            stderr
        }));
    }

    Ok(stdout)
}
