use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CssProvider, FlowBox, Label, Orientation, PolicyType,
    ScrolledWindow, SelectionMode, Window,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::config;

pub type StdBox<T> = std::boxed::Box<T>;
pub type DialogFn = StdBox<dyn Fn(Option<&Window>, &str, &str)>;

pub const APP_NAME: &str = "Power Axiom";
pub const AUTHOR: &str = "Mr.Prog";
pub const PROJECT_DESCRIPTION: &str =
    "Hardware performance and power management utility for Linux built with Rust and GTK4.";
pub const GITHUB_URL: &str = "https://github.com/MR-PR0G/PwrAxiom";

const GAP_SMALL: i32 = 8;
const GAP_LARGE: i32 = 24;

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

/// Applies the given hex accent color using a single reusable GTK4 CssProvider
/// so repeated theme switches never leak providers onto the display.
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

fn create_row(label_text: &str, widget: &Button) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, GAP_SMALL);
    row.add_css_class("settings-row-layout");
    let lbl = Label::builder()
        .label(label_text)
        .halign(Align::Start)
        .hexpand(true)
        .build();
    row.append(&lbl);
    row.append(widget);
    row
}

fn build_card_container(title_text: &str) -> GtkBox {
    let container = GtkBox::new(Orientation::Vertical, 12);
    container.add_css_class("theme-section-container");
    container.set_margin_start(35);
    container.set_margin_end(35);

    let title_lbl = Label::builder()
        .label(title_text.to_uppercase())
        .css_classes(["cpu-brand"])
        .halign(Align::Center)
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

pub fn build_settings_panel(open_dialog_fn: DialogFn) -> GtkBox {
    let settings_panel = GtkBox::new(Orientation::Vertical, 0);
    settings_panel.add_css_class("settings-panel-box");
    settings_panel.set_size_request(760, -1);

    let scrolled_window = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .height_request(340)
        .build();

    let scroll_content = GtkBox::new(Orientation::Vertical, GAP_LARGE);
    scroll_content.set_margin_bottom(GAP_LARGE);

    let appearance_card = build_card_container("Appearance");
    appearance_card.set_margin_top(GAP_LARGE);

    let theme_flow = FlowBox::new();
    theme_flow.set_valign(Align::Center);
    theme_flow.set_halign(Align::Center);
    theme_flow.set_max_children_per_line(12);
    theme_flow.set_selection_mode(SelectionMode::None);
    theme_flow.set_row_spacing(4);
    theme_flow.set_column_spacing(4);

    let active_color = config::load_theme();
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
            "button {{ background-image: none; background-color: {0}; box-shadow: 0 0 4px {0}; }} button:hover {{ box-shadow: 0 0 14px {0}; }}",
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
        theme_flow.insert(&btn, -1);
        color_buttons_registry
            .borrow_mut()
            .push((color.to_string(), btn));
    }
    appearance_card.append(&theme_flow);

    let app_card = build_card_container("Application");
    let name_lbl = Label::builder()
        .label(APP_NAME)
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();
    let version_lbl = Label::builder()
        .label(format!("Version: v{}", env!("CARGO_PKG_VERSION")))
        .css_classes(["auth-desc"])
        .halign(Align::Center)
        .build();
    let desc_lbl = Label::builder()
        .label(PROJECT_DESCRIPTION)
        .css_classes(["auth-desc"])
        .halign(Align::Center)
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .build();
    let author_lbl = Label::builder()
        .label(format!("Author: {}", AUTHOR))
        .css_classes(["auth-desc"])
        .halign(Align::Center)
        .build();

    app_card.append(&name_lbl);
    app_card.append(&version_lbl);
    app_card.append(&desc_lbl);
    app_card.append(&author_lbl);

    let links_card = build_card_container("Links & Updates");
    links_card.set_margin_bottom(GAP_LARGE);

    let link_btn = Button::builder()
        .label("Open GitHub")
        .css_classes(["git-btn"])
        .build();
    link_btn.connect_clicked(|_| {
        let _ = std::process::Command::new("xdg-open").arg(GITHUB_URL).spawn();
    });

    let latest_version_lbl = Label::builder()
        .label("Not Checked")
        .halign(Align::End)
        .hexpand(true)
        .css_classes(["app-about-value"])
        .build();

    let update_btn = Button::builder()
        .label("Check Update")
        .icon_name("software-update-symbolic")
        .focusable(true)
        .css_classes(["boost-btn-style"])
        .build();

    let open_dialog_rc = Rc::new(open_dialog_fn);
    let restore_dialog_rc = open_dialog_rc.clone();

    update_btn.connect_clicked(clone!(@weak update_btn, @weak latest_version_lbl => move |_| {
        update_btn.set_sensitive(false);
        update_btn.set_label("Checking...");

        let nested_dialog = open_dialog_rc.clone();
        let (tx, rx) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let output = std::process::Command::new("curl")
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
                Ok(_) => {
                    let _ = tx.send(Err("ServerError".to_string()));
                }
                Err(_) => {
                    let _ = tx.send(Err("NetworkError".to_string()));
                }
            }
        });

        glib::timeout_add_local(Duration::from_millis(100), move || {
            match rx.try_recv() {
                Ok(res) => {
                    update_btn.set_sensitive(true);
                    update_btn.set_label("Check Update");
                    let parent_window = update_btn.root().and_then(|r| r.downcast::<Window>().ok());

                    match res {
                        Ok(tag_name) => {
                            let remote_tag = tag_name.trim().trim_start_matches('v').to_string();
                            let native_tag = env!("CARGO_PKG_VERSION").trim().trim_start_matches('v');

                            latest_version_lbl.set_label(&tag_name);

                            if remote_tag == native_tag {
                                (*nested_dialog)(parent_window.as_ref(), "Up to Date", "Your Power Axiom installation is up to date.");
                            } else if is_remote_newer(&remote_tag, native_tag) {
                                (*nested_dialog)(parent_window.as_ref(), "Update Available", &format!("A newer version (v{}) is available on GitHub.", remote_tag));
                            } else {
                                (*nested_dialog)(parent_window.as_ref(), "Up to Date", "Your running version is newer than the latest published release.");
                            }
                        }
                        Err(e) => {
                            let msg = match e.as_str() {
                                "NetworkError" => "Could not run curl or reach GitHub. Ensure curl and internet access are available.",
                                "ParseError" => "Unexpected response format from GitHub API.",
                                _ => "GitHub API returned an error or rate limit was reached.",
                            };
                            (*nested_dialog)(parent_window.as_ref(), "Update Check Failed", msg);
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

    let git_row = create_row("GitHub Repository", &link_btn);
    let update_row = create_row("Update Management", &update_btn);

    let restore_btn = Button::builder()
        .label("Restore Baseline")
        .css_classes(["git-btn"])
        .build();
    restore_btn.connect_clicked(clone!(@weak restore_btn => move |_| {
        let parent_window = restore_btn.root().and_then(|r| r.downcast::<Window>().ok());
        let res = match crate::backend::BackendManager::global().lock() {
            Ok(mut mgr) => mgr.restore_baseline(None),
            Err(_) => Err(crate::backend::ApplyError::Failed(
                "Failed to acquire backend lock.".to_string(),
            )),
        };
        match res {
            Ok(report) => (*restore_dialog_rc)(
                parent_window.as_ref(),
                "Baseline Restored",
                &report.summary(),
            ),
            Err(crate::backend::ApplyError::NeedsSudoPassword(msg))
            | Err(crate::backend::ApplyError::Failed(msg)) => (*restore_dialog_rc)(
                parent_window.as_ref(),
                "Restore Baseline",
                &msg,
            ),
        }
    }));
    let restore_row = create_row("Initial System State", &restore_btn);

    links_card.append(&git_row);
    links_card.append(&update_row);
    links_card.append(&restore_row);

    let label_box = GtkBox::new(Orientation::Horizontal, GAP_SMALL);
    label_box.append(&Label::builder().label("Latest Release:").halign(Align::Start).build());
    label_box.append(&latest_version_lbl);
    links_card.append(&label_box);

    scroll_content.append(&appearance_card);
    scroll_content.append(&app_card);
    scroll_content.append(&links_card);

    scrolled_window.set_child(Some(&scroll_content));
    settings_panel.append(&scrolled_window);

    settings_panel
}
