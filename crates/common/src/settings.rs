use serde::{Deserialize, Serialize};

use crate::config::DEFAULT_MIXED_PROXY_PORT;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettingType {
    Boolean,
    Text,
    Number { min: u16, max: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum SettingDefault {
    Boolean(bool),
    Number(u16),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum SettingData {
    Boolean(bool),
    Number(u16),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingInfo {
    pub key: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub setting_type: SettingType,
    pub default: SettingDefault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingMetadata {
    pub key: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub setting_type: SettingType,
    pub requires_tun: bool,
}

pub trait SettingValue: Clone {
    fn into_setting_default(self) -> SettingDefault;
}

impl SettingValue for bool {
    fn into_setting_default(self) -> SettingDefault {
        SettingDefault::Boolean(self)
    }
}

impl SettingValue for u16 {
    fn into_setting_default(self) -> SettingDefault {
        SettingDefault::Number(self)
    }
}

impl SettingValue for String {
    fn into_setting_default(self) -> SettingDefault {
        SettingDefault::Text(self)
    }
}

pub struct Setting<T: SettingValue> {
    metadata: SettingMetadata,
    default: fn() -> T,
    valid: fn(&T) -> Result<(), String>,
}

impl<T: SettingValue> Setting<T> {
    pub const fn new(
        metadata: SettingMetadata,
        default: fn() -> T,
        valid: fn(&T) -> Result<(), String>,
    ) -> Self {
        Self {
            metadata,
            default,
            valid,
        }
    }

    pub fn default_value(&self) -> T {
        (self.default)()
    }

    pub fn info(&self) -> SettingInfo {
        SettingInfo {
            key: self.metadata.key,
            label: self.metadata.label,
            group: self.metadata.group,
            setting_type: self.metadata.setting_type,
            default: self.default_value().into_setting_default(),
        }
    }

    pub fn is_supported(&self) -> bool {
        !self.metadata.requires_tun || cfg!(target_os = "linux")
    }

    pub fn validate(&self, value: &T) -> Result<(), String> {
        (self.valid)(value).map_err(|message| format!("{}: {message}", self.metadata.label))
    }
}

fn no_validation<T>(_: &T) -> Result<(), String> {
    Ok(())
}

fn default_true() -> bool {
    true
}

fn default_mixed_proxy_port() -> u16 {
    DEFAULT_MIXED_PROXY_PORT
}

fn valid_mixed_proxy_port(value: &u16) -> Result<(), String> {
    if *value == 0 {
        Err("must be between 1 and 65535".into())
    } else {
        Ok(())
    }
}

pub static AUTO_SYSTEM_PROXY: Setting<bool> = Setting::new(
    SettingMetadata {
        key: "auto_system_proxy",
        label: "System proxy",
        group: "Acceleration Settings",
        setting_type: SettingType::Boolean,
        requires_tun: false,
    },
    default_true,
    no_validation::<bool>,
);

pub static AUTO_TUN: Setting<bool> = Setting::new(
    SettingMetadata {
        key: "auto_tun",
        label: "Enable TUN",
        group: "Acceleration Settings",
        setting_type: SettingType::Boolean,
        requires_tun: true,
    },
    default_true,
    no_validation::<bool>,
);

pub static MIXED_PROXY_PORT: Setting<u16> = Setting::new(
    SettingMetadata {
        key: "mixed_proxy_port",
        label: "Mixed proxy port",
        group: "Acceleration Settings",
        setting_type: SettingType::Number {
            min: 1,
            max: u16::MAX,
        },
        requires_tun: false,
    },
    default_mixed_proxy_port,
    valid_mixed_proxy_port,
);

pub fn app_setting_definitions() -> Vec<SettingInfo> {
    let mut definitions = vec![AUTO_SYSTEM_PROXY.info()];
    if AUTO_TUN.is_supported() {
        definitions.push(AUTO_TUN.info());
    }
    definitions.push(MIXED_PROXY_PORT.info());
    definitions
}
