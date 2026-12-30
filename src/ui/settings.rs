use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CssProvider, Expander, Label, Orientation, PolicyType,
    ScrolledWindow, Switch, Window,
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
    ThemeColor { name: "Amber", color: "#ffaa00" },
    ThemeColor { name: "Cyan Spark", color: "#00e5ff" },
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
        "#ffaa00"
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

/// Opens the redesigned, crisp Settings modal popup.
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

    let root = GtkBox::new(Orientation::Vertical, 12);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let title = Label::builder()
        .label("SETTINGS")
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();
    root.append(&title);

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
    daemon_card.append(&create_row("Auto AC/Battery & CPU Watchdog", &daemon_sw));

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
                "Lightweight headless service (pwraxiom-daemon) • System: {}",
                detected_daemons
            ))
            .css_classes(["auth-sub"])
            .halign(Align::Start)
            .wrap(true)
            .build(),
    );

    let d_err_rc = open_dialog_rc.clone();
    daemon_sw.connect_state_set(clone!(@weak dialog => @default-return glib::Propagation::Proceed, move |sw, desired| {
        if let Err(e) = toggle_daemon(desired) {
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

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_width(480)
        .min_content_height(420)
        .vexpand(true)
        .child(&scroll_content)
        .build();
    root.append(&scrolled);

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
