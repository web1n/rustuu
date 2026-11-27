use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uu_control::ControlConfig;

use rustuu_common::{RouterSettings, MIXED_PROXY_PORT};

pub fn default_config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("RUSTUU_CONFIG_PATH") {
        return PathBuf::from(path);
    }

    dirs::config_dir()
        .map(|path| path.join("com.example.rustuu").join("config.json"))
        .unwrap_or_else(|| PathBuf::from("config.json"))
}

pub(crate) fn load_settings(path: &Path) -> (RouterSettings, Option<String>) {
    let (mut settings, load_error) = match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<RouterSettings>(&text) {
            Ok(settings) => (settings, None),
            Err(error) => (
                RouterSettings::default(),
                Some(format!("Invalid settings file {}: {error}", path.display())),
            ),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (RouterSettings::default(), None)
        }
        Err(error) => (
            RouterSettings::default(),
            Some(format!(
                "Could not read settings file {}: {error}",
                path.display()
            )),
        ),
    };
    if MIXED_PROXY_PORT
        .validate(&settings.preferences.mixed_proxy_port)
        .is_err()
    {
        settings.preferences.mixed_proxy_port = rustuu_common::DEFAULT_MIXED_PROXY_PORT;
    }
    if settings
        .router_mac
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .is_empty()
    {
        settings.router_mac = Some(generate_router_mac());
        if load_error.is_none() {
            if let Err(error) = save_settings_file(path, &settings) {
                return (
                    settings,
                    Some(format!("Could not initialize settings file: {error}")),
                );
            }
        }
    }
    (settings, load_error)
}

pub(crate) fn save_settings_file(path: &Path, settings: &RouterSettings) -> Result<(), String> {
    if path.exists() {
        let existing = std::fs::read_to_string(path)
            .map_err(|error| format!("Could not read settings file {}: {error}", path.display()))?;
        serde_json::from_str::<RouterSettings>(&existing).map_err(|error| {
            format!(
                "Refusing to overwrite invalid settings file {}: {error}",
                path.display()
            )
        })?;
    }

    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create settings directory: {error}"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("Could not create temporary settings file: {error}"))?;
    serde_json::to_writer_pretty(&mut temporary, settings)
        .map_err(|error| format!("Could not encode settings: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("Could not protect settings file: {error}"))?;
    }
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| format!("Could not flush temporary settings file: {error}"))?;

    temporary
        .persist(path)
        .map_err(|error| format!("Could not replace settings file: {error}"))?;
    Ok(())
}

pub(crate) fn build_runtime_config(
    settings: &RouterSettings,
) -> (Option<ControlConfig>, Option<String>, String) {
    let router_mac = settings
        .router_mac
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(generate_router_mac);
    match ControlConfig::from_router_mac(&router_mac) {
        Ok(config) => (Some(config), None, router_mac),
        Err(error) => (None, Some(error.to_string()), router_mac),
    }
}

pub(crate) fn generate_router_mac() -> String {
    let hostname = hostname::get()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let digest = Sha256::digest(format!("rustuu:{hostname}:{timestamp}").as_bytes());
    let mut bytes = [0u8; 6];
    bytes.copy_from_slice(&digest[..6]);
    bytes[0] = (bytes[0] & 0xfe) | 0x02;
    netip::MacAddr::from(bytes).to_string()
}

pub(crate) fn generate_device_id(router_mac: &str) -> String {
    let digest = Sha256::digest(format!("rustuu-device:{router_mac}").as_bytes());
    hex::encode(&digest[..8])
}

#[cfg(test)]
mod tests {
    use super::{build_runtime_config, load_settings, save_settings_file};
    use rustuu_common::{AppPreferences, RouterSettings};

    #[test]
    fn invalid_router_mac_is_reported_without_panicking() {
        let settings = RouterSettings {
            router_mac: Some("invalid".to_string()),
            sess: None,
            account: None,
            avatar: None,
            preferences: AppPreferences::default(),
        };
        let (config, error, mac) = build_runtime_config(&settings);
        assert!(config.is_none());
        assert!(error.is_some());
        assert_eq!(mac, "invalid");
    }

    #[test]
    fn malformed_settings_are_preserved_and_reported() {
        let directory = std::env::temp_dir().join(format!(
            "rustuu-invalid-config-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("config.json");
        let malformed = b"{ invalid json";
        std::fs::write(&path, malformed).unwrap();

        let (_, error) = load_settings(&path);

        assert!(error.is_some());
        assert_eq!(std::fs::read(&path).unwrap(), malformed);
        assert!(save_settings_file(&path, &RouterSettings::default()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), malformed);
        let _ = std::fs::remove_dir_all(directory);
    }
}
