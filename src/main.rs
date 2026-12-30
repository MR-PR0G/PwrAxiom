use gtk4::prelude::*;
use gtk4::{Application, CssProvider, gdk};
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
        if bat.present
            && last_on_ac != Some(bat.on_ac) {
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
            .default_width(980)
            .default_height(720)
            .build();

        let rx = receiver.borrow_mut().take().expect("App activated twice?");

        let root_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        // Centered max natural width on wide monitors; fills height cleanly so
        // the Monitoring Dashboard grows vertically while Custom Setup stays compact.
        root_box.set_halign(gtk4::Align::Center);
        root_box.set_valign(gtk4::Align::Fill);
        root_box.set_hexpand(false);
        root_box.set_vexpand(true);
        root_box.set_margin_top(10);
        root_box.set_margin_bottom(12);
        root_box.set_margin_start(16);
        root_box.set_margin_end(16);

        let dashboard_widget = ui::dashboard::create(rx);
        root_box.append(&dashboard_widget);

        let controls_widget = ui::controls::create();
        root_box.append(&controls_widget);

        // No outer ScrolledWindow: the UI is compact and responsive to fit cleanly
        // without spawning unwanted vertical or horizontal scrollbars.
        window.set_child(Some(&root_box));
        ui::dashboard::load_saved_theme();
        window.present();
    });

    app.run();
    ExitCode::SUCCESS
}
