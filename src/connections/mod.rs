use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub mod desktop;
pub mod discovery;
pub mod manager;
#[cfg(windows)]
mod minitouch;
pub mod mumu;
#[cfg(windows)]
mod nemu_ipc;
pub mod preview;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewWindow {
    pub pid: u32,
    pub hwnd: isize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TargetId {
    AdbSerial(String),
    DesktopWindow { pid: u32, hwnd: isize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TargetKind {
    MumuAdb,
    DesktopWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewImage {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetCandidate {
    pub id: TargetId,
    pub kind: TargetKind,
    pub title: String,
    pub detail: String,
    pub preview: Option<PreviewWindow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryError {
    pub kind: TargetKind,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionError {
    pub message: String,
}

impl ConnectionError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub x: u32,
    pub y: u32,
}

pub trait TargetDiscovery: Send + Sync {
    fn kind(&self) -> TargetKind;
    fn discover(&self) -> Result<Vec<TargetCandidate>, DiscoveryError>;
}

pub trait TargetConnector: Send + Sync {
    fn kind(&self) -> TargetKind;
    fn prepare_binding(&self, _id: &TargetId) -> Result<(), ConnectionError> {
        Ok(())
    }
    fn connect(&self, id: &TargetId) -> Result<Box<dyn TargetSession>, ConnectionError>;
}

pub trait TargetSession: Send {
    fn check_available(&self) -> Result<(), ConnectionError>;
    fn restart_game(&mut self) -> Result<(), ConnectionError> {
        Err(ConnectionError::new(
            "请手动重启桌面端游戏，重新绑定窗口后再启动",
        ))
    }
    fn screenshot(&mut self) -> Result<PreviewImage, ConnectionError> {
        Err(ConnectionError::new("此会话不支持截图"))
    }
    fn pointer(&mut self, _points: &[Point]) -> Result<(), ConnectionError> {
        Err(ConnectionError::new("此会话不支持输入"))
    }
}

pub struct DiscoveryReport {
    pub candidates: Vec<TargetCandidate>,
    pub errors: Vec<DiscoveryError>,
    pub successful_kinds: std::collections::HashSet<TargetKind>,
}

pub fn discover_all(backends: &[Arc<dyn TargetDiscovery>]) -> DiscoveryReport {
    discovery::discover_all(backends)
}
