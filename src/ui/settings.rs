use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CssProvider, FlowBox, Label, Orientation, PolicyType,
    ScrolledWindow, SelectionMode, Window,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use crate::backend::{ApplyError, BackendManager};
use crate::config;

pub type StdBox<T> = std::boxed::Box<T>;
pub type DialogFn = StdBox<dyn Fn(Option<&Window>, &str, &str)>;

pub const APP_NAME: &str = "Power Axiom";
pub const AUTHOR: &str = "Mr.Prog";
pub const PROJECT_DESCRIPTION: &str =
    "Hardware performance and power management utility for Linux built with Rust and GTK4.";
pub const GITHUB_URL: &str = "https://github.com/MR-PR0G/PwrAxiom";

const GAP_SMALL: i32 = 8;
const GAP_LARGE: i32 = 16;

#[derive(Serialize, Deserialize, Debug, Clone)]
struct GitHubRelease {
    tag_name: String,
}

pub struct ThemeColor {
    pub name: &'static str,
    pub color: &'static str,
}

pub const THEME_COLORS: [ThemeColor; 12] = [
    ThemeColor { name: "Cyan Spark", color: "#00e5ff" },
    ThemeColor { name: "Emerald", color: "#00ff99" },
    ThemeColor { name: "Crimson Blaze", color: "#ff3366" },
    ThemeColor { name: "Amber", color: "#ffaa00" },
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

pub fn apply_theme(base_color: &str) {
    let color = if config::is_valid_hex_color(base_color) {
        base_color.trim()
    } else {
        "#00e5ff"
    };

    let (r, g, b) = config::parse_hex_rgb(color);
    let css = format!(
        "@define-color primary_color {0};\n@define-color secondary_color rgba({1}, {2}, {3}, 0.25);\n",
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
}

pub fn load_saved_theme() {
    let saved = config::load_theme();
    apply_theme(&saved);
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
    let container = GtkBox::new(Orientation::Vertical, 10);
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

/// Opens the clean, uncluttered Settings popup dialog without stretching the main window.
pub fn open_settings_dialog(parent_win: Option<&Window>, open_dialog_fn: DialogFn) {
    let dialog = Window::builder()
        .title("Settings — Power Axiom")
        .modal(true)
        .default_width(540)
        .default_height(560)
        .resizable(false)
        .build();
    dialog.add_css_class("settings-win");
    if let Some(parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let root = GtkBox::new(Orientation::Vertical, 14);
    root.set_margin_top(22);
    root.set_margin_bottom(22);
    root.set_margin_start(22);
    root.set_margin_end(22);

    let title = Label::builder()
        .label("Settings")
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();
    root.append(&title);

    let scroll_content = GtkBox::new(Orientation::Vertical, GAP_LARGE);

    // ---- 1. Appearance ----
    let appearance_card = build_card_container("Appearance");
    let active_color = config::load_theme();
    let active_name = THEME_COLORS
        .iter()
        .find(|t| t.color.eq_ignore_ascii_case(&active_color))
        .map(|t| t.name)
        .unwrap_or("Custom");
    let theme_name_lbl = Label::builder()
        .label(format!("Active Theme: {}", active_name))
        .css_classes(["auth-sub"])
        .halign(Align::Start)
        .build();
    appearance_card.append(&theme_name_lbl);

    let theme_flow = FlowBox::new();
    theme_flow.set_valign(Align::Center);
    theme_flow.set_halign(Align::Center);
    theme_flow.set_max_children_per_line(12);
    theme_flow.set_selection_mode(SelectionMode::None);
    theme_flow.set_row_spacing(4);
    theme_flow.set_column_spacing(4);

    let color_buttons_registry: Rc<RefCell<Vec<(String, Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    for theme in THEME_COLORS {
        let color = theme.color;
        let name = theme.name;
        let btn = Button::new();
        btn.set_tooltip_text(Some(name));
        btn.add_css_class("theme-circle");
        if color.eq_ignore_ascii_case(&active_color) {
            btn.add_css_class("active-theme-circle");
        }

        let css = format!(
            "button {{ background-image: none; background-color: {0}; box-shadow: 0 0 4px {0}; }} button:hover {{ box-shadow: 0 0 14px {0}; }}",
            color
        );
        let provider = CssProvider::new();
        provider.load_from_data(&css);
        btn.style_context()
            .add_provider(&provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);

        let color_clone = color.to_string();
        let registry_weak = Rc::downgrade(&color_buttons_registry);
        btn.connect_clicked(clone!(@weak theme_name_lbl => move |_| {
            apply_theme(&color_clone);
            theme_name_lbl.set_label(&format!("Active Theme: {}", name));
            if let Some(registry_rc) = registry_weak.upgrade() {
                for (c_val, b_instance) in registry_rc.borrow().iter() {
                    if c_val.eq_ignore_ascii_case(&color_clone) {
                        b_instance.set_css_classes(&["theme-circle", "active-theme-circle"]);
                    } else {
                        b_instance.set_css_classes(&["theme-circle"]);
                    }
                }
            }
        }));
        theme_flow.insert(&btn, -1);
        color_buttons_registry
            .borrow_mut()
            .push((color.to_string(), btn));
    }
    appearance_card.append(&theme_flow);
    scroll_content.append(&appearance_card);

    // ---- 2. Daemons & Background Service ----
    let open_dialog_rc = Rc::new(open_dialog_fn);
    let daemon_card = build_card_container("Background Daemon & Services");

    let active_now = is_daemon_active();
    let daemon_status_lbl = Label::builder()
        .label(if active_now { "Running" } else { "Stopped" })
        .css_classes([if active_now {
            "daemon-status-on"
        } else {
            "daemon-status-off"
        }])
        .build();
    daemon_card.append(&create_row("pwraxiom-daemon.service", &daemon_status_lbl));

    let daemon_btn_row = GtkBox::new(Orientation::Horizontal, 10);
    daemon_btn_row.set_halign(Align::End);
    let start_daemon_btn = Button::with_label("Enable & Start");
    start_daemon_btn.add_css_class("boost-btn-style");
    let stop_daemon_btn = Button::with_label("Stop & Disable");
    stop_daemon_btn.add_css_class("git-btn");

    let d_err_rc = open_dialog_rc.clone();
    start_daemon_btn.connect_clicked(clone!(@weak daemon_status_lbl, @weak dialog => move |_| {
        match toggle_daemon(true) {
            Ok(()) => {
                daemon_status_lbl.set_label("Running");
                daemon_status_lbl.set_css_classes(&["daemon-status-on"]);
            }
            Err(e) => (*d_err_rc)(Some(&dialog), "Daemon Control", &e),
        }
    }));

    let d_err_rc2 = open_dialog_rc.clone();
    stop_daemon_btn.connect_clicked(clone!(@weak daemon_status_lbl, @weak dialog => move |_| {
        match toggle_daemon(false) {
            Ok(()) => {
                daemon_status_lbl.set_label("Stopped");
                daemon_status_lbl.set_css_classes(&["daemon-status-off"]);
            }
            Err(e) => (*d_err_rc2)(Some(&dialog), "Daemon Control", &e),
        }
    }));

    daemon_btn_row.append(&stop_daemon_btn);
    daemon_btn_row.append(&start_daemon_btn);
    daemon_card.append(&daemon_btn_row);

    let detected_daemons = match BackendManager::global().lock() {
        Ok(m) => {
            let ds = m.hardware().probe().active_daemons;
            if ds.is_empty() {
                "None detected".to_string()
            } else {
                ds.join(", ")
            }
        }
        Err(_) => "Unknown".to_string(),
    };
    daemon_card.append(&create_row(
        "System Power Daemons",
        &Label::builder()
            .label(&detected_daemons)
            .css_classes(["app-about-value"])
            .build(),
    ));
    scroll_content.append(&daemon_card);

    // ---- 3. Hardware & Tools Check ----
    let tools_card = build_card_container("Hardware & Tools Check");
    for tool in [
        "powerprofilesctl",
        "nvidia-smi",
        "iw",
        "cpupower",
        "sensors",
        "pkexec",
        "pwraxiom-helper",
    ] {
        let installed = Command::new("which")
            .arg(tool)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        let badge = Label::builder()
            .label(if installed { "Installed" } else { "Missing" })
            .css_classes([if installed { "tool-ok" } else { "tool-missing" }])
            .build();
        tools_card.append(&create_row(tool, &badge));
    }
    scroll_content.append(&tools_card);

    // ---- 4. System Safety & Baseline ----
    let safety_card = build_card_container("System Safety");
    let baseline_desc = match crate::backend::snapshot::load() {
        Some(b) => format!(
            "Saved: gov={}, epp={}, aspm={}",
            b.governor.as_deref().unwrap_or("—"),
            b.epp.as_deref().unwrap_or("—"),
            b.aspm_policy.as_deref().unwrap_or("—")
        ),
        None => "No baseline snapshot saved yet (captured on first profile apply).".to_string(),
    };
    safety_card.append(
        &Label::builder()
            .label(baseline_desc)
            .css_classes(["auth-sub"])
            .halign(Align::Start)
            .wrap(true)
            .build(),
    );
    let restore_btn = Button::builder()
        .label("Restore Baseline")
        .css_classes(["git-btn"])
        .build();
    let restore_dialog_rc = open_dialog_rc.clone();
    restore_btn.connect_clicked(clone!(@weak dialog => move |_| {
        let res = match BackendManager::global().lock() {
            Ok(mut mgr) => mgr.restore_baseline(None),
            Err(_) => Err(ApplyError::Failed(
                "Failed to acquire backend lock.".to_string(),
            )),
        };
        match res {
            Ok(report) => (*restore_dialog_rc)(Some(&dialog), "Baseline Restored", &report.summary()),
            Err(ApplyError::NeedsSudoPassword(msg)) | Err(ApplyError::Failed(msg)) => {
                (*restore_dialog_rc)(Some(&dialog), "Restore Baseline", &msg)
            }
        }
    }));
    safety_card.append(&create_row("Revert to Initial Sysfs State", &restore_btn));
    scroll_content.append(&safety_card);

    // ---- 4. About & Updates ----
    let app_card = build_card_container("About & Updates");
    app_card.append(&create_row(
        APP_NAME,
        &Label::builder()
            .label(format!("v{}  •  {}", env!("CARGO_PKG_VERSION"), AUTHOR))
            .css_classes(["app-about-value"])
            .build(),
    ));
    let desc_lbl = Label::builder()
        .label(PROJECT_DESCRIPTION)
        .css_classes(["auth-sub"])
        .halign(Align::Start)
        .wrap(true)
        .build();
    app_card.append(&desc_lbl);

    let link_btn = Button::builder()
        .label("GitHub")
        .css_classes(["git-btn"])
        .build();
    link_btn.connect_clicked(|_| {
        let _ = Command::new("xdg-open").arg(GITHUB_URL).spawn();
    });
    let update_btn = Button::builder()
        .label("Check Update")
        .css_classes(["boost-btn-style"])
        .build();

    let upd_dialog_rc = open_dialog_rc;
    update_btn.connect_clicked(clone!(@weak update_btn, @weak dialog => move |_| {
        update_btn.set_sensitive(false);
        update_btn.set_label("Checking...");
        let nested_dialog = upd_dialog_rc.clone();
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
                    if let Ok(release_info) = serde_json::from_str::<GitHubRelease>(&stdout_str) {
                        let _ = tx.send(Ok(release_info.tag_name));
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
                        Ok(tag_name) => {
                            let remote_tag = tag_name.trim().trim_start_matches('v');
                            let native_tag = env!("CARGO_PKG_VERSION").trim().trim_start_matches('v');
                            let msg = if remote_tag == native_tag {
                                "Your Power Axiom installation is up to date.".to_string()
                            } else if is_remote_newer(remote_tag, native_tag) {
                                format!("A newer version (v{}) is available on GitHub.", remote_tag)
                            } else {
                                "Your running version is newer than the latest published release.".to_string()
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
    }));

    let about_btn_row = GtkBox::new(Orientation::Horizontal, 10);
    about_btn_row.set_halign(Align::End);
    about_btn_row.append(&link_btn);
    about_btn_row.append(&update_btn);
    app_card.append(&about_btn_row);
    scroll_content.append(&app_card);

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_width(490)
        .min_content_height(430)
        .vexpand(true)
        .child(&scroll_content)
        .build();
    root.append(&scrolled);

    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("git-btn");
    close_btn.set_halign(Align::Center);
    close_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));
    root.append(&close_btn);

    dialog.set_child(Some(&root));
    dialog.present();
}
