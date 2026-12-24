use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::connections::TargetId;
use crate::tasks::{common::invite::BattleTaskSettings, SougenbiStage};

static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskProfile {
    pub id: u64,
    pub name: String,
    pub task_id: String,
    pub repeat_count: u32,
    pub target: Option<TargetId>,
    #[serde(default)]
    pub sougenbi_stage: SougenbiStage,
    #[serde(default)]
    pub orochi: BattleTaskSettings,
    #[serde(default)]
    pub instances: crate::tasks::instances::InstanceSettings,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileStore {
    next_id: u64,
    profiles: Vec<TaskProfile>,
}

#[derive(Debug)]
pub enum ProfileError {
    Io(std::io::Error),
    Json(serde_json::Error),
    ProfileNotFound(u64),
    ConfigDirectoryUnavailable,
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "无法访问任务配置文件：{error}"),
            Self::Json(error) => write!(formatter, "任务配置文件格式无效：{error}"),
            Self::ProfileNotFound(id) => write!(formatter, "任务配置 {id} 不存在"),
            Self::ConfigDirectoryUnavailable => {
                write!(formatter, "无法确定任务配置保存目录")
            }
        }
    }
}

impl std::error::Error for ProfileError {}

impl From<std::io::Error> for ProfileError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for ProfileError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self {
            next_id: 1,
            profiles: Vec::new(),
        }
    }
}

impl ProfileStore {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ProfileError> {
        match fs::read(path) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn open_default() -> Result<Self, ProfileError> {
        Self::load(Self::default_path()?)
    }

    pub fn save_default(&self) -> Result<(), ProfileError> {
        self.save(Self::default_path()?)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ProfileError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let temporary_path = temporary_path_for(path);
        let serialized = serde_json::to_vec_pretty(self)?;
        fs::write(&temporary_path, serialized)?;

        if let Err(error) = fs::rename(&temporary_path, path) {
            let _ = fs::remove_file(&temporary_path);
            return Err(error.into());
        }
        Ok(())
    }

    pub fn profiles(&self) -> &[TaskProfile] {
        &self.profiles
    }

    pub(crate) fn profiles_mut(&mut self) -> &mut [TaskProfile] {
        &mut self.profiles
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut TaskProfile> {
        self.profiles.iter_mut().find(|profile| profile.id == id)
    }

    pub fn create(&mut self, name: String, task_id: String, repeat_count: u32) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.profiles.push(TaskProfile {
            id,
            name,
            task_id,
            repeat_count,
            target: None,
            sougenbi_stage: SougenbiStage::default(),
            orochi: BattleTaskSettings::default(),
            instances: Default::default(),
        });
        id
    }

    pub fn rename(&mut self, id: u64, name: String) -> Result<(), ProfileError> {
        let profile = self.get_mut(id).ok_or(ProfileError::ProfileNotFound(id))?;
        profile.name = name;
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let Some(index) = self.profiles.iter().position(|profile| profile.id == id) else {
            return false;
        };
        self.profiles.remove(index);
        true
    }

    fn default_path() -> Result<PathBuf, ProfileError> {
        #[cfg(target_os = "windows")]
        let base_directory = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .ok_or(ProfileError::ConfigDirectoryUnavailable)?;

        #[cfg(not(target_os = "windows"))]
        let base_directory = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .ok_or(ProfileError::ConfigDirectoryUnavailable)?;

        Ok(base_directory.join("LLS").join("profiles.json"))
    }
}

fn temporary_path_for(path: &Path) -> PathBuf {
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(
        "{file_name}.{}.{}.tmp",
        std::process::id(),
        sequence
    ))
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::connections::TargetId;

    use super::ProfileStore;

    fn unique_temp_path(label: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("lls-{label}-{}-{nonce}.json", std::process::id()))
    }

    #[test]
    fn profile_store_round_trips_profiles() {
        let path = unique_temp_path("profiles-round-trip");
        let mut store = ProfileStore::default();
        let id = store.create("御魂日常".into(), "soul_run".into(), 10);
        store.profiles[0].target = Some(TargetId::AdbSerial("127.0.0.1:16384".into()));
        store.profiles[0].orochi.mode = crate::tasks::common::invite::TeamMode::Leader;
        store.profiles[0].orochi.dungeon.layer = 11;
        store.profiles[0].orochi.invite.friend_1 = "队友甲".into();
        store.save(&path).unwrap();

        let mut legacy: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let profile = &mut legacy["profiles"][0];
        let preset = serde_json::json!({"by_index": {"group": 2, "team": 3}});
        profile["orochi"]["souls"] = preset.clone();
        profile["orochi"]["battle"]["preset"] = true.into();
        profile["orochi"]["battle"]["group"] = 2.into();
        profile["orochi"]["battle"]["team"] = 3.into();
        profile["instances"]["abyss"]["souls"] = preset.clone();
        profile["instances"]["abyss"]["next_times"] = serde_json::json!([68400, 68400, 68400]);
        profile["instances"]["bondling"]["common"]["souls"] = preset.clone();
        profile["instances"]["bondling"]["souls"] = serde_json::json!([preset]);
        std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();

        let loaded = ProfileStore::load(&path).unwrap();
        assert_eq!(loaded.profiles(), store.profiles());
        assert_eq!(loaded.profiles()[0].name, "御魂日常");
        assert_eq!(loaded.profiles()[0].task_id, "soul_run");
        assert_eq!(loaded.profiles()[0].repeat_count, 10);
        assert_eq!(loaded.profiles()[0].id, id);
        assert_eq!(loaded.profiles()[0].orochi, store.profiles[0].orochi);
        assert_eq!(
            loaded.profiles()[0].target,
            Some(TargetId::AdbSerial("127.0.0.1:16384".into()))
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn older_profile_defaults_to_solo() {
        let profile: super::TaskProfile = serde_json::from_str(
            r#"{"id":1,"name":"旧配置","task_id":"soul_run","repeat_count":10,"target":null}"#,
        )
        .unwrap();
        assert_eq!(
            profile.orochi.mode,
            crate::tasks::common::invite::TeamMode::Solo
        );
        assert_eq!(profile.orochi.invite.wait_seconds, 120);
    }

    #[test]
    fn profile_ids_increase_after_removal() {
        let mut store = ProfileStore::default();
        let first = store.create("配置 A".into(), "soul_run".into(), 10);
        assert!(store.remove(first));
        let second = store.create("配置 B".into(), "soul_run".into(), 10);
        assert!(second > first);
    }

    #[test]
    fn malformed_profile_file_returns_error() {
        let path = unique_temp_path("profiles-malformed");
        std::fs::write(&path, "{").unwrap();

        assert!(ProfileStore::load(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn save_replaces_existing_profile_file() {
        let path = unique_temp_path("profiles-replace");
        let mut store = ProfileStore::default();
        store.create("配置 A".into(), "soul_run".into(), 10);
        store.save(&path).unwrap();

        store.create("配置 B".into(), "exploration".into(), 4);
        store.save(&path).unwrap();

        let loaded = ProfileStore::load(&path).unwrap();
        assert_eq!(loaded.profiles().len(), 2);
        std::fs::remove_file(path).unwrap();
    }
}
