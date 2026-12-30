use glib::clone;
use gtk4::prelude::*;
use gtk4::{
    Align, Box, Button, Label, Orientation, PasswordEntry, PolicyType, ProgressBar,
    ScrolledWindow, Window,
};
use std::cell::RefCell;
use std::time::Duration;

use crate::backend::{ApplyError, BackendManager, Profile};
use crate::config;
use crate::ui::custom_setup;

thread_local! {
    static ACTIVE_BUTTON: RefCell<Option<Button>> = const { RefCell::new(None) };
}

fn open_info_dialog(parent_win: Option<&Window>, title: &str, text: &str) {
    let dialog = Window::builder()
        .title(title)
        .modal(true)
        .default_width(460)
        .default_height(280)
        .resizable(true)
        .build();
    dialog.add_css_class("auth-win");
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
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .child(&lbl_desc)
        .build();

    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("boost-btn-style");
    close_btn.set_halign(Align::Center);
    close_btn.connect_clicked(clone!(@weak dialog => move |_| dialog.close()));

    vbox.append(&lbl_title);
    vbox.append(&scroll);
    vbox.append(&close_btn);
    dialog.set_child(Some(&vbox));
    dialog.present();
}

fn mark_button_active(btn: &Button) {
    ACTIVE_BUTTON.with(|cell| {
        if let Some(old_btn) = cell.borrow_mut().take() {
            old_btn.remove_css_class("rail-segment-active");
        }
        btn.add_css_class("rail-segment-active");
        *cell.borrow_mut() = Some(btn.clone());
    });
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

    let is_already_active = ACTIVE_BUTTON.with(|cell| cell.borrow().as_ref() == Some(target_btn));
    if is_already_active && target_enum != Profile::Custom {
        open_info_dialog(
            root_win_opt.as_ref(),
            "Profile Active",
            "This mode is already selected. Choose another profile to change limits.",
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
        .default_width(500)
        .default_height(460)
        .resizable(true)
        .build();
    dialog.add_css_class("auth-win");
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
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .child(&preview_card)
        .build();
    vbox.append(&scroll);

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
        apply_profile_async(&parent_box, &target_btn, &profile_owned, target_enum, pwd_opt);
    }));

    pwd_entry.connect_activate(clone!(@weak apply_btn => move |_| {
        apply_btn.activate();
    }));

    btn_row.append(&cancel_btn);
    btn_row.append(&apply_btn);
    vbox.append(&btn_row);

    dialog.set_child(Some(&vbox));
    dialog.present();
}

fn open_sudo_fallback_dialog(
    parent_box: &Box,
    target_btn: &Button,
    profile_name: &str,
    target_enum: Profile,
    reason: &str,
) {
    let root_win_opt = parent_box.root().and_then(|r| r.downcast::<Window>().ok());
    let dialog = Window::builder()
        .title("Administrator Authentication")
        .modal(true)
        .default_width(420)
        .default_height(240)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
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
        apply_profile_async(&parent_box, &target_btn, &profile_owned, target_enum, Some(pwd));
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

fn apply_profile_async(
    parent_box: &Box,
    target_btn: &Button,
    profile_name: &str,
    target_enum: Profile,
    sudo_password: Option<String>,
) {
    let root_win_opt = parent_box.root().and_then(|r| r.downcast::<Window>().ok());
    let root_win_weak = root_win_opt.as_ref().map(|w| w.downgrade());

    let dialog = Window::builder()
        .title(format!("Applying {}", profile_name))
        .modal(true)
        .default_width(400)
        .default_height(190)
        .resizable(false)
        .build();
    dialog.add_css_class("auth-win");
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

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let res = match BackendManager::global().lock() {
            Ok(mut manager) => manager.apply_profile(target_enum, sudo_password.as_deref()),
            Err(_) => Err(ApplyError::Failed(
                "Failed to acquire backend lock.".to_string(),
            )),
        };
        drop(sudo_password);
        let _ = tx.send(res);
    });

    let profile_owned = profile_name.to_string();
    glib::timeout_add_local(
        Duration::from_millis(120),
        clone!(@weak dialog, @weak progress_bar, @weak parent_box, @strong target_btn, @strong root_win_weak => @default-return glib::ControlFlow::Break, move || {
            match rx.try_recv() {
                Ok(Ok(report)) => {
                    mark_button_active(&target_btn);
                    dialog.close();
                    let parent = root_win_weak.as_ref().and_then(|w| w.upgrade());
                    open_info_dialog(parent.as_ref(), "Profile Applied", &report.summary());
                    glib::ControlFlow::Break
                }
                Ok(Err(ApplyError::NeedsSudoPassword(reason))) => {
                    dialog.close();
                    open_sudo_fallback_dialog(&parent_box, &target_btn, &profile_owned, target_enum, &reason);
                    glib::ControlFlow::Break
                }
                Ok(Err(ApplyError::Failed(err_msg))) => {
                    dialog.close();
                    let parent = root_win_weak.as_ref().and_then(|w| w.upgrade());
                    open_info_dialog(parent.as_ref(), "Execution Error", &err_msg);
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    progress_bar.pulse();
                    glib::ControlFlow::Continue
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    dialog.close();
                    let parent = root_win_weak.as_ref().and_then(|w| w.upgrade());
                    open_info_dialog(parent.as_ref(), "Execution Error", "Background worker terminated unexpectedly.");
                    glib::ControlFlow::Break
                }
            }
        }),
    );
}

fn profile_caption(profile: Profile) -> &'static str {
    match profile {
        Profile::UltraSave => "Ultra Save — 45% CPU cap, Turbo off, deep bus & iGPU power saving",
        Profile::Save => "Save — 75% CPU cap, power-efficiency EPP, USB/Wi-Fi saving",
        Profile::Balanced => "Balanced — Adaptive dynamic scaling across CPU, GPU, and I/O",
        Profile::Performance => "Performance — Full clocks, Turbo on, low-latency throughput",
        Profile::Custom => "Custom Setup — User-defined safety-bounded hardware overrides",
    }
}

pub fn create() -> Box {
    let main_vbox = Box::new(Orientation::Vertical, 10);
    main_vbox.set_halign(Align::Center);
    main_vbox.set_margin_top(6);

    let rail = Box::new(Orientation::Horizontal, 6);
    rail.add_css_class("profile-rail");
    rail.set_halign(Align::Center);
    rail.set_homogeneous(true);

    let btn_ultra_save = Button::builder()
        .label("Ultra Save")
        .css_classes(["rail-segment"])
        .focusable(false)
        .build();
    let btn_save = Button::builder()
        .label("Save")
        .css_classes(["rail-segment"])
        .focusable(false)
        .build();
    let btn_balanced = Button::builder()
        .label("Balanced")
        .css_classes(["rail-segment"])
        .focusable(false)
        .build();
    let btn_perf = Button::builder()
        .label("Performance")
        .css_classes(["rail-segment"])
        .focusable(false)
        .build();
    let btn_custom_setup = Button::builder()
        .label("Custom")
        .css_classes(["rail-segment"])
        .focusable(false)
        .build();

    rail.append(&btn_ultra_save);
    rail.append(&btn_save);
    rail.append(&btn_balanced);
    rail.append(&btn_perf);
    rail.append(&btn_custom_setup);

    let saved = config::load_profile();
    let caption_lbl = Label::builder()
        .label(profile_caption(saved))
        .css_classes(["rail-caption"])
        .halign(Align::Center)
        .build();

    match saved {
        Profile::Custom => mark_button_active(&btn_custom_setup),
        Profile::Balanced => mark_button_active(&btn_balanced),
        Profile::Performance => mark_button_active(&btn_perf),
        Profile::UltraSave => mark_button_active(&btn_ultra_save),
        Profile::Save => mark_button_active(&btn_save),
    }

    btn_custom_setup.connect_clicked(clone!(@weak main_vbox, @weak caption_lbl, @strong btn_custom_setup => move |_| {
        let root_w = main_vbox.root().and_then(|r| r.downcast::<Window>().ok());
        let parent_clone = main_vbox.clone();
        let btn_clone = btn_custom_setup.clone();
        let cap_clone = caption_lbl.clone();
        custom_setup::open(root_w.as_ref(), move || {
            cap_clone.set_label(profile_caption(Profile::Custom));
            open_confirm_profile_dialog(
                &parent_clone,
                &btn_clone,
                "Custom Setup",
                "Applies your saved per-subsystem overrides within safe hardware bounds.",
                Profile::Custom,
            );
        });
    }));

    btn_perf.connect_clicked(clone!(@weak main_vbox, @weak caption_lbl, @strong btn_perf => move |_| {
        caption_lbl.set_label(profile_caption(Profile::Performance));
        open_confirm_profile_dialog(
            &main_vbox,
            &btn_perf,
            "Performance",
            "Unlocks maximum CPU frequency, Turbo Boost, high GPU target, and low-latency I/O.",
            Profile::Performance,
        );
    }));

    btn_save.connect_clicked(clone!(@weak main_vbox, @weak caption_lbl, @strong btn_save => move |_| {
        caption_lbl.set_label(profile_caption(Profile::Save));
        open_confirm_profile_dialog(
            &main_vbox,
            &btn_save,
            "Save",
            "Caps CPU frequency to 75%, prioritizes power efficiency, and enables bus/Wi-Fi saving.",
            Profile::Save,
        );
    }));

    btn_balanced.connect_clicked(clone!(@weak main_vbox, @weak caption_lbl, @strong btn_balanced => move |_| {
        caption_lbl.set_label(profile_caption(Profile::Balanced));
        open_confirm_profile_dialog(
            &main_vbox,
            &btn_balanced,
            "Balanced",
            "Restores dynamic defaults across CPU, GPU, PCIe, and storage subsystems.",
            Profile::Balanced,
        );
    }));

    btn_ultra_save.connect_clicked(clone!(@weak main_vbox, @weak caption_lbl, @strong btn_ultra_save => move |_| {
        caption_lbl.set_label(profile_caption(Profile::UltraSave));
        open_confirm_profile_dialog(
            &main_vbox,
            &btn_ultra_save,
            "Ultra Save",
            "Aggressive laptop battery saver: caps CPU to 45%, disables Turbo Boost, throttles iGPU safely, and activates deep power saving across buses.",
            Profile::UltraSave,
        );
    }));

    main_vbox.append(&rail);
    main_vbox.append(&caption_lbl);
    main_vbox
}
