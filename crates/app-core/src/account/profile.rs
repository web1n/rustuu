use rustuu_control_client::RouterBinding;
use serde_json::Value;
use uu_control::VirtualDevice;

use crate::error::{AppError, AppResult};
use crate::state::AppCore;
use rustuu_common::AppPreferences;

pub(super) fn router_binding(app: &AppCore) -> AppResult<RouterBinding> {
    let config = app.config.as_ref().ok_or(AppError::RouterNotConfigured)?;
    Ok(RouterBinding {
        router_type: uu_control::UU_ROUTER_TYPE.to_string(),
        router_mac: config.router_mac.clone(),
        router_model: uu_control::UU_ROUTER_MODEL.to_string(),
    })
}

pub(super) fn device_mac(app: &AppCore) -> AppResult<String> {
    let config = app.config.as_ref().ok_or(AppError::RouterNotConfigured)?;
    VirtualDevice::from_router_mac(&config.router_mac, &config.router_hostname)
        .map(|device| device.mac)
        .map_err(|error| AppError::Validation(error.to_string()))
}

pub(super) fn set_account_profile(
    app: &AppCore,
    value: &Value,
    account_override: Option<String>,
    session_valid: Option<bool>,
) -> AppResult<()> {
    let profile = value.get("user_info").unwrap_or(value);
    let text = |key: &str| {
        profile
            .get(key)
            .or_else(|| value.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let account = account_override.or_else(|| text("nickname").or_else(|| text("mobile")));
    let avatar = ["face_url", "avatar", "avatar_url", "head_url", "portrait"]
        .iter()
        .find_map(|key| text(key));
    if account.is_some() || avatar.is_some() || session_valid.is_some() {
        let mut state = app
            .account_state
            .lock()
            .map_err(|_| AppError::State("Account state lock is poisoned".into()))?;
        if let Some(account) = account {
            state.account = Some(account);
        }
        if let Some(avatar) = avatar {
            state.avatar = Some(avatar);
        }
        if let Some(session_valid) = session_valid {
            state.session_valid = session_valid;
        }
    }
    Ok(())
}

pub(super) fn save_router_session(app: &AppCore, session: Option<String>) -> AppResult<()> {
    let _write = app
        .config_write_lock
        .lock()
        .map_err(|_| AppError::State("Settings write lock is poisoned".into()))?;
    let preferences = app
        .preferences
        .lock()
        .map_err(|_| AppError::State("Application preferences lock is poisoned".into()))?
        .clone();
    let router_mac = app
        .config
        .as_ref()
        .map(|config| config.router_mac.clone())
        .ok_or(AppError::RouterNotConfigured)?;
    let account_state = app.account_state_snapshot()?;
    let settings = rustuu_common::RouterSettings {
        router_mac: Some(router_mac),
        sess: session,
        account: account_state.account,
        avatar: account_state.avatar,
        preferences,
    };
    write_settings(app, &settings)
}

pub(super) fn save_app_preferences(app: &AppCore, preferences: AppPreferences) -> AppResult<()> {
    let _write = app
        .config_write_lock
        .lock()
        .map_err(|_| AppError::State("Settings write lock is poisoned".into()))?;
    let mut settings = std::fs::read_to_string(&app.config_path)
        .ok()
        .and_then(|text| serde_json::from_str::<rustuu_common::RouterSettings>(&text).ok())
        .unwrap_or_default();
    settings.router_mac = Some(app.router_mac.clone());
    let account_state = app.account_state_snapshot()?;
    settings.account = account_state.account;
    settings.avatar = account_state.avatar;
    settings.preferences = preferences.clone();
    write_settings(app, &settings)?;
    *app.preferences
        .lock()
        .map_err(|_| AppError::State("Application preferences lock is poisoned".into()))? =
        preferences;
    Ok(())
}

fn write_settings(app: &AppCore, settings: &rustuu_common::RouterSettings) -> AppResult<()> {
    crate::config::save_settings_file(&app.config_path, settings).map_err(AppError::Settings)
}

pub(super) fn account_name(login: &Value, userinfo: &Value) -> Option<String> {
    login
        .get("user_info")
        .and_then(|value| {
            value
                .get("account")
                .or_else(|| value.get("mobile"))
                .or_else(|| value.get("nickname"))
        })
        .and_then(Value::as_str)
        .or_else(|| {
            userinfo
                .get("nickname")
                .or_else(|| userinfo.get("mobile"))
                .and_then(Value::as_str)
        })
        .map(str::to_string)
}
