use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dbus::arg::{PropMap, RefArg, Variant};
use dbus::blocking::Connection;
use dbus::{Message, MessageType};

use super::watchdog::{ProcessAlert, ThermalAlert};

const NOTIFICATIONS_DEST: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
const APP_NAME: &str = "Power Axiom";
const APP_ICON: &str = "pwraxiom";
const NOTIFICATION_TIMEOUT_MS: i32 = 15_000;

type PendingMap = HashMap<u32, (Option<(u32, String)>, String)>;

#[derive(Debug, Clone)]
pub struct NotificationRequest {
    pub summary: String,
    pub body: String,
    pub pid: Option<(u32, String)>,
    pub urgency: u8,
}

/// Sends desktop notifications directly over D-Bus (bypassing the broken
/// `notify-send` binary on some systems) and listens for action buttons such as
/// "Kill Process" and "Ignore".
pub struct NotificationHub {
    tx: Sender<NotificationRequest>,
}

impl NotificationHub {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let mute_until = Arc::new(AtomicU64::new(0));
        let _ = std::thread::Builder::new()
            .name("pwraxiom-notify".into())
            .spawn(move || run_hub(rx, mute_until));
        Self { tx }
    }

    pub fn notify(&self, request: NotificationRequest) {
        let _ = self.tx.send(request);
    }

    pub fn notify_process_alert(&self, alert: &ProcessAlert) {
        self.notify(super::watchdog::process_alert_notification(alert));
    }

    pub fn notify_thermal_alert(&self, alert: &ThermalAlert) {
        self.notify(super::watchdog::thermal_alert_notification(alert));
    }
}

fn connect_session() -> Result<Connection, dbus::Error> {
    match Connection::new_session() {
        Ok(conn) => Ok(conn),
        Err(err) => {
            if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
                let address = format!("unix:path={}/bus", std::path::PathBuf::from(runtime).display());
                if let Ok(conn) = Connection::new_address(&address) {
                    return Ok(conn);
                }
            }
            Err(err)
        }
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_muted(mute_until: &AtomicU64, now: u64) -> bool {
    now < mute_until.load(Ordering::Relaxed)
}

fn build_actions(has_pid: bool) -> Vec<&'static str> {
    if has_pid {
        vec![
            "kill",
            "Kill Process",
            "ignore",
            "Ignore",
            "mute",
            "Mute 1h",
        ]
    } else {
        vec!["ignore", "Ignore", "mute", "Mute 1h"]
    }
}

fn run_hub(rx: Receiver<NotificationRequest>, mute_until: Arc<AtomicU64>) {
    let conn = match connect_session() {
        Ok(conn) => conn,
        Err(err) => {
            let msg = format!(
                "D-Bus session bus unavailable; desktop notifications disabled: {}",
                err
            );
            eprintln!("[pwraxiom-daemon] {}", msg);
            super::error_log::record("Notification", &msg);
            return;
        }
    };

    let _ = conn.add_match_no_cb(
        "type='signal',interface='org.freedesktop.Notifications',member='ActionInvoked'",
    );
    let _ = conn.add_match_no_cb(
        "type='signal',interface='org.freedesktop.Notifications',member='NotificationClosed'",
    );

    let mut pending: PendingMap = HashMap::new();
    loop {
        while let Ok(request) = rx.try_recv() {
            if is_muted(&mute_until, now_unix_secs()) {
                println!(
                    "[pwraxiom-daemon] Notification suppressed (muted): {}",
                    request.summary
                );
                continue;
            }
            if let Some(id) = send_notify(&conn, &request) {
                pending.insert(id, (request.pid, request.summary));
            }
        }
        match conn
            .channel()
            .blocking_pop_message(Duration::from_millis(120))
        {
            Ok(Some(msg)) => handle_incoming(&msg, &mut pending, &mute_until),
            Ok(None) => {}
            Err(_) => break,
        }
    }
}

fn send_notify(conn: &Connection, request: &NotificationRequest) -> Option<u32> {
    let mut hints: PropMap = HashMap::new();
    hints.insert(
        "urgency".to_string(),
        Variant(Box::new(request.urgency) as Box<dyn RefArg>),
    );

    let actions = build_actions(request.pid.is_some());

    let proxy = conn.with_proxy(
        NOTIFICATIONS_DEST,
        NOTIFICATIONS_PATH,
        Duration::from_secs(3),
    );
    let result: Result<(u32,), dbus::Error> = proxy.method_call(
        NOTIFICATIONS_DEST,
        "Notify",
        (
            APP_NAME,
            0u32,
            APP_ICON,
            request.summary.as_str(),
            request.body.as_str(),
            actions,
            hints,
            NOTIFICATION_TIMEOUT_MS,
        ),
    );

    match result {
        Ok((id,)) => Some(id),
        Err(err) => {
            let msg = format!("Failed to send desktop notification: {}", err);
            eprintln!("[pwraxiom-daemon] {}", msg);
            super::error_log::record("Notification", &msg);
            None
        }
    }
}

fn handle_incoming(msg: &Message, pending: &mut PendingMap, mute_until: &AtomicU64) {
    if msg.msg_type() != MessageType::Signal {
        return;
    }
    let Some(interface) = msg.interface() else {
        return;
    };
    if &*interface != NOTIFICATIONS_DEST {
        return;
    }
    let Some(member) = msg.member() else {
        return;
    };
    match &*member {
        "ActionInvoked" => {
            let (Some(id), Some(action)) = msg.get2::<u32, &str>() else {
                return;
            };
            match action {
                "kill" => {
                    if let Some((Some((pid, name)), summary)) = pending.get(&id) {
                        println!(
                            "[pwraxiom-daemon] Kill Process requested for '{}' (PID {}) — {}",
                            name, pid, summary
                        );
                        if !kill_process(*pid, name) {
                            let msg = format!(
                                "Could not terminate '{}' (PID {})",
                                name, pid
                            );
                            eprintln!("[pwraxiom-daemon] {}", msg);
                            super::error_log::record("Guardian", &msg);
                        }
                    }
                }
                "ignore" => {
                    if let Some((_, summary)) = pending.get(&id) {
                        println!("[pwraxiom-daemon] Alert ignored by user: {}", summary);
                    }
                }
                "mute" => {
                    let until = now_unix_secs().saturating_add(3600);
                    mute_until.store(until, Ordering::Relaxed);
                    println!(
                        "[pwraxiom-daemon] Notifications muted for 1 hour (until epoch {}).",
                        until
                    );
                }
                _ => {}
            }
        }
        "NotificationClosed" => {
            if let (Some(id), Some(_reason)) = msg.get2::<u32, u32>() {
                pending.remove(&id);
            }
        }
        _ => {}
    }
}

fn name_matches_comm(expected_name: &str, comm: &str) -> bool {
    if expected_name.is_empty() || comm.is_empty() {
        return false;
    }
    let expected = expected_name.to_lowercase();
    let comm = comm.to_lowercase();
    expected == comm || expected.contains(&comm) || comm.contains(&expected)
}

fn kill_process(pid: u32, expected_name: &str) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    let comm = match std::fs::read_to_string(format!("/proc/{}/comm", pid)) {
        Ok(c) => c.trim().to_string(),
        Err(_) => {
            eprintln!("[pwraxiom-daemon] PID {} is no longer running", pid);
            return false;
        }
    };
    if !name_matches_comm(expected_name, &comm) {
        eprintln!(
            "[pwraxiom-daemon] Refusing to kill PID {}: process is '{}', expected '{}'",
            pid, comm, expected_name
        );
        return false;
    }
    match Command::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .status()
    {
        Ok(status) if status.success() => {
            println!(
                "[pwraxiom-daemon] Sent SIGTERM to '{}' (PID {}) after user request.",
                comm, pid
            );
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_actions_with_mute_for_all_and_kill_for_processes() {
        let process_actions = build_actions(true);
        assert!(process_actions.contains(&"kill"));
        assert!(process_actions.contains(&"ignore"));
        assert!(process_actions.contains(&"mute"));
        let thermal_actions = build_actions(false);
        assert!(!thermal_actions.contains(&"kill"));
        assert!(thermal_actions.contains(&"ignore"));
        assert!(thermal_actions.contains(&"mute"));
    }

    #[test]
    fn mute_window_expires_after_one_hour() {
        let mute_until = AtomicU64::new(1_000);
        assert!(is_muted(&mute_until, 999));
        assert!(!is_muted(&mute_until, 1_000));
        assert!(!is_muted(&mute_until, 1_001));
    }

    #[test]
    fn matches_process_names_against_comm() {
        assert!(name_matches_comm("blender", "blender"));
        assert!(name_matches_comm("Blender", "blender"));
        assert!(name_matches_comm("/usr/bin/blender", "blender"));
        assert!(name_matches_comm("Web (Content)", "web (content)"));
        assert!(!name_matches_comm("blender", "firefox"));
        assert!(!name_matches_comm("", "firefox"));
        assert!(!name_matches_comm("firefox", ""));
    }
}
