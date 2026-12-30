use gtk4::prelude::*;
use gtk4::{Application, CssProvider, PolicyType, ScrolledWindow, gdk};
use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

pub mod backend;
pub mod config;
pub mod ui;

/// Ultra-lightweight headless background daemon (`pwraxiom --daemon`).
/// Does NOT initialize GTK4; monitors AC/Battery transitions and runaway CPU processes.
fn run_daemon() -> ExitCode {
    println!("[pwraxiom-daemon] Started ultra-lightweight background monitor.");
    let hw = backend::HardwareManager::new();
    let caps = hw.probe();
    let mut watchdog = backend::ProcessWatchdog::new(85.0, 30, 300);
    let mut last_on_ac: Option<bool> = None;

    loop {
        let bat = backend::battery::read_battery_info();
        if bat.present {
            if last_on_ac != Some(bat.on_ac) {
                if last_on_ac.is_some() && caps.has_powerprofilesctl {
                    let target = if bat.on_ac { "balanced" } else { "power-saver" };
                    if backend::executor::execute_command("powerprofilesctl", &["set", target])
                        .is_ok()
                    {
                        println!(
                            "[pwraxiom-daemon] Power source changed (on_ac={}), switched PPD → {}",
                            bat.on_ac, target
                        );
                    }
                }
                last_on_ac = Some(bat.on_ac);
            }
        }

        let alerts = watchdog.check(caps.cpu_count);
        for alert in alerts {
            println!(
                "[pwraxiom-daemon] High CPU alert: {} (PID {}) {:.1}% for {}s",
                alert.name, alert.pid, alert.cpu_pct, alert.duration_secs
            );
            backend::watchdog::send_desktop_notification(&alert);
        }

        std::thread::sleep(Duration::from_secs(10));
    }
}

fn main() -> ExitCode {
    if std::env::args().any(|a| a == "--daemon") {
        return run_daemon();
    }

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
            .default_height(800)
            .build();

        let rx = receiver.borrow_mut().take().expect("App activated twice?");

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        root_box.set_halign(gtk4::Align::Center);
        root_box.set_valign(gtk4::Align::Start);
        root_box.set_margin_top(24);
        root_box.set_margin_bottom(24);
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
