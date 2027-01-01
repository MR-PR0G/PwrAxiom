use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box, Button, Label, Orientation, Overlay, PasswordEntry, PolicyType, ProgressBar,
    Revealer, ScrolledWindow, Window,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::backend::{ApplyError, BackendManager, Profile};
use crate::config;
use crate::ui::custom_setup;

thread_local! {
    static CUSTOM_INDICATOR: RefCell<Option<(ScrolledWindow, Label)>> = const { RefCell::new(None) };
    static CUSTOM_REVEALER: RefCell<Option<(Revealer, Button)>> = const { RefCell::new(None) };
    static CUSTOM_PANEL_OPEN: RefCell<bool> = const { RefCell::new(false) };
    static DOCK_BUTTONS: RefCell<Vec<(Profile, Button)>> = const { RefCell::new(Vec::new()) };
    static DOCK_PARENT: RefCell<Option<Box>> = const { RefCell::new(None) };
}

fn animate_custom_panel(open: bool) {
    CUSTOM_REVEALER.with(|cell| {
        if let Some((revealer, btn)) = cell.borrow().as_ref() {
            revealer.set_reveal_child(open);
            if open && !btn.has_css_class("mode-btn-active") {
                btn.add_css_class("mode-btn-custom-open");
            } else if !open {
                btn.remove_css_class("mode-btn-custom-open");
            }
        }
    });
}

fn open_info_dialog(
    parent_win: Option<&Window>,
    title: &str,
    text: &str,
    auto_close_secs: Option<u32>,
) {
    let dialog = Window::builder()
        .title(title)
        .modal(true)
        .default_width(440)
        .default_height(240)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(parent) = parent_win {
        dialog.set_transient_for(Some(parent));
    }

    let vbox = Box::new(Orientation::Vertical, 14);
    vbox.set_margin_top(24);
    vbox.set_margin_bottom(24);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);

    let lbl_title = Label::builder()
        .label(title)
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();

    let lbl_desc = Label::builder()
        .label(text)
        .css_classes(["auth-desc"])
        .wrap(true)
        .justify(gtk4::Justification::Left)
        .halign(Align::Start)
        .build();

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&lbl_desc)
        .build();

    let scroll_overlay = Overlay::new();
    scroll_overlay.set_vexpand(true);
    scroll_overlay.set_child(Some(&scroll));
    let fade = Box::new(Orientation::Vertical, 0);
    fade.add_css_class("scroll-fade-bottom");
    fade.set_height_request(28);
    fade.set_valign(Align::End);
    fade.set_can_target(false);
    scroll_overlay.add_overlay(&fade);

    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("boost-btn-style");
    close_btn.set_halign(Align::Center);
    close_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    let countdown_bar = ProgressBar::builder()
        .css_classes(["countdown-bar"])
        .hexpand(true)
        .build();

    vbox.append(&lbl_title);
    vbox.append(&scroll_overlay);

    if let Some(secs) = auto_close_secs {
        let total = secs.max(1) as f64;
        let started = Instant::now();
        let closed = Rc::new(std::cell::Cell::new(false));
        let closed_flag = closed.clone();
        dialog.connect_close_request(move |_| {
            closed_flag.set(true);
            glib::Propagation::Proceed
        });
        close_btn.set_label(&format!("Close ({})", secs));
        countdown_bar.set_fraction(1.0);
        vbox.append(&countdown_bar);
        glib::timeout_add_local(
            Duration::from_millis(50),
            clone!(
                @weak dialog, @weak close_btn, @weak countdown_bar
                => @default-return glib::ControlFlow::Break, move || {
                    if closed.get() || !dialog.is_visible() {
                        return glib::ControlFlow::Break;
                    }
                    let elapsed = started.elapsed().as_secs_f64();
                    let remaining = (total - elapsed).max(0.0);
                    countdown_bar.set_fraction((remaining / total).clamp(0.0, 1.0));
                    close_btn.set_label(&format!("Close ({})", (remaining.ceil() as u32).max(1)));
                    if remaining <= 0.0 {
                        dialog.close();
                        return glib::ControlFlow::Break;
                    }
                    glib::ControlFlow::Continue
                }
            ),
        );
    }

    vbox.append(&close_btn);
    dialog.set_child(Some(&vbox));
    dialog.present();
}

fn set_custom_active_visual(active: bool) {
    CUSTOM_INDICATOR.with(|cell| {
        if let Some((panel, badge)) = cell.borrow().as_ref() {
            badge.set_visible(false);
            if active {
                panel.add_css_class("custom-inline-panel-active");
            } else {
                panel.remove_css_class("custom-inline-panel-active");
            }
        }
    });
}

fn set_custom_panel_open(open: bool) {
    CUSTOM_PANEL_OPEN.with(|cell| {
        *cell.borrow_mut() = open;
    });
    animate_custom_panel(open);
}

fn set_active_profile(profile: Option<Profile>) {
    DOCK_BUTTONS.with(|cell| {
        for (btn_profile, btn) in cell.borrow().iter() {
            if Some(*btn_profile) == profile {
                btn.remove_css_class("mode-btn-custom-open");
                btn.add_css_class("mode-btn-active");
            } else {
                btn.remove_css_class("mode-btn-active");
            }
        }
    });
}

fn mark_profile_active(_btn: &Button, profile: Profile) {
    set_active_profile(Some(profile));
    set_custom_active_visual(profile == Profile::Custom);
    set_custom_panel_open(profile == Profile::Custom);
}

fn open_custom_panel() {
    set_active_profile(None);
    set_custom_active_visual(true);
    set_custom_panel_open(true);
}

#[allow(dead_code)]
fn close_custom_panel() {
    let saved = config::load_profile();
    set_active_profile(Some(saved));
    set_custom_active_visual(false);
    set_custom_panel_open(false);
}

/// Modern glass-themed confirmation dialog displaying exact `before → after`
/// changes for the chosen profile, plus an optional one-time sudo password field.
fn open_confirm_profile_dialog(
    parent_box: &Box,
    target_btn: &Button,
    profile_name: &str,
    description: &str,
    target_enum: Profile,
) {
    let root_win_opt = parent_box.root().and_then(|r| r.downcast::<Window>().ok());

    let is_already_active = target_btn.has_css_class("mode-btn-active");
    if is_already_active && target_enum != Profile::Custom {
        open_info_dialog(
            root_win_opt.as_ref(),
            "Profile Active",
            "This mode is already selected. Choose another profile to change limits.",
            None,
        );
        return;
    }

    let preview_items = match BackendManager::global().lock() {
        Ok(m) => m.preview_profile(target_enum),
        Err(_) => Vec::new(),
    };

    let dialog = Window::builder()
        .title(format!("Confirm {} Profile", profile_name))
        .modal(true)
        .default_width(480)
        .default_height(360)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(ref root_win) = root_win_opt {
        dialog.set_transient_for(Some(root_win));
    }

    let vbox = Box::new(Orientation::Vertical, 14);
    vbox.set_margin_top(24);
    vbox.set_margin_bottom(24);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);

    let title_lbl = Label::builder()
        .label(format!("Apply Profile: {}", profile_name))
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();
    let desc_lbl = Label::builder()
        .label(description)
        .css_classes(["auth-desc"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .halign(Align::Center)
        .build();

    vbox.append(&title_lbl);
    vbox.append(&desc_lbl);

    let preview_card = Box::new(Orientation::Vertical, 6);
    preview_card.add_css_class("preview-card");

    let header_lbl = Label::builder()
        .label("PLANNED CHANGES (CURRENT → TARGET)")
        .css_classes(["cpu-brand"])
        .halign(Align::Start)
        .build();
    preview_card.append(&header_lbl);

    if preview_items.is_empty() {
        preview_card.append(
            &Label::builder()
                .label("No tunable hardware parameters detected for this profile.")
                .css_classes(["auth-sub"])
                .halign(Align::Start)
                .build(),
        );
    } else {
        for item in &preview_items {
            let row = Box::new(Orientation::Horizontal, 10);
            row.add_css_class("preview-row");
            let k = Label::builder()
                .label(&item.subsystem)
                .css_classes(["preview-key"])
                .halign(Align::Start)
                .hexpand(true)
                .build();
            let v = Label::builder()
                .label(format!("{} → {}", item.current, item.target))
                .css_classes(["preview-val"])
                .halign(Align::End)
                .build();
            row.append(&k);
            row.append(&v);
            preview_card.append(&row);
        }
    }

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .min_content_height(250)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&preview_card)
        .build();

    let scroll_overlay = Overlay::new();
    scroll_overlay.set_vexpand(true);
    scroll_overlay.set_child(Some(&scroll));
    let fade = Box::new(Orientation::Vertical, 0);
    fade.add_css_class("scroll-fade-bottom");
    fade.set_height_request(28);
    fade.set_valign(Align::End);
    fade.set_can_target(false);
    scroll_overlay.add_overlay(&fade);
    vbox.append(&scroll_overlay);

    let pwd_entry = PasswordEntry::builder()
        .placeholder_text("Optional: one-time sudo password (for full kernel/GPU tweaks)")
        .css_classes(["auth-entry"])
        .hexpand(true)
        .build();
    pwd_entry.set_alignment(0.5);
    vbox.append(&pwd_entry);

    let btn_row = Box::new(Orientation::Horizontal, 12);
    btn_row.set_halign(Align::Center);
    let cancel_btn = Button::with_label("Cancel");
    cancel_btn.add_css_class("git-btn");
    let apply_btn = Button::with_label("Confirm & Apply");
    apply_btn.add_css_class("boost-btn-style");

    cancel_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    let profile_owned = profile_name.to_string();
    apply_btn.connect_clicked(clone!(@weak dialog, @weak pwd_entry, @weak parent_box, @strong target_btn => move |_| {
        let pwd = pwd_entry.text().to_string();
        pwd_entry.set_text("");
        let pwd_opt = if pwd.is_empty() { None } else { Some(pwd) };
        dialog.close();
        apply_profile_async(&parent_box, &target_btn, &profile_owned, target_enum, pwd_opt, None);
    }));

    pwd_entry.connect_activate(clone!(@weak apply_btn => move |_| {
        apply_btn.activate();
    }));

    btn_row.append(&cancel_btn);
    btn_row.append(&apply_btn);
    vbox.append(&btn_row);

    dialog.set_child(Some(&vbox));
    dialog.present();
    pwd_entry.grab_focus();
}

fn open_sudo_fallback_dialog(
    parent_box: &Box,
    target_btn: &Button,
    profile_name: &str,
    target_enum: Profile,
    reason: &str,
    stop_services: Option<Vec<String>>,
) {
    let root_win_opt = parent_box.root().and_then(|r| r.downcast::<Window>().ok());
    let dialog = Window::builder()
        .title("Administrator Authentication")
        .modal(true)
        .default_width(400)
        .default_height(210)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(ref root_win) = root_win_opt {
        dialog.set_transient_for(Some(root_win));
    }

    let vbox = Box::new(Orientation::Vertical, 12);
    vbox.set_margin_top(24);
    vbox.set_margin_bottom(24);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);
    vbox.set_valign(Align::Center);
    vbox.set_halign(Align::Center);

    let title_lbl = Label::builder()
        .label(format!("Apply {}", profile_name))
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

    let btn_row = Box::new(Orientation::Horizontal, 12);
    btn_row.set_halign(Align::Center);
    let cancel_btn = Button::with_label("Cancel");
    cancel_btn.add_css_class("git-btn");
    let apply_btn = Button::with_label("Apply");
    apply_btn.add_css_class("boost-btn-style");

    cancel_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    let profile_owned = profile_name.to_string();
    apply_btn.connect_clicked(clone!(@weak dialog, @weak pwd_entry, @weak parent_box, @strong target_btn => move |_| {
        let pwd = pwd_entry.text().to_string();
        if pwd.is_empty() {
            return;
        }
        pwd_entry.set_text("");
        dialog.close();
        apply_profile_async(&parent_box, &target_btn, &profile_owned, target_enum, Some(pwd), stop_services.clone());
    }));

    pwd_entry.connect_activate(clone!(@weak apply_btn => move |_| {
        apply_btn.activate();
    }));

    btn_row.append(&cancel_btn);
    btn_row.append(&apply_btn);
    vbox.append(&title_lbl);
    vbox.append(&desc_lbl);
    vbox.append(&pwd_entry);
    vbox.append(&btn_row);
    dialog.set_child(Some(&vbox));
    dialog.present();
}

fn open_conflict_dialog(
    parent_box: &Box,
    target_btn: &Button,
    profile_name: &str,
    target_enum: Profile,
    services: Vec<String>,
    message: &str,
    sudo_password: Option<String>,
) {
    let root_win_opt = parent_box.root().and_then(|r| r.downcast::<Window>().ok());
    let dialog = Window::builder()
        .title("Conflicting Service Detected")
        .modal(true)
        .default_width(480)
        .default_height(320)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(ref root_win) = root_win_opt {
        dialog.set_transient_for(Some(root_win));
    }

    let vbox = Box::new(Orientation::Vertical, 14);
    vbox.set_margin_top(24);
    vbox.set_margin_bottom(24);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);

    let title_lbl = Label::builder()
        .label("Conflicting Service Detected")
        .css_classes(["auth-title"])
        .halign(Align::Center)
        .build();
    let desc_lbl = Label::builder()
        .label(message)
        .css_classes(["auth-desc"])
        .wrap(true)
        .justify(gtk4::Justification::Left)
        .halign(Align::Start)
        .build();

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .vexpand(true)
        .css_classes(["hidden-scroll"])
        .child(&desc_lbl)
        .build();

    let scroll_overlay = Overlay::new();
    scroll_overlay.set_vexpand(true);
    scroll_overlay.set_child(Some(&scroll));
    let fade = Box::new(Orientation::Vertical, 0);
    fade.add_css_class("scroll-fade-bottom");
    fade.set_height_request(28);
    fade.set_valign(Align::End);
    fade.set_can_target(false);
    scroll_overlay.add_overlay(&fade);

    let note_lbl = Label::builder()
        .label("Press Stop & Apply to disable and stop the listed service(s), then retry this profile automatically.")
        .css_classes(["auth-sub"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .halign(Align::Center)
        .build();

    let btn_row = Box::new(Orientation::Horizontal, 12);
    btn_row.set_halign(Align::Center);
    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("git-btn");
    close_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    let stop_label = if services.len() == 1 {
        "Stop Service & Apply"
    } else {
        "Stop Services & Apply"
    };
    let stop_btn = Button::with_label(stop_label);
    stop_btn.add_css_class("boost-btn-style");
    let profile_owned = profile_name.to_string();
    stop_btn.connect_clicked(clone!(@weak dialog, @weak parent_box, @strong target_btn => move |_| {
        dialog.close();
        apply_profile_async(
            &parent_box,
            &target_btn,
            &profile_owned,
            target_enum,
            sudo_password.clone(),
            Some(services.clone()),
        );
    }));

    btn_row.append(&close_btn);
    btn_row.append(&stop_btn);
    vbox.append(&title_lbl);
    vbox.append(&scroll_overlay);
    vbox.append(&note_lbl);
    vbox.append(&btn_row);
    dialog.set_child(Some(&vbox));
    dialog.present();
}

fn apply_profile_async(
    parent_box: &Box,
    target_btn: &Button,
    profile_name: &str,
    target_enum: Profile,
    sudo_password: Option<String>,
    stop_services: Option<Vec<String>>,
) {
    let root_win_opt = parent_box.root().and_then(|r| r.downcast::<Window>().ok());
    let root_win_weak = root_win_opt.as_ref().map(|w| w.downgrade());
    let sudo_password_for_ui = sudo_password.clone();
    let stop_services_for_ui = stop_services.clone();

    let dialog = Window::builder()
        .title(format!("Applying {}", profile_name))
        .modal(true)
        .default_width(390)
        .default_height(165)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
    if config::load_theme_mode() == "light" {
        dialog.add_css_class("light-theme");
    }
    if let Some(ref root_win) = root_win_opt {
        dialog.set_transient_for(Some(root_win));
    }

    let vbox = Box::new(Orientation::Vertical, 12);
    vbox.set_margin_top(24);
    vbox.set_margin_bottom(24);
    vbox.set_margin_start(24);
    vbox.set_margin_end(24);
    vbox.set_valign(Align::Center);
    vbox.set_halign(Align::Center);

    let status_lbl = Label::builder()
        .label(format!("Applying {} Profile...", profile_name))
        .css_classes(["auth-title"])
        .build();
    let progress_bar = ProgressBar::builder()
        .css_classes(["mem-bar"])
        .hexpand(true)
        .width_request(320)
        .build();
    progress_bar.pulse();
    let sub_lbl = Label::builder()
        .label("Applying power daemon and hardware tuning rules...")
        .css_classes(["auth-sub"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .build();

    vbox.append(&status_lbl);
    vbox.append(&progress_bar);
    vbox.append(&sub_lbl);
    dialog.set_child(Some(&vbox));
    dialog.present();

    enum ApplyEvent {
        Progress {
            done: usize,
            total: usize,
            label: String,
        },
        Done(Result<crate::backend::ApplyReport, ApplyError>),
    }

    let custom_cfg = BackendManager::global()
        .lock()
        .map(|m| m.custom_config())
        .unwrap_or_default();

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let hw = crate::backend::HardwareManager::new();
        let tx_prog = tx.clone();
        let mut progress = move |done: usize, total: usize, label: &str| {
            let _ = tx_prog.send(ApplyEvent::Progress {
                done,
                total,
                label: label.to_string(),
            });
        };
        let res = match stop_services.as_deref() {
            Some(services) => crate::backend::profiles::ProfileRegistry::apply_with_progress_stopping(
                target_enum,
                &hw,
                &custom_cfg,
                sudo_password.as_deref(),
                services,
                &mut progress,
            ),
            None => crate::backend::profiles::ProfileRegistry::apply_with_progress(
                target_enum,
                &hw,
                &custom_cfg,
                sudo_password.as_deref(),
                &mut progress,
            ),
        };
        drop(sudo_password);
        let _ = tx.send(ApplyEvent::Done(res));
    });

    let profile_owned = profile_name.to_string();
    glib::timeout_add_local(
        Duration::from_millis(80),
        clone!(@weak dialog, @weak progress_bar, @weak sub_lbl, @weak parent_box, @strong target_btn, @strong root_win_weak => @default-return glib::ControlFlow::Break, move || {
            loop {
                match rx.try_recv() {
                    Ok(ApplyEvent::Progress { done, total, label }) => {
                        if total > 0 && done > 0 {
                            progress_bar.set_fraction((done as f64 / total as f64).clamp(0.0, 1.0));
                            sub_lbl.set_label(&format!("{}/{} • {}", done, total, label));
                        } else {
                            progress_bar.pulse();
                            sub_lbl.set_label(&label);
                        }
                    }
                    Ok(ApplyEvent::Done(Ok(report))) => {
                        if let Ok(mut mgr) = BackendManager::global().lock() {
                            mgr.record_applied_profile(target_enum);
                        }
                        mark_profile_active(&target_btn, target_enum);
                        dialog.close();
                        let parent = root_win_weak.as_ref().and_then(|w| w.upgrade());
                        open_info_dialog(
                            parent.as_ref(),
                            "Profile Applied",
                            &report.summary(),
                            Some(5),
                        );
                        return glib::ControlFlow::Break;
                    }
                    Ok(ApplyEvent::Done(Err(ApplyError::NeedsSudoPassword(reason)))) => {
                        dialog.close();
                        open_sudo_fallback_dialog(
                            &parent_box,
                            &target_btn,
                            &profile_owned,
                            target_enum,
                            &reason,
                            stop_services_for_ui.clone(),
                        );
                        return glib::ControlFlow::Break;
                    }
                    Ok(ApplyEvent::Done(Err(ApplyError::Conflict { services, message }))) => {
                        dialog.close();
                        open_conflict_dialog(
                            &parent_box,
                            &target_btn,
                            &profile_owned,
                            target_enum,
                            services,
                            &message,
                            sudo_password_for_ui.clone(),
                        );
                        return glib::ControlFlow::Break;
                    }
                    Ok(ApplyEvent::Done(Err(ApplyError::Failed(err_msg)))) => {
                        dialog.close();
                        let parent = root_win_weak.as_ref().and_then(|w| w.upgrade());
                        open_info_dialog(parent.as_ref(), "Execution Error", &err_msg, None);
                        return glib::ControlFlow::Break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if progress_bar.fraction() == 0.0 {
                            progress_bar.pulse();
                        }
                        return glib::ControlFlow::Continue;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        dialog.close();
                        let msg = "Background worker terminated unexpectedly while applying the profile.";
                        crate::backend::error_log::record("Apply", msg);
                        let parent = root_win_weak.as_ref().and_then(|w| w.upgrade());
                        open_info_dialog(
                            parent.as_ref(),
                            "Execution Error",
                            msg,
                            None,
                        );
                        return glib::ControlFlow::Break;
                    }
                }
            }
        }),
    );
}

fn profile_index(profile: Profile) -> usize {
    match profile {
        Profile::UltraSave => 0,
        Profile::Save => 1,
        Profile::Balanced => 2,
        Profile::Performance => 3,
        Profile::Custom => 4,
    }
}

fn profile_meta(profile: Profile) -> (&'static str, &'static str) {
    match profile {
        Profile::UltraSave => (
            "Ultra Save",
            "Aggressive laptop battery saver: safely offlines half of CPU cores (keeping cpu0 alive), caps CPU to 45%, disables Turbo Boost, throttles iGPU safely, and activates deep power saving across buses.",
        ),
        Profile::Save => (
            "Save",
            "Caps CPU frequency to 75%, disables Turbo Boost, prioritizes power efficiency, and enables bus/Wi-Fi saving.",
        ),
        Profile::Balanced => (
            "Balanced",
            "Restores dynamic defaults across CPU, GPU, PCIe, and storage subsystems.",
        ),
        Profile::Performance => (
            "Performance",
            "Unlocks maximum CPU frequency, Turbo Boost, high GPU target, and low-latency I/O.",
        ),
        Profile::Custom => (
            "Custom Setup",
            "Applies your saved per-subsystem overrides within safe hardware bounds.",
        ),
    }
}

/// Opens the profile confirmation dialog for a profile picked from the tray menu.
pub fn tray_select_profile(profile: Profile) {
    let Some(parent) = DOCK_PARENT.with(|cell| cell.borrow().clone()) else {
        return;
    };
    let btn = DOCK_BUTTONS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(p, _)| *p == profile)
            .map(|(_, btn)| btn.clone())
    });
    let Some(btn) = btn else {
        return;
    };
    if profile == Profile::Custom {
        open_custom_panel();
        if let Some(win) = parent.root().and_then(|r| r.downcast::<Window>().ok()) {
            win.present();
        }
        return;
    }
    let (title, desc) = profile_meta(profile);
    open_confirm_profile_dialog(&parent, &btn, title, desc, profile);
}

fn mode_button(label: &str, custom: bool) -> Button {
    let btn = Button::builder()
        .label(label)
        .focusable(false)
        .build();
    btn.add_css_class("mode-btn");
    if custom {
        btn.add_css_class("mode-btn-custom");
    }
    btn
}

pub fn create() -> Box {
    let main_vbox = Box::new(Orientation::Vertical, 0);
    main_vbox.set_halign(Align::Fill);
    main_vbox.set_valign(Align::Start);
    main_vbox.set_hexpand(true);
    main_vbox.set_vexpand(false);
    main_vbox.set_margin_top(0);
    main_vbox.set_margin_bottom(0);

    let saved = config::load_profile();

    let bar_row = Box::new(Orientation::Horizontal, 10);
    bar_row.set_hexpand(true);

    let dock = Box::new(Orientation::Horizontal, 4);
    dock.add_css_class("mode-dock");
    dock.set_homogeneous(true);
    dock.set_hexpand(true);

    let btn_ultra_save = mode_button("Ultra Save", false);
    let btn_save = mode_button("Save", false);
    let btn_balanced = mode_button("Balanced", false);
    let btn_perf = mode_button("Performance", false);
    let btn_custom = mode_button("Custom", true);

    let dock_btns = [
        (btn_ultra_save.clone(), Profile::UltraSave),
        (btn_save.clone(), Profile::Save),
        (btn_balanced.clone(), Profile::Balanced),
        (btn_perf.clone(), Profile::Performance),
        (btn_custom.clone(), Profile::Custom),
    ];

    DOCK_PARENT.with(|cell| {
        *cell.borrow_mut() = Some(main_vbox.clone());
    });
    DOCK_BUTTONS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.clear();
        for (btn, profile) in &dock_btns {
            list.push((*profile, btn.clone()));
        }
    });

    for (btn, profile) in dock_btns.iter().take(4) {
        let (title, desc) = profile_meta(*profile);
        let prof = *profile;
        btn.connect_clicked(clone!(@weak main_vbox, @strong btn => move |_| {
            open_confirm_profile_dialog(&main_vbox, &btn, title, desc, prof);
        }));
        dock.append(btn);
    }
    dock.append(&btn_custom);

    let revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(200)
        .reveal_child(saved == Profile::Custom)
        .vexpand(false)
        .valign(Align::Start)
        .build();

    let custom_btn_for_panel = btn_custom.clone();
    let parent_for_custom = main_vbox.clone();
    let (custom_panel, custom_badge) = custom_setup::build_inline_panel(
        saved == Profile::Custom,
        move || {
            let (title, desc) = profile_meta(Profile::Custom);
            open_confirm_profile_dialog(
                &parent_for_custom,
                &custom_btn_for_panel,
                title,
                desc,
                Profile::Custom,
            );
        },
        clone!(@weak revealer, @weak btn_custom => move || {
            revealer.set_reveal_child(false);
            btn_custom.remove_css_class("mode-btn-custom-open");
            CUSTOM_PANEL_OPEN.with(|cell| {
                *cell.borrow_mut() = false;
            });
        }),
    );
    revealer.set_child(Some(&custom_panel));
    CUSTOM_INDICATOR.with(|cell| {
        *cell.borrow_mut() = Some((custom_panel.clone(), custom_badge));
    });
    CUSTOM_REVEALER.with(|cell| {
        *cell.borrow_mut() = Some((revealer.clone(), btn_custom.clone()));
    });

    btn_custom.connect_clicked(clone!(@weak revealer, @weak btn_custom => move |_| {
        let next = !revealer.reveals_child();
        revealer.set_reveal_child(next);
        if next && !btn_custom.has_css_class("mode-btn-active") {
            btn_custom.add_css_class("mode-btn-custom-open");
        } else if !next {
            btn_custom.remove_css_class("mode-btn-custom-open");
        }
        CUSTOM_PANEL_OPEN.with(|cell| {
            *cell.borrow_mut() = next;
        });
    }));

    CUSTOM_PANEL_OPEN.with(|cell| {
        *cell.borrow_mut() = saved == Profile::Custom;
    });

    mark_profile_active(&dock_btns[profile_index(saved)].0, saved);

    bar_row.append(&dock);
    main_vbox.append(&bar_row);
    main_vbox.append(&revealer);
    main_vbox
}
