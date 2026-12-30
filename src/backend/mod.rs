pub mod battery;
pub mod executor;
pub mod hardware;
pub mod manager;
pub mod memory;
pub mod profiles;
pub mod snapshot;
pub mod watchdog;

pub use battery::BatteryInfo;
pub use hardware::{HardwareCapabilities, HardwareManager};
pub use manager::BackendManager;
pub use profiles::{ApplyError, ApplyReport, CustomConfig, GpuMode, PreviewItem, Profile};
pub use snapshot::SystemBaseline;
pub use watchdog::{ProcessAlert, ProcessWatchdog};
