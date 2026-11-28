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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_CONFIG_ID: AtomicU64 = AtomicU64::new(0);

    fn config_path() -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!(
                "rustuu-settings-{}-{}",
                std::process::id(),
                NEXT_CONFIG_ID.fetch_add(1, Ordering::Relaxed)
            ))
            .join("config.json")
    }

    #[tokio::test]
    async fn updated_preferences_are_persisted_and_loaded_by_a_new_app() {
        let path = config_path();
        let app = AppCore::load(path.clone());
        app.update_setting("auto_system_proxy", SettingData::Boolean(false))
            .await
            .unwrap();
        if AUTO_TUN.is_supported() {
            app.update_setting("auto_tun", SettingData::Boolean(false))
                .await
                .unwrap();
        }
        app.update_setting("mixed_proxy_port", SettingData::Number(12345))
            .await
            .unwrap();

        let expected = AppPreferences {
            auto_system_proxy: false,
            auto_tun: !AUTO_TUN.is_supported(),
            mixed_proxy_port: 12345,
        };
        assert_eq!(app.preferences(), expected);
        assert_eq!(
            app.setting("mixed_proxy_port").unwrap(),
            SettingData::Number(12345)
        );

        let reloaded = AppCore::load(path.clone());
        assert_eq!(reloaded.preferences(), expected);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_setting_updates_preserve_each_change() {
        let path = config_path();
        let app = AppCore::load(path.clone());
        let proxy_app = app.clone();
        let port_app = app.clone();

        let (proxy, port) = tokio::join!(
            tokio::spawn(async move {
                proxy_app
                    .update_setting("auto_system_proxy", SettingData::Boolean(false))
                    .await
            }),
            tokio::spawn(async move {
                port_app
                    .update_setting("mixed_proxy_port", SettingData::Number(12345))
                    .await
            }),
        );
        proxy.unwrap().unwrap();
        port.unwrap().unwrap();

        assert!(!app.preferences().auto_system_proxy);
        assert_eq!(app.preferences().mixed_proxy_port, 12345);
        let reloaded = AppCore::load(path.clone());
        assert!(!reloaded.preferences().auto_system_proxy);
        assert_eq!(reloaded.preferences().mixed_proxy_port, 12345);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn rejects_zero_mixed_proxy_port() {
        let path = config_path();
        let app = AppCore::load(path.clone());
        assert!(matches!(
            app.update_setting("mixed_proxy_port", SettingData::Number(0)).await,
            Err(AppError::Validation(message)) if message.contains("between 1 and 65535")
        ));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
