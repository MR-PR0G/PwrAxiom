use std::sync::{Mutex, OnceLock};

use crate::backend::hardware::HardwareManager;
use crate::backend::profiles::{
    ApplyError, ApplyReport, CustomConfig, PreviewItem, Profile, ProfileRegistry,
};
use crate::config;

pub struct BackendManager {
    current_profile: Profile,
    custom_config: CustomConfig,
    hardware: HardwareManager,
}

impl BackendManager {
    fn new() -> Self {
        Self {
            current_profile: config::load_profile(),
            custom_config: config::load_custom_config(),
            hardware: HardwareManager::new(),
        }
    }

    pub fn global() -> &'static Mutex<Self> {
        static INSTANCE: OnceLock<Mutex<BackendManager>> = OnceLock::new();
        INSTANCE.get_or_init(|| Mutex::new(Self::new()))
    }

    pub fn current_profile(&self) -> Profile {
        self.current_profile
    }

    pub fn hardware(&self) -> &HardwareManager {
        &self.hardware
    }

    pub fn custom_config(&self) -> CustomConfig {
        self.custom_config.clone()
    }

    pub fn set_custom_config(&mut self, cfg: CustomConfig) {
        let clamped = cfg.clamped(self.hardware.cpu_count());
        config::save_custom_config(&clamped);
        self.custom_config = clamped;
    }

    pub fn preview_profile(&self, profile: Profile) -> Vec<PreviewItem> {
        ProfileRegistry::preview(profile, &self.hardware, &self.custom_config)
    }

    pub fn record_applied_profile(&mut self, profile: Profile) {
        self.current_profile = profile;
        config::save_profile(profile);
    }

    pub fn apply_profile(
        &mut self,
        profile: Profile,
        sudo_password: Option<&str>,
    ) -> Result<ApplyReport, ApplyError> {
        let report =
            ProfileRegistry::apply(profile, &self.hardware, &self.custom_config, sudo_password)?;
        self.record_applied_profile(profile);
        Ok(report)
    }

    pub fn restore_baseline(
        &mut self,
        sudo_password: Option<&str>,
    ) -> Result<ApplyReport, ApplyError> {
        ProfileRegistry::restore_baseline(sudo_password)
    }
}
