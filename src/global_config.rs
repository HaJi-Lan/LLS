use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalConfig {
    pub update_mirror: String,
    pub friend_invitation: String,
    pub when_network_abnormal: String,
    pub when_network_error: String,
    pub home_client_clear: bool,
    pub costume_main: String,
    pub costume_realm: String,
    pub costume_carpbanner: String,
    pub costume_theme: String,
    pub costume_shikigami: String,
    pub costume_sign: String,
    pub costume_battle: String,
    pub costume_battle_scene: String,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            update_mirror: String::new(),
            friend_invitation: "accept".into(),
            when_network_abnormal: "wait_10s".into(),
            when_network_error: "restart".into(),
            home_client_clear: true,
            costume_main: "costume_main".into(),
            costume_realm: "costume_realm_default".into(),
            costume_carpbanner: "costume_carpbanner_default".into(),
            costume_theme: "costume_theme_default".into(),
            costume_shikigami: "costume_shikigami_default".into(),
            costume_sign: "costume_sign_default".into(),
            costume_battle: "costume_battle_default".into(),
            costume_battle_scene: "costume_battle_scene_default".into(),
        }
    }
}

impl GlobalConfig {
    pub fn load_default() -> Self {
        Self::default_path()
            .ok()
            .and_then(|path| fs::read(path).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    pub fn save_default(&self) -> Result<(), Box<dyn std::error::Error>> {
        let path = Self::default_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    fn default_path() -> Result<PathBuf, std::io::Error> {
        Ok(data_directory()?.join("global.json"))
    }
}

pub(crate) fn data_directory() -> Result<PathBuf, std::io::Error> {
    #[cfg(target_os = "windows")]
    let directory = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| std::io::Error::other("APPDATA is unavailable"))?;

    #[cfg(not(target_os = "windows"))]
    let directory = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or_else(|| std::io::Error::other("config directory is unavailable"))?;

    Ok(directory.join("LLS"))
}

#[cfg(test)]
mod tests {
    use super::GlobalConfig;

    #[test]
    fn defaults_match_reference_global_config() {
        let config = GlobalConfig::default();
        assert_eq!(config.friend_invitation, "accept");
        assert_eq!(config.when_network_abnormal, "wait_10s");
        assert!(config.home_client_clear);
    }

    #[test]
    fn older_partial_global_config_uses_defaults_for_new_fields() {
        let config: GlobalConfig =
            serde_json::from_str(r#"{"friend_invitation":"ignore"}"#).unwrap();
        assert_eq!(config.friend_invitation, "ignore");
        assert_eq!(config.costume_battle, "costume_battle_default");
        assert!(config.update_mirror.is_empty());
    }
}
