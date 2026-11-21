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

#[cfg(test)]
mod tests {
    use super::{AppPreferences, RouterSettings, DEFAULT_MIXED_PROXY_PORT};

    #[test]
    fn legacy_settings_load_without_profile_cache() {
        let settings: RouterSettings =
            serde_json::from_str(r#"{"router_mac":"aa:bb:cc:dd:ee:ff","sess":"sess"}"#).unwrap();
        assert_eq!(settings.router_mac.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(settings.sess.as_deref(), Some("sess"));
        assert_eq!(settings.account, None);
        assert_eq!(settings.avatar, None);
        assert!(settings.preferences.auto_system_proxy);
        assert!(settings.preferences.auto_tun);
        assert_eq!(
            settings.preferences.mixed_proxy_port,
            DEFAULT_MIXED_PROXY_PORT
        );
        let value = serde_json::to_value(&settings).unwrap();
        assert_eq!(value["auto_system_proxy"], true);
        assert_eq!(value["auto_tun"], true);
    }

    #[test]
    fn profile_cache_round_trips_through_settings() {
        let settings = RouterSettings {
            router_mac: Some("aa:bb:cc:dd:ee:ff".to_string()),
            sess: Some("sess".to_string()),
            account: Some("player".to_string()),
            avatar: Some("https://example.test/avatar.png".to_string()),
            preferences: AppPreferences {
                auto_system_proxy: false,
                auto_tun: false,
                mixed_proxy_port: 12345,
            },
        };
        let value = serde_json::to_value(&settings).unwrap();
        let restored: RouterSettings = serde_json::from_value(value).unwrap();
        assert_eq!(restored.router_mac.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(restored.sess.as_deref(), Some("sess"));
        assert_eq!(restored.account.as_deref(), Some("player"));
        assert!(!restored.preferences.auto_system_proxy);
        assert!(!restored.preferences.auto_tun);
        assert_eq!(restored.preferences.mixed_proxy_port, 12345);
        assert_eq!(
            restored.avatar.as_deref(),
            Some("https://example.test/avatar.png")
        );
    }
}
