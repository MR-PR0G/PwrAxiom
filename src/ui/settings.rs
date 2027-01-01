use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CssProvider, Expander, GestureClick, Image, Label, Orientation,
    PasswordEntry, PolicyType, ProgressBar, ScrolledWindow, Switch, Window,
};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use crate::backend::{error_log, usage_history, ApplyError, BackendManager};
use crate::config;
use crate::ui::widgets::{AxiomSlider, ChoiceSlider};

pub type StdBox<T> = std::boxed::Box<T>;
pub type DialogFn = StdBox<dyn Fn(Option<&Window>, &str, &str)>;

pub const APP_NAME: &str = "Power Axiom";
pub const AUTHOR: &str = "Mr.Prog";
pub const PROJECT_DESCRIPTION: &str =
    "Hardware performance and power management utility for Linux built with Rust and GTK4.";
pub const GITHUB_URL: &str = "https://github.com/MR-PR0G/PwrAxiom";

const GAP_SMALL: i32 = 8;
const GAP_LARGE: i32 = 12;

#[derive(Serialize, Deserialize, Debug, Clone)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
}

pub struct ThemeColor {
    pub name: &'static str,
    pub color: &'static str,
}

pub const THEME_COLORS: [ThemeColor; 12] = [
    ThemeColor { name: "Axiom Teal", color: "#2dd4bf" },
    ThemeColor { name: "Amber", color: "#ffaa00" },
    ThemeColor { name: "Emerald", color: "#00ff99" },
    ThemeColor { name: "Crimson Blaze", color: "#ff3366" },
    ThemeColor { name: "Amethyst", color: "#b030ff" },
    ThemeColor { name: "Frost White", color: "#ffffff" },
    ThemeColor { name: "Neon Orchid", color: "#e056fd" },
    ThemeColor { name: "Coral Sunset", color: "#ff7675" },
    ThemeColor { name: "Ruby", color: "#ff003c" },
    ThemeColor { name: "Cobalt", color: "#0984e3" },
    ThemeColor { name: "Mint", color: "#2ed573" },
    ThemeColor { name: "Crimson", color: "#d63031" },
];

thread_local! {
    static THEME_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
}

pub fn apply_theme_mode(mode: &str) {
    let is_light = mode == "light";
    for win in Window::list_toplevels() {
        if is_light {
            win.add_css_class("light-theme");
        } else {
            win.remove_css_class("light-theme");
        }
    }
    config::save_theme_mode(if is_light { "light" } else { "dark" });
}

pub fn apply_theme(base_color: &str) {
    let color = if config::is_valid_hex_color(base_color) {
        base_color.trim()
    } else {
        config::DEFAULT_THEME_COLOR
    };

    let (r, g, b) = config::parse_hex_rgb(color);
    let css = format!(
        "@define-color primary_color {0};\n@define-color secondary_color rgba({1}, {2}, {3}, 0.24);\n",
        color, r, g, b
    );

    if let Some(display) = gtk4::gdk::Display::default() {
        THEME_PROVIDER.with(|cell| {
            let mut slot = cell.borrow_mut();
            let provider = slot.get_or_insert_with(|| {
                let p = CssProvider::new();
                gtk4::style_context_add_provider_for_display(
                    &display,
                    &p,
                    gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                );
                p
            });
            provider.load_from_data(&css);
        });
    }

    config::save_theme(color);
    crate::ui::widgets::redraw_all_sliders();
}

pub fn load_saved_theme() {
    apply_theme(&config::load_theme());
    apply_theme_mode(&config::load_theme_mode());
}

fn is_daemon_active() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "pwraxiom-daemon.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn toggle_daemon(enable: bool) -> Result<(), String> {
    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status();
    let args = if enable {
        vec!["--user", "enable", "--now", "pwraxiom-daemon.service"]
    } else {
        vec!["--user", "disable", "--now", "pwraxiom-daemon.service"]
    };
    let out = Command::new("systemctl")
        .args(&args)
        .output()
        .map_err(|e| format!("Failed to invoke systemctl: {}", e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "systemctl command failed.".to_string()
        } else {
            stderr
        });
    }
    Ok(())
}

fn command_exists(tool: &str) -> bool {
    if Command::new("which")
        .arg(tool)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        return true;
    }

    for dir in ["/usr/local/bin", "/usr/sbin", "/sbin", "/usr/bin"] {
        let path = format!("{}/{}", dir, tool);
        if std::path::Path::new(&path).exists() {
            return true;
        }
    }

    false
}

fn install_hint_for_missing(missing: &[&str]) -> String {
    if missing.is_empty() {
        return "All recommended tools are installed.".to_string();
    }
    format!(
        "Missing tools: {}\n\nRe-run the installer to install and wire them cleanly:\n\ncd /home/alfred/Projects/linuxControl/pwraxiom\nsudo ./installer.sh",
        missing.join(", ")
    )
}

fn create_row(label_text: &str, widget: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, GAP_SMALL);
    row.add_css_class("settings-row-layout");
    let lbl = Label::builder()
        .label(label_text)
        .css_classes(["custom-row-title"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    row.append(&lbl);
    row.append(widget);
    row
}

fn build_card_container(title_text: &str) -> GtkBox {
    let container = GtkBox::new(Orientation::Vertical, 8);
    container.add_css_class("theme-section-container");

    let title_lbl = Label::builder()
        .label(title_text.to_uppercase())
        .css_classes(["cpu-brand"])
        .halign(Align::Start)
        .build();

    container.append(&title_lbl);
    container
}

fn is_remote_newer(remote: &str, local: &str) -> bool {
    let r_parts: Vec<u32> = remote.split('.').map(|s| s.parse().unwrap_or(0)).collect();
    let l_parts: Vec<u32> = local.split('.').map(|s| s.parse().unwrap_or(0)).collect();

    for i in 0..std::cmp::max(r_parts.len(), l_parts.len()) {
        let r_val = r_parts.get(i).cloned().unwrap_or(0);
        let l_val = l_parts.get(i).cloned().unwrap_or(0);
        if r_val > l_val {
            return true;
        }
        if r_val < l_val {
            return false;
        }
    }
    false
}

fn open_restore_sudo_dialog(
    parent_win: Option<Window>,
    dialog_fn: Rc<DialogFn>,
    reason: &str,
) {
    let dialog = Window::builder()
        .title("Restore Baseline")
        .modal(true)
        .default_width(420)
        .default_height(240)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(ref parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let vbox = GtkBox::new(Orientation::Vertical, 12);
    vbox.set_margin_top(24);
    vbox.set_margin_bottom(24);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);
    vbox.set_valign(Align::Center);
    vbox.set_halign(Align::Center);

    let title_lbl = Label::builder()
        .label("Restore Baseline")
        .css_classes(["auth-title"])
        .build();
    let desc_lbl = Label::builder()
        .label(reason)
        .css_classes(["auth-desc"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .build();

    let pwd_entry = PasswordEntry::builder()
        .placeholder_text("One-time sudo password")
        .css_classes(["auth-entry"])
        .width_request(300)
        .build();
    pwd_entry.set_alignment(0.5);

    let btn_row = GtkBox::new(Orientation::Horizontal, 12);
    btn_row.set_halign(Align::Center);
    let cancel_btn = Button::with_label("Cancel");
    cancel_btn.add_css_class("git-btn");
    let restore_btn = Button::with_label("Restore");
    restore_btn.add_css_class("boost-btn-style");

    cancel_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    restore_btn.connect_clicked(clone!(
        @weak dialog, @weak pwd_entry, @strong dialog_fn, @strong parent_win => move |_| {
            let pwd = pwd_entry.text().to_string();
            if pwd.is_empty() {
                return;
            }
            pwd_entry.set_text("");
            dialog.close();
            start_restore_async(parent_win.clone(), dialog_fn.clone(), Some(pwd));
        }
    ));

    pwd_entry.connect_activate(clone!(@weak restore_btn => move |_| {
        restore_btn.activate();
    }));

    btn_row.append(&cancel_btn);
    btn_row.append(&restore_btn);
    vbox.append(&title_lbl);
    vbox.append(&desc_lbl);
    vbox.append(&pwd_entry);
    vbox.append(&btn_row);
    dialog.set_child(Some(&vbox));
    dialog.present();
    pwd_entry.grab_focus();
}

fn start_restore_async(
    parent_win: Option<Window>,
    dialog_fn: Rc<DialogFn>,
    sudo_password: Option<String>,
) {
    let dialog = Window::builder()
        .title("Restoring Baseline")
        .modal(true)
        .default_width(400)
        .default_height(190)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(ref parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let vbox = GtkBox::new(Orientation::Vertical, 12);
    vbox.set_margin_top(24);
    vbox.set_margin_bottom(24);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);
    vbox.set_valign(Align::Center);
    vbox.set_halign(Align::Center);

    let status_lbl = Label::builder()
        .label("Restoring saved system baseline...")
        .css_classes(["auth-title"])
        .build();
    let progress_bar = ProgressBar::builder()
        .css_classes(["mem-bar"])
        .hexpand(true)
        .width_request(320)
        .build();
    progress_bar.pulse();

    vbox.append(&status_lbl);
    vbox.append(&progress_bar);
    dialog.set_child(Some(&vbox));
    dialog.present();

    let (tx, rx) =
        std::sync::mpsc::channel::<Result<crate::backend::ApplyReport, ApplyError>>();
    std::thread::spawn(move || {
        let res = crate::backend::profiles::ProfileRegistry::restore_baseline(
            sudo_password.as_deref(),
        );
        drop(sudo_password);
        let _ = tx.send(res);
    });

    glib::timeout_add_local(
        Duration::from_millis(80),
        clone!(
            @weak dialog, @weak progress_bar, @strong parent_win, @strong dialog_fn
            => @default-return glib::ControlFlow::Break, move || {
                match rx.try_recv() {
                    Ok(res) => {
                        dialog.close();
                        match res {
                            Ok(report) => {
                                (*dialog_fn)(
                                    parent_win.as_ref(),
                                    "Baseline Restored",
                                    &report.summary(),
                                );
                            }
                            Err(ApplyError::NeedsSudoPassword(msg)) => {
                                open_restore_sudo_dialog(
                                    parent_win.clone(),
                                    dialog_fn.clone(),
                                    &msg,
                                );
                            }
                            Err(ApplyError::Conflict { message, .. }) => {
                                (*dialog_fn)(
                                    parent_win.as_ref(),
                                    "Conflicting Service",
                                    &message,
                                );
                            }
                            Err(ApplyError::Failed(msg)) => {
                                let lower = msg.to_ascii_lowercase();
                                if lower.contains("timed out")
                                    || lower.contains("password")
                                    || lower.contains("authentication")
                                    || lower.contains("authoriz")
                                {
                                    open_restore_sudo_dialog(
                                        parent_win.clone(),
                                        dialog_fn.clone(),
                                        &msg,
                                    );
                                } else {
                                    (*dialog_fn)(
                                        parent_win.as_ref(),
                                        "Restore Failed",
                                        &msg,
                                    );
                                }
                            }
                        }
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        progress_bar.pulse();
                        glib::ControlFlow::Continue
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        dialog.close();
                        let msg = "Background worker terminated unexpectedly during baseline restore.";
                        error_log::record("Restore", msg);
                        (*dialog_fn)(
                            parent_win.as_ref(),
                            "Restore Failed",
                            msg,
                        );
                        glib::ControlFlow::Break
                    }
                }
            }
        ),
    );
}

/// Opens the redesigned, crisp Settings modal popup.
fn copy_to_clipboard(text: &str) {
    if let Some(display) = gtk4::gdk::Display::default() {
        display.clipboard().set_text(text);
    }
}

fn error_row_box(entry: &error_log::ErrorEntry, compact: bool) -> GtkBox {
    let row = GtkBox::new(Orientation::Vertical, 3);
    row.add_css_class(if compact {
        "error-row-compact"
    } else {
        "error-row"
    });
    let meta = GtkBox::new(Orientation::Horizontal, 6);
    let src = Label::builder()
        .label(&entry.source)
        .css_classes(["error-source-badge"])
        .halign(Align::Start)
        .build();
    let time = Label::builder()
        .label(error_log::relative_time(entry.timestamp))
        .css_classes(["auth-sub"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    meta.append(&src);
    meta.append(&time);
    if !compact {
        let copy_btn = Button::with_label("Copy");
        copy_btn.add_css_class("git-btn");
        copy_btn.add_css_class("error-copy-btn");
        let text = format!(
            "[{}] {}: {}",
            error_log::relative_time(entry.timestamp),
            entry.source,
            entry.message
        );
        copy_btn.connect_clicked(move |btn| {
            copy_to_clipboard(&text);
            btn.set_label("Copied");
            let btn_w = btn.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                if let Some(b) = btn_w.upgrade() {
                    b.set_label("Copy");
                }
            });
        });
        meta.append(&copy_btn);
    }
    row.append(&meta);
    let msg_text = if compact {
        let chars: Vec<char> = entry.message.chars().collect();
        if chars.len() > 140 {
            format!("{}…", chars[..140].iter().collect::<String>())
        } else {
            entry.message.clone()
        }
    } else {
        entry.message.clone()
    };
    let msg = Label::builder()
        .label(&msg_text)
        .css_classes(["error-row-message"])
        .halign(Align::Start)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .selectable(!compact)
        .xalign(0.0)
        .build();
    row.append(&msg);
    row
}

fn fill_errors_list(list: &GtkBox, entries: &[error_log::ErrorEntry], compact: bool) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    if entries.is_empty() {
        list.append(
            &Label::builder()
                .label("No errors recorded — everything is running cleanly.")
                .css_classes(["auth-sub"])
                .halign(Align::Start)
                .wrap(true)
                .build(),
        );
        return;
    }
    for entry in entries {
        list.append(&error_row_box(entry, compact));
    }
}

fn error_count_text(count: usize) -> String {
    if count == 0 {
        "No errors recorded".to_string()
    } else if count == 1 {
        "1 recorded error".to_string()
    } else {
        format!("{} recorded errors", count)
    }
}

fn open_errors_popup(parent: &Window, refresh_card: Rc<dyn Fn()>) {
    let popup = Window::builder()
        .title("Recent Errors — Power Axiom")
        .modal(true)
        .default_width(540)
        .default_height(330)
        .resizable(false)
        .build();
    popup.add_css_class("auth-win");
    popup.add_css_class("errors-popup");
    if config::load_theme_mode() == "light" {
        popup.add_css_class("light-theme");
    }
    popup.set_transient_for(Some(parent));
    popup.set_opacity(0.0);

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let header = GtkBox::new(Orientation::Horizontal, 8);
    let title = Label::builder()
        .label("RECENT ERRORS")
        .css_classes(["auth-title"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("git-btn");
    close_btn.connect_clicked(clone!(@weak popup => move |_| popup.close()));
    header.append(&title);
    header.append(&close_btn);

    let toolbar = GtkBox::new(Orientation::Horizontal, 8);
    let count_lbl = Label::builder()
        .label("")
        .css_classes(["error-count-label"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let copy_all_btn = Button::with_label("Copy All");
    copy_all_btn.add_css_class("git-btn");
    let clear_btn = Button::with_label("Clear All");
    clear_btn.add_css_class("git-btn");
    clear_btn.add_css_class("error-clear-btn");
    toolbar.append(&count_lbl);
    toolbar.append(&copy_all_btn);
    toolbar.append(&clear_btn);

    let list_box = GtkBox::new(Orientation::Vertical, 8);
    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&list_box)
        .build();

    let refresh_popup: Rc<dyn Fn()> = {
        let list_box = list_box.clone();
        let count_lbl = count_lbl.clone();
        let refresh_card = refresh_card.clone();
        Rc::new(move || {
            let entries = error_log::recent(100);
            let count = error_log::count();
            count_lbl.set_label(&error_count_text(count));
            if count > 0 {
                count_lbl.add_css_class("error-count-alert");
            } else {
                count_lbl.remove_css_class("error-count-alert");
            }
            fill_errors_list(&list_box, &entries, false);
            refresh_card();
        })
    };
    refresh_popup();

    copy_all_btn.connect_clicked(move |btn| {
        let entries = error_log::recent(100);
        let text = entries
            .iter()
            .map(|e| {
                format!(
                    "[{}] {}: {}",
                    error_log::relative_time(e.timestamp),
                    e.source,
                    e.message
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        copy_to_clipboard(&text);
        btn.set_label("Copied");
        let btn_w = btn.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(1200), move || {
            if let Some(b) = btn_w.upgrade() {
                b.set_label("Copy All");
            }
        });
    });

    {
        let refresh_popup = refresh_popup.clone();
        clear_btn.connect_clicked(move |_| {
            error_log::clear();
            refresh_popup();
        });
    }

    root.append(&header);
    root.append(&toolbar);
    root.append(&scroll);
    popup.set_child(Some(&root));
    popup.present();

    let step = Rc::new(Cell::new(0u32));
    glib::timeout_add_local(
        Duration::from_millis(16),
        clone!(@weak popup => @default-return glib::ControlFlow::Break, move || {
            let next = step.get() + 1;
            step.set(next);
            popup.set_opacity((next as f64 / 12.0).min(1.0));
            if next >= 12 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        }),
    );
}

fn local_day_key(timestamp: u64) -> Option<String> {
    glib::DateTime::from_unix_local(timestamp as i64)
        .ok()
        .and_then(|dt| dt.format("%Y-%m-%d").ok())
        .map(|s| s.to_string())
}

fn usage_day_label(timestamp: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let Some(key) = local_day_key(timestamp) else {
        return error_log::relative_time(timestamp);
    };
    if local_day_key(now).as_deref() == Some(key.as_str()) {
        return "Today".to_string();
    }
    if local_day_key(now.saturating_sub(86_400)).as_deref() == Some(key.as_str()) {
        return "Yesterday".to_string();
    }
    key
}

fn usage_entry_row(entry: &usage_history::UsageEntry) -> GtkBox {
    let row = GtkBox::new(Orientation::Vertical, 4);
    row.add_css_class("error-row");

    let meta = GtkBox::new(Orientation::Horizontal, 6);
    let app = Label::builder()
        .label(&entry.name)
        .css_classes(["usage-app-name"])
        .halign(Align::Start)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .hexpand(true)
        .build();
    let badge = Label::builder()
        .label(&entry.category)
        .css_classes(["error-source-badge"])
        .halign(Align::Start)
        .build();
    let pid_lbl = Label::builder()
        .label(format!("PID {}", entry.pid))
        .css_classes(["auth-sub"])
        .halign(Align::Start)
        .build();
    let time_lbl = Label::builder()
        .label(error_log::relative_time(entry.timestamp))
        .css_classes(["auth-sub"])
        .halign(Align::End)
        .build();
    meta.append(&app);
    meta.append(&badge);
    meta.append(&pid_lbl);
    meta.append(&time_lbl);
    row.append(&meta);

    let detail_row = GtkBox::new(Orientation::Horizontal, 8);
    let detail = Label::builder()
        .label(&entry.detail)
        .css_classes(["error-row-message"])
        .halign(Align::Start)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .hexpand(true)
        .xalign(0.0)
        .build();
    detail_row.append(&detail);

    let status = Label::builder()
        .label("")
        .css_classes(["auth-sub", "usage-action-status"])
        .halign(Align::End)
        .build();
    let running = usage_history::process_is_running(entry.pid, &entry.name);
    if running {
        let stop_btn = Button::with_label("Stop");
        stop_btn.add_css_class("git-btn");
        stop_btn.add_css_class("error-copy-btn");
        stop_btn.set_tooltip_text(Some("Send SIGTERM to this process"));
        let force_btn = Button::with_label("Force Kill");
        force_btn.add_css_class("git-btn");
        force_btn.add_css_class("error-copy-btn");
        force_btn.add_css_class("usage-kill-btn");
        force_btn.set_tooltip_text(Some("Send SIGKILL to this process"));
        let stop_w = stop_btn.downgrade();
        let force_w = force_btn.downgrade();
        for (btn, force) in [(&stop_btn, false), (&force_btn, true)] {
            let pid = entry.pid;
            let name = entry.name.clone();
            let status = status.clone();
            let btn_w = btn.downgrade();
            let stop_w = stop_w.clone();
            let force_w = force_w.clone();
            btn.connect_clicked(move |_| {
                match usage_history::stop_process(pid, &name, force) {
                    Ok(()) => {
                        status.set_label(if force {
                            "SIGKILL sent"
                        } else {
                            "SIGTERM sent"
                        });
                        if force {
                            if let Some(b) = stop_w.upgrade() {
                                b.set_sensitive(false);
                            }
                            if let Some(b) = force_w.upgrade() {
                                b.set_sensitive(false);
                            }
                        } else if let Some(b) = btn_w.upgrade() {
                            b.set_sensitive(false);
                        }
                    }
                    Err(err) => {
                        status.set_label("Action failed");
                        status.set_tooltip_text(Some(&err));
                        error_log::record("Guardian", &err);
                        if let Some(b) = btn_w.upgrade() {
                            b.set_sensitive(false);
                        }
                    }
                }
            });
        }
        detail_row.append(&status);
        detail_row.append(&stop_btn);
        detail_row.append(&force_btn);
    } else {
        let not_running = Label::builder()
            .label("Not running")
            .css_classes(["auth-sub", "usage-not-running"])
            .halign(Align::End)
            .build();
        detail_row.append(&not_running);
    }
    row.append(&detail_row);
    row
}

fn fill_usage_list(list: &GtkBox, entries: &[usage_history::UsageEntry]) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    if entries.is_empty() {
        list.append(
            &Label::builder()
                .label("No high-usage apps recorded yet. Guardian records CPU/RAM/GPU alerts and periodic top-3 snapshots while the Background Daemon is running.")
                .css_classes(["auth-sub"])
                .halign(Align::Start)
                .wrap(true)
                .build(),
        );
        return;
    }
    let mut last_day = String::new();
    for entry in entries {
        let day = usage_day_label(entry.timestamp);
        if day != last_day {
            let header = Label::builder()
                .label(&day)
                .css_classes(["usage-day-label"])
                .halign(Align::Start)
                .build();
            list.append(&header);
            last_day = day;
        }
        list.append(&usage_entry_row(entry));
    }
}

fn open_usage_history_popup(parent: &Window, refresh_card: Rc<dyn Fn()>) {
    let popup = Window::builder()
        .title("Recent High-Usage Apps — Power Axiom")
        .modal(true)
        .default_width(540)
        .default_height(330)
        .resizable(false)
        .build();
    popup.add_css_class("auth-win");
    popup.add_css_class("errors-popup");
    if config::load_theme_mode() == "light" {
        popup.add_css_class("light-theme");
    }
    popup.set_transient_for(Some(parent));
    popup.set_opacity(0.0);

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let header = GtkBox::new(Orientation::Horizontal, 8);
    let title = Label::builder()
        .label("RECENT HIGH-USAGE APPS")
        .css_classes(["auth-title"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("git-btn");
    close_btn.connect_clicked(clone!(@weak popup => move |_| popup.close()));
    header.append(&title);
    header.append(&close_btn);

    let toolbar = GtkBox::new(Orientation::Horizontal, 8);
    let count_lbl = Label::builder()
        .label("")
        .css_classes(["error-count-label"])
        .halign(Align::Start)
        .hexpand(true)
        .build();
    let clear_btn = Button::with_label("Clear History");
    clear_btn.add_css_class("git-btn");
    clear_btn.add_css_class("error-clear-btn");
    toolbar.append(&count_lbl);
    toolbar.append(&clear_btn);

    let list_box = GtkBox::new(Orientation::Vertical, 8);
    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&list_box)
        .build();

    let refresh_popup: Rc<dyn Fn()> = {
        let list_box = list_box.clone();
        let count_lbl = count_lbl.clone();
        let refresh_card = refresh_card.clone();
        Rc::new(move || {
            let entries = usage_history::recent(200);
            let count = usage_history::count();
            let plural = if count == 1 { "" } else { "s" };
            count_lbl.set_label(&format!("{} event{} · last 7 days", count, plural));
            fill_usage_list(&list_box, &entries);
            refresh_card();
        })
    };
    refresh_popup();

    {
        let refresh_popup = refresh_popup.clone();
        clear_btn.connect_clicked(move |_| {
            usage_history::clear();
            refresh_popup();
        });
    }

    root.append(&header);
    root.append(&toolbar);
    root.append(&scroll);
    popup.set_child(Some(&root));
    popup.present();

    let step = Rc::new(Cell::new(0u32));
    glib::timeout_add_local(
        Duration::from_millis(16),
        clone!(@weak popup => @default-return glib::ControlFlow::Break, move || {
            let next = step.get() + 1;
            step.set(next);
            popup.set_opacity((next as f64 / 12.0).min(1.0));
            if next >= 12 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        }),
    );
}

fn build_usage_history_card(parent: &Window) -> GtkBox {
    let card = build_card_container("Recent High-Usage Apps");
    let row = GtkBox::new(Orientation::Horizontal, 8);
    row.add_css_class("error-summary-row");
    row.set_valign(Align::Center);
    row.set_hexpand(true);

    let icon = Image::from_icon_name("dialog-information-symbolic");
    icon.set_pixel_size(16);
    icon.add_css_class("error-summary-icon");
    icon.set_valign(Align::Center);

    let summary = Label::builder()
        .label("No high-usage apps recorded")
        .css_classes(["error-summary-text"])
        .halign(Align::Start)
        .valign(Align::Center)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();

    let view_btn = Button::with_label("View");
    view_btn.add_css_class("git-btn");
    view_btn.add_css_class("error-view-btn");
    view_btn.set_valign(Align::Center);
    view_btn.set_tooltip_text(Some("Open recent high-usage apps"));

    let refresh_card: Rc<dyn Fn()> = {
        let summary = summary.clone();
        Rc::new(move || {
            let count = usage_history::count();
            if count == 0 {
                summary.set_label("No high-usage apps recorded");
            } else {
                let latest = usage_history::recent(1)
                    .into_iter()
                    .next()
                    .map(|e| format!("{} ({})", e.name, e.category))
                    .unwrap_or_default();
                let plural = if count == 1 { "" } else { "s" };
                summary.set_label(&format!("{} event{} · {}", count, plural, latest));
            }
        })
    };
    refresh_card();

    {
        let parent_w = parent.downgrade();
        let refresh_card = refresh_card.clone();
        view_btn.connect_clicked(move |_| {
            if let Some(p) = parent_w.upgrade() {
                open_usage_history_popup(&p, refresh_card.clone());
            }
        });
    }
    {
        let parent_w = parent.downgrade();
        let refresh_card = refresh_card.clone();
        let gesture = GestureClick::new();
        gesture.connect_released(move |_, _, _, _| {
            if let Some(p) = parent_w.upgrade() {
                open_usage_history_popup(&p, refresh_card.clone());
            }
        });
        row.add_controller(gesture);
    }

    row.append(&icon);
    row.append(&summary);
    row.append(&view_btn);
    card.append(&row);
    card
}

fn build_errors_card(parent: &Window) -> GtkBox {
    let card = build_card_container("Recent Errors");
    let row = GtkBox::new(Orientation::Horizontal, 8);
    row.add_css_class("error-summary-row");
    row.set_valign(Align::Center);
    row.set_hexpand(true);

    let icon = Image::from_icon_name("dialog-warning-symbolic");
    icon.set_pixel_size(16);
    icon.add_css_class("error-summary-icon");
    icon.set_valign(Align::Center);

    let summary = Label::builder()
        .label("No recent errors")
        .css_classes(["error-summary-text"])
        .halign(Align::Start)
        .valign(Align::Center)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();

    let view_btn = Button::with_label("View");
    view_btn.add_css_class("git-btn");
    view_btn.add_css_class("error-view-btn");
    view_btn.set_valign(Align::Center);
    view_btn.set_tooltip_text(Some("Open recent errors"));

    let refresh_card: Rc<dyn Fn()> = {
        let summary = summary.clone();
        let icon = icon.clone();
        let row = row.clone();
        Rc::new(move || {
            let count = error_log::count();
            if count == 0 {
                summary.set_label("No recent errors");
                summary.remove_css_class("error-count-alert");
                row.remove_css_class("error-summary-alert");
                icon.remove_css_class("error-summary-icon-alert");
            } else {
                let latest = error_log::recent(1)
                    .into_iter()
                    .next()
                    .map(|e| e.message)
                    .unwrap_or_default();
                let plural = if count == 1 { "" } else { "s" };
                summary.set_label(&format!("{} recent error{} · {}", count, plural, latest));
                summary.add_css_class("error-count-alert");
                row.add_css_class("error-summary-alert");
                icon.add_css_class("error-summary-icon-alert");
            }
        })
    };
    refresh_card();

    {
        let parent_w = parent.downgrade();
        let refresh_card = refresh_card.clone();
        view_btn.connect_clicked(move |_| {
            if let Some(p) = parent_w.upgrade() {
                open_errors_popup(&p, refresh_card.clone());
            }
        });
    }
    {
        let parent_w = parent.downgrade();
        let refresh_card = refresh_card.clone();
        let gesture = GestureClick::new();
        gesture.connect_released(move |_, _, _, _| {
            if let Some(p) = parent_w.upgrade() {
                open_errors_popup(&p, refresh_card.clone());
            }
        });
        row.add_controller(gesture);
    }

    row.append(&icon);
    row.append(&summary);
    row.append(&view_btn);
    card.append(&row);
    card
}

/// Builds the tabbed Settings UI directly inside a container for inline
/// mounting over the monitoring card (zero popup window).
pub fn build_inline_settings_panel(
    parent_win: &Window,
    open_dialog_fn: DialogFn,
    on_close: impl Fn() + 'static,
) -> GtkBox {
    build_settings_content(parent_win, true, open_dialog_fn, Some(Rc::new(on_close)))
}

pub fn open_settings_dialog(parent_win: Option<&Window>, open_dialog_fn: DialogFn) {
    let dialog = Window::builder()
        .title("Settings — Power Axiom")
        .modal(true)
        .default_width(520)
        .default_height(540)
        .resizable(false)
        .build();
    dialog.add_css_class("settings-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let root = build_settings_content(&dialog, false, open_dialog_fn, None);

    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("git-btn");
    close_btn.set_halign(Align::Fill);
    close_btn.set_hexpand(true);
    close_btn.set_margin_start(44);
    close_btn.set_margin_end(44);
    close_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));
    root.append(&close_btn);

    dialog.set_child(Some(&root));
    dialog.present();
}

fn build_settings_content(
    dialog: &Window,
    inline: bool,
    open_dialog_fn: DialogFn,
    on_close: Option<Rc<dyn Fn()>>,
) -> GtkBox {
    let dialog = dialog.clone();
    let root = GtkBox::new(Orientation::Vertical, if inline { 8 } else { 12 });
    if inline {
        root.add_css_class("glass-monitor");
        root.add_css_class("inline-settings-panel");
        root.set_hexpand(true);
        root.set_vexpand(false);
        root.set_valign(Align::Start);
        root.set_size_request(880, 304);
    } else {
        root.set_margin_top(18);
        root.set_margin_bottom(18);
        root.set_margin_start(18);
        root.set_margin_end(18);

        let title = Label::builder()
            .label("Settings")
            .css_classes(["auth-title"])
            .halign(Align::Center)
            .build();
        root.append(&title);
    }

    let tabs_bar = GtkBox::new(Orientation::Horizontal, 4);
    tabs_bar.add_css_class("custom-tabs-bar");
    tabs_bar.set_homogeneous(true);

    let tab_general = Button::builder()
        .label("Appearance")
        .css_classes(["custom-tab-btn"])
        .focusable(false)
        .build();
    let tab_guardian = Button::builder()
        .label("Guardian")
        .css_classes(["custom-tab-btn", "custom-tab-active"])
        .focusable(false)
        .build();
    let tab_system = Button::builder()
        .label("Diagnostics")
        .css_classes(["custom-tab-btn"])
        .focusable(false)
        .build();

    tabs_bar.append(&tab_general);
    tabs_bar.append(&tab_guardian);
    tabs_bar.append(&tab_system);

    if inline {
        let tabs_row = GtkBox::new(Orientation::Horizontal, 6);
        tabs_row.set_hexpand(true);
        tabs_row.set_valign(Align::Center);
        tabs_bar.set_hexpand(true);
        tabs_row.append(&tabs_bar);

        let inline_close_btn = Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["inline-settings-close-btn"])
            .focusable(false)
            .valign(Align::Center)
            .tooltip_text("Close Settings")
            .build();
        if let Some(cb) = on_close {
            inline_close_btn.connect_clicked(move |_| cb());
        }
        tabs_row.append(&inline_close_btn);
        root.append(&tabs_row);
    } else {
        root.append(&tabs_bar);
    }

    let general_page = GtkBox::new(Orientation::Vertical, GAP_LARGE);
    let guardian_page = GtkBox::new(Orientation::Vertical, GAP_LARGE);
    let system_page = GtkBox::new(Orientation::Vertical, GAP_LARGE);
    let scroll_content = GtkBox::new(Orientation::Vertical, GAP_LARGE);

    // ---- 1. Appearance: Horizontal Scroll Accent Line + Dark/Light Toggle ----
    let appearance_card = build_card_container("Appearance");
    let active_color = config::load_theme();

    let color_line = GtkBox::new(Orientation::Horizontal, 4);
    color_line.set_halign(Align::Start);
    let color_buttons_registry: Rc<RefCell<Vec<(String, Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    for theme in THEME_COLORS {
        let color = theme.color;
        let btn = Button::new();
        btn.set_tooltip_text(Some(theme.name));
        btn.add_css_class("theme-circle");
        if color.eq_ignore_ascii_case(&active_color) {
            btn.add_css_class("active-theme-circle");
        }

        let css = format!(
            "button {{ background-image: none; background-color: {0}; box-shadow: 0 0 4px {0}; }} button:hover {{ box-shadow: 0 0 12px {0}; }}",
            color
        );
        let provider = CssProvider::new();
        provider.load_from_data(&css);
        btn.style_context()
            .add_provider(&provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);

        let color_clone = color.to_string();
        let registry_weak = Rc::downgrade(&color_buttons_registry);
        btn.connect_clicked(move |_| {
            apply_theme(&color_clone);
            if let Some(registry_rc) = registry_weak.upgrade() {
                for (c_val, b_instance) in registry_rc.borrow().iter() {
                    if c_val.eq_ignore_ascii_case(&color_clone) {
                        b_instance.set_css_classes(&["theme-circle", "active-theme-circle"]);
                    } else {
                        b_instance.set_css_classes(&["theme-circle"]);
                    }
                }
            }
        });
        color_line.append(&btn);
        color_buttons_registry
            .borrow_mut()
            .push((color.to_string(), btn));
    }

    let color_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::External)
        .vscrollbar_policy(PolicyType::Never)
        .min_content_height(40)
        .css_classes(["color-strip-scroll"])
        .child(&color_line)
        .build();
    appearance_card.append(&color_scroll);

    let mode_row = GtkBox::new(Orientation::Horizontal, 8);
    mode_row.set_homogeneous(true);
    let current_mode = config::load_theme_mode();
    let dark_btn = Button::with_label("Dark");
    let light_btn = Button::with_label("Light");
    dark_btn.add_css_class(if current_mode == "dark" {
        "boost-btn-style"
    } else {
        "git-btn"
    });
    light_btn.add_css_class(if current_mode == "light" {
        "boost-btn-style"
    } else {
        "git-btn"
    });
    dark_btn.connect_clicked(clone!(@weak dark_btn, @weak light_btn => move |_| {
        apply_theme_mode("dark");
        dark_btn.set_css_classes(&["boost-btn-style"]);
        light_btn.set_css_classes(&["git-btn"]);
    }));
    light_btn.connect_clicked(clone!(@weak dark_btn, @weak light_btn => move |_| {
        apply_theme_mode("light");
        light_btn.set_css_classes(&["boost-btn-style"]);
        dark_btn.set_css_classes(&["git-btn"]);
    }));
    mode_row.append(&dark_btn);
    mode_row.append(&light_btn);
    appearance_card.append(&mode_row);
    scroll_content.append(&appearance_card);

    // ---- 2. Background Daemon (Single Switch + Concise Caption) ----
    let open_dialog_rc = Rc::new(open_dialog_fn);
    let daemon_card = build_card_container("Background Daemon");
    let daemon_sw = Switch::new();
    daemon_sw.set_active(is_daemon_active());
    daemon_sw.set_valign(Align::Center);
    daemon_card.append(&create_row("Axiom Guardian", &daemon_sw));

    let detected_daemons = match BackendManager::global().lock() {
        Ok(m) => {
            let ds = m.hardware().probe().active_daemons;
            if ds.is_empty() {
                "none".to_string()
            } else {
                ds.join(", ")
            }
        }
        Err(_) => "unknown".to_string(),
    };
    daemon_card.append(
        &Label::builder()
            .label(format!(
                "Smart headless guardian (pwraxiom-daemon): AC/Battery switching, per-app boost, CPU/RAM/GPU watchdog & usage history • System: {}",
                detected_daemons
            ))
            .css_classes(["auth-sub"])
            .halign(Align::Start)
            .wrap(true)
            .build(),
    );
    if detected_daemons != "none" && detected_daemons != "unknown" {
        daemon_card.append(
            &Label::builder()
                .label(format!(
                    "System power daemon active ({}). Power Axiom blocks conflicting profile applies; use Stop & Apply in the conflict dialog to disable it and retry.",
                    detected_daemons
                ))
                .css_classes(["ppd-warning"])
                .halign(Align::Start)
                .wrap(true)
                .build(),
        );
    }

    let d_err_rc = open_dialog_rc.clone();
    daemon_sw.connect_state_set(clone!(@weak dialog => @default-return glib::Propagation::Proceed, move |sw, desired| {
        if let Err(e) = toggle_daemon(desired) {
            error_log::record("Daemon", &e);
            sw.set_active(!desired);
            (*d_err_rc)(Some(&dialog), "Daemon Error", &e);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }));
    scroll_content.append(&daemon_card);

    // ---- 3. Collapsible Hardware & Tools Check (Closed by default) ----
    let tools_card = GtkBox::new(Orientation::Vertical, 6);
    tools_card.add_css_class("theme-section-container");

    let tools_expander = Expander::builder()
        .label("HARDWARE & TOOLS CHECK")
        .expanded(false)
        .css_classes(["cpu-brand", "expander-header"])
        .build();

    let tools_body = GtkBox::new(Orientation::Vertical, 4);
    tools_body.set_margin_top(6);
    let mut missing_tools: Vec<&str> = Vec::new();
    let badge_registry: Rc<RefCell<Vec<(&'static str, Label)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for tool in [
        "powerprofilesctl",
        "nvidia-smi",
        "iw",
        "cpupower",
        "sensors",
        "pkexec",
        "pwraxiom-helper",
    ] {
        let installed = command_exists(tool);
        if !installed {
            missing_tools.push(tool);
        }
        let badge = Label::builder()
            .label(if installed { "Installed" } else { "Missing" })
            .css_classes([if installed { "tool-ok" } else { "tool-missing" }])
            .build();
        badge_registry.borrow_mut().push((tool, badge.clone()));
        tools_body.append(&create_row(tool, &badge));
    }

    let action_btn = if !missing_tools.is_empty() {
        let btn = Button::builder()
            .label("Fix Missing Tools")
            .css_classes(["boost-btn-style"])
            .halign(Align::Center)
            .width_request(220)
            .margin_top(8)
            .build();
        let hint = install_hint_for_missing(&missing_tools);
        let fix_dialog_rc = open_dialog_rc.clone();
        let registry_for_poll = badge_registry.clone();
        btn.connect_clicked(clone!(@weak dialog, @weak btn => move |_| {
            let shell_cmd = "if command -v apt-get >/dev/null; then sudo apt-get install -y iw lm-sensors linux-cpupower || sudo apt-get install -y iw lm-sensors; elif command -v pacman >/dev/null; then sudo pacman -S --needed iw lm_sensors cpupower; elif command -v dnf >/dev/null; then sudo dnf install -y iw lm_sensors kernel-tools; elif command -v zypper >/dev/null; then sudo zypper install -y iw sensors cpupower; fi; echo; read -p 'Press Enter to close...' _";
            let launched = ["x-terminal-emulator", "kitty", "foot", "alacritty", "gnome-terminal", "konsole", "xterm"]
                .iter()
                .find_map(|term| {
                    let mut cmd = Command::new(term);
                    if *term == "gnome-terminal" {
                        cmd.args(["--", "bash", "-c", shell_cmd]);
                    } else {
                        cmd.args(["-e", "bash", "-c", shell_cmd]);
                    }
                    cmd.spawn().ok()
                });
            if launched.is_none() {
                (*fix_dialog_rc)(Some(&dialog), "Fix Missing Tools", &hint);
                return;
            }

            let mut ticks: u32 = 0;
            let poll_registry = registry_for_poll.clone();
            glib::timeout_add_local(
                Duration::from_millis(1500),
                clone!(@weak btn => @default-return glib::ControlFlow::Break, move || {
                    ticks += 1;
                    let mut all_installed = true;
                    for (tool, badge) in poll_registry.borrow().iter() {
                        if command_exists(tool) {
                            badge.set_label("Installed");
                            badge.set_css_classes(&["tool-ok"]);
                        } else {
                            badge.set_label("Missing");
                            badge.set_css_classes(&["tool-missing"]);
                            all_installed = false;
                        }
                    }
                    if all_installed {
                        btn.set_label("✓ Fixed — All Ready");
                        btn.set_sensitive(false);
                        btn.set_css_classes(&["git-btn"]);
                        return glib::ControlFlow::Break;
                    }
                    if ticks >= 40 {
                        return glib::ControlFlow::Break;
                    }
                    glib::ControlFlow::Continue
                }),
            );
        }));
        btn
    } else {
        Button::builder()
            .label("✓ All Tools Installed")
            .css_classes(["git-btn"])
            .halign(Align::Center)
            .width_request(220)
            .margin_top(8)
            .sensitive(false)
            .build()
    };
    tools_body.append(&action_btn);

    tools_expander.set_child(Some(&tools_body));
    tools_card.append(&tools_expander);
    scroll_content.append(&tools_card);

    // ---- 3.5. Smart Automation (AC/Battery Threshold & Per-App Boost) ----
    let auto_card = build_card_container("Automation");
    let auto_state = Rc::new(RefCell::new(config::load_automation()));

    let notify_sw = Switch::new();
    notify_sw.set_active(auto_state.borrow().notifications_enabled);
    notify_sw.set_valign(Align::Center);

    let auto_bat_sw = Switch::new();
    auto_bat_sw.set_active(auto_state.borrow().auto_battery_enabled);
    auto_bat_sw.set_valign(Align::Center);
    auto_card.append(&create_row("Auto AC / Battery Switch", &auto_bat_sw));

    let thresh_scale = AxiomSlider::new(
        "Low Battery Threshold (%)",
        10.0,
        80.0,
        5.0,
        auto_state.borrow().battery_threshold_pct as f64,
        |v| format!("{:.0}%", v),
    );
    auto_card.append(thresh_scale.root());

    let ppd_opts = ["power-saver", "balanced", "performance"];
    let ac_idx = ppd_opts
        .iter()
        .position(|&s| s == auto_state.borrow().ac_profile.as_str())
        .unwrap_or(1);
    let ac_dd = ChoiceSlider::choice("On AC Power", &ppd_opts, ac_idx);
    auto_card.append(ac_dd.root());

    let bat_idx = ppd_opts
        .iter()
        .position(|&s| s == auto_state.borrow().battery_profile.as_str())
        .unwrap_or(0);
    let bat_dd = ChoiceSlider::choice("On Battery", &ppd_opts, bat_idx);
    auto_card.append(bat_dd.root());

    let per_app_sw = Switch::new();
    per_app_sw.set_active(auto_state.borrow().per_app_enabled);
    per_app_sw.set_valign(Align::Center);
    auto_card.append(&create_row("Per-App Performance Boost", &per_app_sw));

    let per_app_entry = gtk4::Entry::builder()
        .text(&auto_state.borrow().per_app_list)
        .placeholder_text("steam,blender,obs,lutris")
        .css_classes(["auth-entry"])
        .hexpand(true)
        .build();
    auto_card.append(&Label::builder()
        .label("Boost when running (comma-separated process names):")
        .css_classes(["auth-sub"])
        .halign(Align::Start)
        .build());
    auto_card.append(&per_app_entry);

    let guardian_cpu_scale = AxiomSlider::new(
        "CPU Usage Threshold (%)",
        30.0,
        100.0,
        5.0,
        auto_state.borrow().guardian_cpu_pct as f64,
        |v| format!("{:.0}%", v),
    );

    let guardian_ram_scale = AxiomSlider::new(
        "RAM Usage Threshold (%)",
        5.0,
        90.0,
        5.0,
        auto_state.borrow().guardian_ram_pct as f64,
        |v| format!("{:.0}%", v),
    );

    let guardian_gpu_scale = AxiomSlider::new(
        "GPU Usage Threshold (%)",
        30.0,
        100.0,
        5.0,
        auto_state.borrow().guardian_gpu_pct as f64,
        |v| format!("{:.0}%", v),
    );

    let guardian_temp_scale = AxiomSlider::new(
        "CPU / GPU Temperature Threshold (°C)",
        60.0,
        105.0,
        1.0,
        auto_state.borrow().guardian_temp_c as f64,
        |v| format!("{:.0}°C", v),
    );

    let save_auto: Rc<dyn Fn()> = Rc::new({
        let auto_state = auto_state.clone();
        let auto_bat_sw = auto_bat_sw.clone();
        let thresh_scale = thresh_scale.clone();
        let ac_dd = ac_dd.clone();
        let bat_dd = bat_dd.clone();
        let per_app_sw = per_app_sw.clone();
        let per_app_entry = per_app_entry.clone();
        let notify_sw = notify_sw.clone();
        let guardian_cpu_scale = guardian_cpu_scale.clone();
        let guardian_ram_scale = guardian_ram_scale.clone();
        let guardian_gpu_scale = guardian_gpu_scale.clone();
        let guardian_temp_scale = guardian_temp_scale.clone();
        move || {
            let mut st = auto_state.borrow_mut();
            st.auto_battery_enabled = auto_bat_sw.is_active();
            st.battery_threshold_pct = thresh_scale.value().round().clamp(10.0, 80.0) as u8;
            st.ac_profile = ppd_opts
                .get(ac_dd.index())
                .copied()
                .unwrap_or("balanced")
                .to_string();
            st.battery_profile = ppd_opts
                .get(bat_dd.index())
                .copied()
                .unwrap_or("power-saver")
                .to_string();
            st.low_battery_profile = "power-saver".to_string();
            st.per_app_enabled = per_app_sw.is_active();
            st.per_app_list = per_app_entry.text().to_string();
            st.notifications_enabled = notify_sw.is_active();
            st.guardian_cpu_pct = guardian_cpu_scale.value().round().clamp(30.0, 100.0) as u8;
            st.guardian_ram_pct = guardian_ram_scale.value().round().clamp(5.0, 90.0) as u8;
            st.guardian_gpu_pct = guardian_gpu_scale.value().round().clamp(30.0, 100.0) as u8;
            st.guardian_temp_c = guardian_temp_scale.value().round().clamp(60.0, 105.0) as u8;
            config::save_automation(&st);
        }
    });

    let s1 = save_auto.clone();
    auto_bat_sw.connect_active_notify(move |_| s1());
    let s2 = save_auto.clone();
    thresh_scale.connect_changed(move |_| s2());
    let s3 = save_auto.clone();
    ac_dd.connect_changed(move |_| s3());
    let s4 = save_auto.clone();
    bat_dd.connect_changed(move |_| s4());
    let s5 = save_auto.clone();
    per_app_sw.connect_active_notify(move |_| s5());
    let s6 = save_auto.clone();
    notify_sw.connect_active_notify(move |_| s6());
    let s7 = save_auto.clone();
    guardian_cpu_scale.connect_changed(move |_| s7());
    let s8 = save_auto.clone();
    guardian_ram_scale.connect_changed(move |_| s8());
    let s9 = save_auto.clone();
    guardian_gpu_scale.connect_changed(move |_| s9());
    let s10 = save_auto.clone();
    guardian_temp_scale.connect_changed(move |_| s10());
    per_app_entry.connect_changed(move |_| save_auto());

    auto_card.append(
        &Label::builder()
            .label("Applied automatically when Background Daemon is enabled above.")
            .css_classes(["auth-sub"])
            .wrap(true)
            .halign(Align::Start)
            .build(),
    );

    scroll_content.append(&auto_card);

    // ---- 3.6. Notifications (High-Load App & Thermal Alerts) ----
    let notif_card = build_card_container("Notifications");
    notif_card.append(&create_row("Health Guardian Alerts", &notify_sw));
    notif_card.append(
        &Label::builder()
            .label("Desktop alerts when an app exceeds CPU, RAM, or GPU limits, or when CPU/GPU temperature stays high (requires Background Daemon).")
            .css_classes(["auth-sub"])
            .wrap(true)
            .halign(Align::Start)
            .build(),
    );
    notif_card.append(guardian_cpu_scale.root());
    notif_card.append(guardian_ram_scale.root());
    notif_card.append(guardian_gpu_scale.root());
    notif_card.append(guardian_temp_scale.root());
    notif_card.append(
        &Label::builder()
            .label("Process alerts include Kill Process, Ignore, and Mute 1h actions. CPU usage is shown as single-core % and total CPU %. Thresholds are applied by the Background Daemon.")
            .css_classes(["auth-sub"])
            .wrap(true)
            .halign(Align::Start)
            .build(),
    );
    scroll_content.append(&notif_card);

    // ---- 3.7. Recent High-Usage Apps (Guardian history) ----
    let usage_card = build_usage_history_card(&dialog);
    scroll_content.append(&usage_card);

    // ---- 3.8. Recent Errors (count + smooth inspect popup with copy/clear) ----
    let errors_card = build_errors_card(&dialog);
    scroll_content.append(&errors_card);

    // ---- 4. System Safety & Baseline ----
    let safety_card = build_card_container("System Safety");
    let baseline_desc = if crate::backend::snapshot::load().is_some() {
        "Baseline Ready"
    } else {
        "Not Saved Yet"
    };
    let restore_btn = Button::builder()
        .label("Restore")
        .css_classes(["git-btn"])
        .build();
    let restore_dialog_rc = open_dialog_rc.clone();
    restore_btn.connect_clicked(clone!(
        @weak dialog, @strong restore_dialog_rc => move |_| {
            let parent = Some(dialog.clone());
            if crate::backend::executor::is_root() {
                start_restore_async(parent, restore_dialog_rc.clone(), None);
            } else {
                open_restore_sudo_dialog(
                    parent,
                    restore_dialog_rc.clone(),
                    "Enter your administrator password to restore the saved system baseline.",
                );
            }
        }
    ));
    safety_card.append(&create_row(baseline_desc, &restore_btn));
    scroll_content.append(&safety_card);

    // ---- 5. About & Real Update Check ----
    let app_card = build_card_container("About & Updates");
    app_card.append(&create_row(
        APP_NAME,
        &Label::builder()
            .label(format!("v{}", env!("CARGO_PKG_VERSION")))
            .css_classes(["app-about-value"])
            .build(),
    ));
    app_card.append(&create_row(
        "Author",
        &Label::builder()
            .label(AUTHOR)
            .css_classes(["app-about-value"])
            .build(),
    ));
    app_card.append(&create_row(
        "License",
        &Label::builder()
            .label("MIT")
            .css_classes(["app-about-value"])
            .build(),
    ));
    app_card.append(&create_row(
        "Repository",
        &Label::builder()
            .label("MR-PR0G/PwrAxiom")
            .css_classes(["app-about-value"])
            .build(),
    ));

    let link_btn = Button::builder()
        .label("GitHub")
        .css_classes(["git-btn"])
        .build();
    link_btn.connect_clicked(|_| {
        let _ = Command::new("xdg-open").arg(GITHUB_URL).spawn();
    });

    let open_release_btn = Button::builder()
        .label("Open Release")
        .css_classes(["boost-btn-style"])
        .visible(false)
        .build();
    let release_url_ref: Rc<RefCell<String>> = Rc::new(RefCell::new(format!(
        "{}/releases/latest",
        GITHUB_URL
    )));
    let url_for_btn = release_url_ref.clone();
    open_release_btn.connect_clicked(move |_| {
        let url = url_for_btn.borrow().clone();
        let _ = Command::new("xdg-open").arg(&url).spawn();
    });

    let update_btn = Button::builder()
        .label("Check Update")
        .css_classes(["boost-btn-style"])
        .build();

    let upd_dialog_rc = open_dialog_rc;
    update_btn.connect_clicked(clone!(
        @weak update_btn, @weak open_release_btn, @weak dialog => move |_| {
            update_btn.set_sensitive(false);
            update_btn.set_label("Checking...");
            let nested_dialog = upd_dialog_rc.clone();
            let url_target = release_url_ref.clone();
            let (tx, rx) = std::sync::mpsc::channel();

            std::thread::spawn(move || {
                let output = Command::new("curl")
                    .args([
                        "-fsSL",
                        "-m", "8",
                        "-H", "User-Agent: PwrAxiom-Client",
                        "https://api.github.com/repos/MR-PR0G/PwrAxiom/releases/latest",
                    ])
                    .output();
                match output {
                    Ok(out) if out.status.success() => {
                        let stdout_str = String::from_utf8_lossy(&out.stdout);
                        if let Ok(info) = serde_json::from_str::<GitHubRelease>(&stdout_str) {
                            let _ = tx.send(Ok(info));
                        } else {
                            let _ = tx.send(Err("ParseError".to_string()));
                        }
                    }
                    Ok(_) => { let _ = tx.send(Err("ServerError".to_string())); }
                    Err(_) => { let _ = tx.send(Err("NetworkError".to_string())); }
                }
            });

            glib::timeout_add_local(Duration::from_millis(100), move || {
                match rx.try_recv() {
                    Ok(res) => {
                        update_btn.set_sensitive(true);
                        update_btn.set_label("Check Update");
                        match res {
                            Ok(info) => {
                                let remote_tag = info.tag_name.trim().trim_start_matches('v');
                                let native_tag = env!("CARGO_PKG_VERSION").trim().trim_start_matches('v');
                                if !info.html_url.is_empty() {
                                    *url_target.borrow_mut() = info.html_url;
                                }
                                let msg = if remote_tag == native_tag {
                                    open_release_btn.set_visible(false);
                                    format!("You are up to date (v{}).", native_tag)
                                } else if is_remote_newer(remote_tag, native_tag) {
                                    open_release_btn.set_visible(true);
                                    format!("New release v{} is available! Click 'Open Release' to download.", remote_tag)
                                } else {
                                    open_release_btn.set_visible(false);
                                    format!("Running v{} (ahead of latest release v{}).", native_tag, remote_tag)
                                };
                                (*nested_dialog)(Some(&dialog), "Updates", &msg);
                            }
                            Err(e) => {
                                let msg = match e.as_str() {
                                    "NetworkError" => "Could not run curl or reach GitHub.",
                                    "ParseError" => "Unexpected response format from GitHub API.",
                                    _ => "GitHub API returned an error or rate limit was reached.",
                                };
                                (*nested_dialog)(Some(&dialog), "Update Check Failed", msg);
                            }
                        }
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        update_btn.set_sensitive(true);
                        update_btn.set_label("Check Update");
                        glib::ControlFlow::Break
                    }
                }
            });
        }
    ));

    let about_btn_row = GtkBox::new(Orientation::Horizontal, 8);
    about_btn_row.set_homogeneous(true);
    about_btn_row.set_margin_top(4);
    about_btn_row.append(&link_btn);
    about_btn_row.append(&open_release_btn);
    about_btn_row.append(&update_btn);
    app_card.append(&about_btn_row);
    scroll_content.append(&app_card);

    if inline {
        tabs_bar.add_css_class("inline-settings-tabs");
    }

    // Move cards into their logical tabs cleanly.
    // Inline mode uses a wide 2-column grid so the full 812px monitoring width is utilized.
    let reparent_box = |card: &GtkBox, dest: &GtkBox| {
        if let Some(parent) = card.parent() {
            if let Ok(b) = parent.downcast::<GtkBox>() {
                b.remove(card);
            }
        }
        dest.append(card);
    };
    let detach = |card: &GtkBox| {
        if let Some(parent) = card.parent() {
            if let Ok(b) = parent.downcast::<GtkBox>() {
                b.remove(card);
            }
        }
    };

    let wrap_tab_scroll = |page: &gtk4::Widget| -> ScrolledWindow {
        let min_h = if inline { 254 } else { 380 };
        let sw = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::External)
            .vscrollbar_policy(PolicyType::External)
            .propagate_natural_width(false)
            .min_content_width(if inline { 0 } else { 480 })
            .min_content_height(min_h)
            .vexpand(!inline)
            .css_classes(["hidden-scroll"])
            .child(page)
            .build();
        if inline {
            sw.set_max_content_height(254);
            sw.set_propagate_natural_height(false);
            sw.set_height_request(254);
        }
        sw
    };

    let stack = gtk4::Stack::builder()
        .transition_type(gtk4::StackTransitionType::Crossfade)
        .transition_duration(180)
        .vexpand(!inline)
        .vhomogeneous(true)
        .build();

    if inline {
        let make_cols = || -> (GtkBox, GtkBox, GtkBox) {
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.set_homogeneous(true);
            row.set_hexpand(true);
            let left = GtkBox::new(Orientation::Vertical, 6);
            let right = GtkBox::new(Orientation::Vertical, 6);
            row.append(&left);
            row.append(&right);
            (row, left, right)
        };

        // Appearance tab: single wide card across full width
        reparent_box(&appearance_card, &general_page);

        // Guardian tab: 2 columns — Daemon + Automation | Notifications
        let (g_row, g_left, g_right) = make_cols();
        detach(&daemon_card);
        detach(&auto_card);
        detach(&notif_card);
        g_left.append(&daemon_card);
        g_left.append(&auto_card);
        g_right.append(&notif_card);

        // Diagnostics tab: balanced 2 columns — Usage + Errors + Tools | Safety + About
        let (s_row, s_left, s_right) = make_cols();
        s_row.set_valign(Align::Fill);
        s_left.set_valign(Align::Fill);
        s_right.set_valign(Align::Fill);
        detach(&usage_card);
        detach(&errors_card);
        detach(&tools_card);
        detach(&safety_card);
        detach(&app_card);
        usage_card.set_vexpand(true);
        errors_card.set_vexpand(true);
        tools_card.set_vexpand(false);
        safety_card.set_vexpand(false);
        app_card.set_vexpand(true);
        s_left.append(&usage_card);
        s_left.append(&errors_card);
        s_left.append(&tools_card);
        s_right.append(&safety_card);
        s_right.append(&app_card);

        let g_scroll = wrap_tab_scroll(general_page.upcast_ref());
        let guard_scroll = wrap_tab_scroll(g_row.upcast_ref());
        let diag_scroll = wrap_tab_scroll(s_row.upcast_ref());
        stack.add_named(&g_scroll, Some("general"));
        stack.add_named(&guard_scroll, Some("guardian"));
        stack.add_named(&diag_scroll, Some("system"));
    } else {
        reparent_box(&appearance_card, &general_page);
        reparent_box(&daemon_card, &guardian_page);
        reparent_box(&auto_card, &guardian_page);
        reparent_box(&notif_card, &guardian_page);
        reparent_box(&usage_card, &system_page);
        reparent_box(&errors_card, &system_page);
        reparent_box(&tools_card, &system_page);
        reparent_box(&safety_card, &system_page);
        reparent_box(&app_card, &system_page);

        stack.add_named(&wrap_tab_scroll(general_page.upcast_ref()), Some("general"));
        stack.add_named(&wrap_tab_scroll(guardian_page.upcast_ref()), Some("guardian"));
        stack.add_named(&wrap_tab_scroll(system_page.upcast_ref()), Some("system"));
    }
    stack.set_visible_child_name("guardian");

    let tab_btns = [
        (tab_general.clone(), "general"),
        (tab_guardian.clone(), "guardian"),
        (tab_system.clone(), "system"),
    ];
    for (btn, name) in &tab_btns {
        let all_btns: Vec<Button> = tab_btns.iter().map(|(b, _)| b.clone()).collect();
        let target_name = *name;
        btn.connect_clicked(clone!(@weak stack, @strong btn => move |_| {
            stack.set_visible_child_name(target_name);
            if let Some(child) = stack.child_by_name(target_name) {
                if let Ok(sw) = child.downcast::<ScrolledWindow>() {
                    sw.vadjustment().set_value(0.0);
                }
            }
            for b in &all_btns {
                if *b == btn {
                    b.add_css_class("custom-tab-active");
                } else {
                    b.remove_css_class("custom-tab-active");
                }
            }
        }));
    }

    root.append(&stack);
    root
}
