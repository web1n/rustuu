mod auth;
mod monitor;
mod profile;
mod session;

use crate::error::AppResult;
use crate::state::AppCore;
use rustuu_common::AppPreferences;

pub(crate) use monitor::start_session_monitor;

pub(crate) fn save_preferences(app: &AppCore, preferences: AppPreferences) -> AppResult<()> {
    profile::save_app_preferences(app, preferences)
}
