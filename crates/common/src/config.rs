use crate::settings::{AUTO_SYSTEM_PROXY, AUTO_TUN, MIXED_PROXY_PORT};
use serde::{Deserialize, Serialize};

pub const DEFAULT_MIXED_PROXY_PORT: u16 = 11451;

/// Persistent app preferences, kept separate from router and account settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AppPreferences {
    #[serde(default = "default_auto_system_proxy")]
    pub auto_system_proxy: bool,
    #[serde(default = "default_auto_tun")]
    pub auto_tun: bool,
    #[serde(default = "default_mixed_proxy_port")]
    pub mixed_proxy_port: u16,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            auto_system_proxy: AUTO_SYSTEM_PROXY.default_value(),
            auto_tun: AUTO_TUN.default_value(),
            mixed_proxy_port: MIXED_PROXY_PORT.default_value(),
        }
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct RouterSettings {
    pub router_mac: Option<String>,
    pub sess: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(flatten, default)]
    pub preferences: AppPreferences,
}

fn default_auto_system_proxy() -> bool {
    AUTO_SYSTEM_PROXY.default_value()
}

fn default_auto_tun() -> bool {
    AUTO_TUN.default_value()
}

fn default_mixed_proxy_port() -> u16 {
    MIXED_PROXY_PORT.default_value()
}
