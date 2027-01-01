use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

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
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Failed to run {}: {}", program, e))?;
    let (status, stdout, stderr) = run_child_streaming(child, Duration::from_secs(10), |_| {})
        .map_err(|e| e.message())?;
    let stdout = stdout.trim().to_string();
    if !status.success() {
        return Err(if stderr.is_empty() {
            format!("{} exited with {}", program, status)
        } else {
            stderr
        });
    }
    Ok(stdout)
}

/// Streams stdout lines from `child` through `on_line`, enforces `timeout`,
/// and kills the child if it exceeds the deadline (preventing permanent hangs).
fn run_child_streaming(
    mut child: Child,
    timeout: Duration,
    mut on_line: impl FnMut(&str),
) -> Result<(std::process::ExitStatus, String, String), ExecError> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ExecError::Failed("Failed to capture child stdout.".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ExecError::Failed("Failed to capture child stderr.".to_string()))?;

    let (tx, rx) = mpsc::channel::<String>();
    let stdout_thread = thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });

    let (err_tx, err_rx) = mpsc::channel::<String>();
    let stderr_thread = thread::spawn(move || {
        let mut buf = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut buf);
        let _ = err_tx.send(buf);
    });

    let start = Instant::now();
    let mut collected_stdout = String::new();
    let status;

    loop {
        while let Ok(line) = rx.try_recv() {
            on_line(&line);
            collected_stdout.push_str(&line);
            collected_stdout.push('\n');
        }

        if let Some(st) = child
            .try_wait()
            .map_err(|e| ExecError::Failed(format!("Failed waiting for command: {}", e)))?
        {
            status = st;
            break;
        }

        if start.elapsed() >= timeout {
            let pid = child.id();
            let group_kill_ok = Command::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", pid)])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !group_kill_ok {
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", pid)])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = child.kill();
            let _ = child.try_wait();
            thread::spawn(move || {
                let _ = child.wait();
            });
            drop(stdout_thread);
            drop(stderr_thread);
            return Err(ExecError::Failed(format!(
                "Command timed out after {}s (authentication agent may be unresponsive).",
                timeout.as_secs()
            )));
        }

        thread::sleep(Duration::from_millis(40));
    }

    let drain_deadline = Instant::now() + Duration::from_millis(500);
    loop {
        let remaining = drain_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok(line) => {
                on_line(&line);
                collected_stdout.push_str(&line);
                collected_stdout.push('\n');
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => break,
        }
    }
    drop(stdout_thread);
    let collected_stderr = err_rx
        .recv_timeout(Duration::from_millis(500))
        .unwrap_or_default()
        .trim()
        .to_string();
    drop(stderr_thread);

    Ok((status, collected_stdout, collected_stderr))
}

/// Returns true when a Polkit authentication agent process is running in the
/// user's session (GNOME Shell, polkit-gnome, KDE, hyprpolkitagent, lxpolkit,
/// xfce-polkit, mate-polkit, lxqt-policykit, ...). Without an agent, `pkexec`
/// cannot prompt and would hang until timeout, so callers should fall back to
/// the one-time sudo password dialog immediately.
pub fn is_polkit_agent_cmdline(cmdline: &str) -> bool {
    let lower = cmdline.to_lowercase();
    if lower.contains("polkitd")
        || lower.contains("polkit-agent-helper")
        || lower.contains("pkexec")
    {
        return false;
    }
    [
        "authentication-agent",
        "polkit-agent",
        "hyprpolkitagent",
        "lxpolkit",
        "xfce-polkit",
        "mate-polkit",
        "lxqt-policykit",
        "polkit-kde",
        "polkit-gnome",
        "ukui-polkit",
        "gnome-shell",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn polkit_agent_available() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid_str = name.to_string_lossy();
        if !pid_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(cmdline) = fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let cmdline = String::from_utf8_lossy(&cmdline).replace('\0', " ");
        if is_polkit_agent_cmdline(&cmdline) {
            return true;
        }
    }
    false
}

/// Executes a shell script with elevated privileges using `pkexec` (Polkit)
/// when not already running as root, streaming stdout lines with a strict timeout.
pub fn execute_privileged_streaming(
    script: &str,
    mut on_line: impl FnMut(&str),
) -> Result<String, ExecError> {
    if script.trim().is_empty() {
        return Ok(String::new());
    }

    if is_root() {
        let child = Command::new("sh")
            .arg("-c")
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| ExecError::Failed(format!("Failed to spawn shell: {}", e)))?;
        let (status, stdout, stderr) =
            run_child_streaming(child, Duration::from_secs(120), &mut on_line)?;
        if !status.success() {
            return Err(ExecError::Failed(if stderr.is_empty() {
                format!("Execution failed with status {}", status)
            } else {
                stderr
            }));
        }
        return Ok(stdout);
    }

    if !polkit_agent_available() {
        return Err(ExecError::NoPolkitAgent);
    }

    let child = Command::new("pkexec")
        .arg("sh")
        .arg("-c")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|_| ExecError::NoPolkitAgent)?;

    let (status, stdout, stderr) =
        run_child_streaming(child, Duration::from_secs(180), &mut on_line)?;

    if !status.success() {
        let lower = stderr.to_lowercase();
        if lower.contains("no authentication agent")
            || lower.contains("no session for cookie")
            || lower.contains("cannot get connection to")
            || (lower.contains("not authorized") && lower.contains("polkit"))
            || (status.code() == Some(127) && stderr.is_empty())
        {
            return Err(ExecError::NoPolkitAgent);
        }
        if status.code() == Some(126) || status.code() == Some(127) {
            return Err(ExecError::AuthCancelled(if stderr.is_empty() {
                "Authentication cancelled or denied.".to_string()
            } else {
                stderr
            }));
        }
        return Err(ExecError::Failed(if stderr.is_empty() {
            format!("Execution failed with status {}", status)
        } else {
            stderr
        }));
    }

    Ok(stdout)
}

/// Executes a shell script with elevated privileges using `pkexec` (Polkit)
/// when not already running as root. If no Polkit agent is available in the
/// desktop session, returns `ExecError::NoPolkitAgent` so the caller can
/// fall back to a one-time sudo prompt.
pub fn execute_privileged(script: &str) -> Result<String, ExecError> {
    execute_privileged_streaming(script, |_| {})
}

/// Executes a shell script via `sudo -S` streaming stdout lines with a strict timeout.
pub fn execute_with_sudo_streaming(
    password: &str,
    script: &str,
    mut on_line: impl FnMut(&str),
) -> Result<String, ExecError> {
    if script.trim().is_empty() {
        return Ok(String::new());
    }

    let mut child = Command::new("sudo")
        .args(["-S", "-p", "", "sh", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| ExecError::Failed(format!("Failed to launch sudo: {}", e)))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{}", password);
    }

    let (status, stdout, stderr) =
        run_child_streaming(child, Duration::from_secs(120), &mut on_line)?;

    if !status.success() {
        let lower = stderr.to_lowercase();
        if lower.contains("incorrect password") || lower.contains("sorry, try again") {
            return Err(ExecError::AuthCancelled(
                "Incorrect administrator password.".to_string(),
            ));
        }
        return Err(ExecError::Failed(if stderr.is_empty() {
            format!("sudo exited with status {}", status)
        } else {
            stderr
        }));
    }

    Ok(stdout)
}

/// Executes a shell script via `sudo -S` using a one-time password provided by
/// the user. The password is written directly to stdin and never stored.
pub fn execute_with_sudo(password: &str, script: &str) -> Result<String, ExecError> {
    execute_with_sudo_streaming(password, script, |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_polkit_agent_cmdlines() {
        assert!(is_polkit_agent_cmdline(
            "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1"
        ));
        assert!(is_polkit_agent_cmdline("/usr/libexec/hyprpolkitagent"));
        assert!(is_polkit_agent_cmdline(
            "/usr/bin/lxqt-policykit-agent --display :0"
        ));
        assert!(is_polkit_agent_cmdline("/usr/bin/gnome-shell"));
        assert!(!is_polkit_agent_cmdline(
            "/usr/lib/polkit-1/polkitd --no-debug --log-level=notice"
        ));
        assert!(!is_polkit_agent_cmdline(
            "/usr/libexec/polkit-agent-helper-1"
        ));
        assert!(!is_polkit_agent_cmdline("/usr/bin/niri --session"));
        assert!(!is_polkit_agent_cmdline(""));
    }

    #[test]
    fn run_child_streaming_kills_hung_process_group_before_timeout() {
        let child = Command::new("sh")
            .args(["-c", "sleep 30 & wait"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("spawn test child");
        let started = Instant::now();
        let err = run_child_streaming(child, Duration::from_millis(150), |_| {})
            .expect_err("must time out");
        assert!(matches!(err, ExecError::Failed(ref m) if m.contains("timed out")));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timeout path must not block on child stdout/stderr or reaping"
        );
    }

    #[test]
    fn run_child_streaming_does_not_hang_when_grandchild_holds_pipes() {
        let child = Command::new("sh")
            .args(["-c", "sleep 5 &"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("spawn test child");
        let started = Instant::now();
        let (status, _, _) =
            run_child_streaming(child, Duration::from_secs(5), |_| {}).expect("child exits");
        assert!(status.success());
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "exited child with pipe-holding grandchild must not block on thread joins"
        );
    }
}
