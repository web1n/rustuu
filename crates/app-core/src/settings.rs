use rustuu_common::{AppPreferences, SettingData, AUTO_SYSTEM_PROXY, AUTO_TUN, MIXED_PROXY_PORT};

use crate::error::{AppError, AppResult};
use crate::state::AppCore;

impl AppCore {
    fn preferences(&self) -> AppPreferences {
        self.preferences
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn setting(&self, key: &str) -> AppResult<SettingData> {
        let preferences = self
            .preferences
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match key {
            "auto_system_proxy" => Ok(SettingData::Boolean(preferences.auto_system_proxy)),
            "auto_tun" if AUTO_TUN.is_supported() => Ok(SettingData::Boolean(preferences.auto_tun)),
            "mixed_proxy_port" => Ok(SettingData::Number(preferences.mixed_proxy_port)),
            "auto_tun" => Err(AppError::Validation(
                "Setting is not supported on this platform".into(),
            )),
            _ => Err(AppError::Validation(format!("Unknown setting: {key}"))),
        }
    }

    pub async fn update_setting(&self, key: &str, value: SettingData) -> AppResult<SettingData> {
        let _settings = self.settings_write_lock.lock().await;
        let current = self.preferences();
        let mut updated = current;
        match (key, value) {
            ("auto_system_proxy", SettingData::Boolean(value)) => {
                AUTO_SYSTEM_PROXY
                    .validate(&value)
                    .map_err(AppError::Validation)?;
                updated.auto_system_proxy = value;
            }
            ("auto_tun", SettingData::Boolean(value)) if AUTO_TUN.is_supported() => {
                AUTO_TUN.validate(&value).map_err(AppError::Validation)?;
                updated.auto_tun = value;
            }
            ("mixed_proxy_port", SettingData::Number(value)) => {
                MIXED_PROXY_PORT
                    .validate(&value)
                    .map_err(AppError::Validation)?;
                updated.mixed_proxy_port = value;
            }
            ("auto_tun", _) if !AUTO_TUN.is_supported() => {
                return Err(AppError::Validation(
                    "Setting is not supported on this platform".into(),
                ));
            }
            ("auto_system_proxy" | "auto_tun", _) => {
                return Err(AppError::Validation(format!("{key} must be a boolean")));
            }
            ("mixed_proxy_port", _) => {
                return Err(AppError::Validation(
                    "mixed_proxy_port must be a number".into(),
                ));
            }
            _ => return Err(AppError::Validation(format!("Unknown setting: {key}"))),
        }

        super::account::save_preferences(self, updated)?;
        self.setting(key)
    }
}
