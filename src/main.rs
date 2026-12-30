use gtk4::prelude::*;
use gtk4::{Application, CssProvider, PolicyType, ScrolledWindow, gdk};
use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

pub mod backend;
pub mod config;
pub mod ui;

fn main() -> ExitCode {
    println!("Probing hardware sensors...");
    let receiver = Rc::new(RefCell::new(Some(
        ui::dashboard::init_and_start_hardware_polling(),
    )));
    println!("Hardware probe initialized. Starting GUI...");

    let app = Application::builder()
        .application_id("com.pwraxiom.monitor")
        .build();

    app.connect_startup(|_| {
        let provider = CssProvider::new();
        provider.load_from_data(include_str!("ui/style.css"));
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });

    app.connect_activate(move |app| {
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Power Axiom")
            .default_width(1050)
            .default_height(780)
            .build();

        let rx = receiver.borrow_mut().take().expect("App activated twice?");

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        root_box.set_halign(gtk4::Align::Center);
        root_box.set_valign(gtk4::Align::Start);
        root_box.set_margin_top(28);
        root_box.set_margin_bottom(28);
        root_box.set_margin_start(20);
        root_box.set_margin_end(20);

        let dashboard_widget = ui::dashboard::create(rx);
        root_box.append(&dashboard_widget);

        let controls_widget = ui::controls::create();
        root_box.append(&controls_widget);

        let scrolled = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .child(&root_box)
            .build();

        window.set_child(Some(&scrolled));
        ui::dashboard::load_saved_theme();
        window.present();
    });

    app.run();
    ExitCode::SUCCESS
}
