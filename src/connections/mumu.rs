use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use std::fs;

use super::{
    ConnectionError, DiscoveryError, TargetCandidate, TargetConnector, TargetDiscovery, TargetId,
    TargetKind, TargetSession,
};

const ADB_TIMEOUT: Duration = Duration::from_secs(3);

#[cfg(target_os = "windows")]
#[derive(serde::Deserialize)]
struct ManagedInstance {
    name: String,
    #[serde(default)]
    android_version: String,
    #[serde(skip)]
    index: i32,
    adb_host_ip: Option<String>,
    adb_port: Option<u16>,
    pid: Option<u32>,
    render_wnd: Option<String>,
}

#[cfg(target_os = "windows")]
fn managed_instances(root: &Path) -> std::collections::HashMap<String, ManagedInstance> {
    let manager = root.join("nx_main").join("MuMuManager.exe");
    let Ok(output) = run_command(
        &manager,
        &["info", "-v", "all"].map(OsStr::new),
        ADB_TIMEOUT,
    ) else {
        return Default::default();
    };
    if !output.status.success() {
        return Default::default();
    }

    let instances: std::collections::HashMap<String, ManagedInstance> =
        serde_json::from_slice(&output.stdout).unwrap_or_default();
    instances
        .into_iter()
        .filter_map(|(index, mut instance)| {
            instance.index = index.parse().ok()?;
            let port = instance.adb_port?;
            let host = instance.adb_host_ip.as_deref()?;
            let serial = format!("{host}:{port}");
            (host == "127.0.0.1").then_some((serial, instance))
        })
        .collect()
}

#[cfg(target_os = "windows")]
impl ManagedInstance {
    fn preview_window(&self) -> Option<super::PreviewWindow> {
        let handle = self.render_wnd.as_deref()?;
        let hwnd = isize::from_str_radix(handle.trim_start_matches("0x"), 16).ok()?;
        let pid = self.pid?;
        (hwnd != 0 && pid != 0).then_some(super::PreviewWindow { pid, hwnd })
    }
}

#[derive(Clone, Debug, Default)]
pub struct MumuAdbBackend;

impl TargetDiscovery for MumuAdbBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::MumuAdb
    }

    fn discover(&self) -> Result<Vec<TargetCandidate>, DiscoveryError> {
        #[cfg(not(target_os = "windows"))]
        {
            return Err(DiscoveryError {
                kind: TargetKind::MumuAdb,
                message: "MuMu ADB 自动发现仅支持 Windows".into(),
            });
        }

        #[cfg(target_os = "windows")]
        {
            let Some(root) = find_mumu_root().map_err(discovery_error)? else {
                return Ok(Vec::new());
            };
            let instances = find_mumu_instances(&root).map_err(discovery_error)?;
            if instances.is_empty() {
                return Ok(Vec::new());
            }

            let adb_path = find_adb_path(&root);
            for instance in &instances {
                let _ = run_command(
                    &adb_path,
                    &[OsStr::new("connect"), OsStr::new(&instance.serial)],
                    ADB_TIMEOUT,
                );
            }

            let output = run_command(&adb_path, &[OsStr::new("devices")], ADB_TIMEOUT)
                .map_err(discovery_error)?;
            if !output.status.success() {
                return Err(DiscoveryError {
                    kind: TargetKind::MumuAdb,
                    message: "MuMu ADB 未能列出设备".into(),
                });
            }

            let online: std::collections::HashSet<_> =
                parse_online_serials(&String::from_utf8_lossy(&output.stdout))
                    .into_iter()
                    .collect();
            let managed = if instances
                .iter()
                .any(|instance| online.contains(&instance.serial))
            {
                managed_instances(&root)
            } else {
                Default::default()
            };
            Ok(instances
                .into_iter()
                .filter(|instance| online.contains(&instance.serial))
                .map(|instance| {
                    let metadata = managed.get(&instance.serial);
                    let title = metadata
                        .map(|device| device.name.trim())
                        .filter(|name| !name.is_empty())
                        .unwrap_or(&instance.name)
                        .to_owned();
                    TargetCandidate {
                        id: TargetId::AdbSerial(instance.serial),
                        kind: TargetKind::MumuAdb,
                        title,
                        detail: "ADB 已连接".into(),
                        preview: metadata.and_then(ManagedInstance::preview_window),
                    }
                })
                .collect())
        }
    }
}

impl TargetConnector for MumuAdbBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::MumuAdb
    }

    fn connect(&self, id: &TargetId) -> Result<Box<dyn TargetSession>, ConnectionError> {
        let TargetId::AdbSerial(serial) = id else {
            return Err(ConnectionError {
                message: "所选目标不是 MuMu ADB 设备".into(),
            });
        };

        #[cfg(target_os = "windows")]
        let root = find_mumu_root().map_err(connection_error)?;
        #[cfg(windows)]
        let adb_path = root
            .as_deref()
            .map(find_adb_path)
            .unwrap_or_else(|| PathBuf::from("adb.exe"));

        #[cfg(not(target_os = "windows"))]
        let adb_path = PathBuf::from("adb");

        let session = AdbTargetSession {
            adb_path,
            serial: serial.clone(),
            #[cfg(windows)]
            root,
            #[cfg(windows)]
            capture: None,
            #[cfg(windows)]
            touch: None,
            #[cfg(windows)]
            frame_size: None,
        };
        session.check_available()?;
        Ok(Box::new(session))
    }
}

struct AdbTargetSession {
    adb_path: PathBuf,
    serial: String,
    #[cfg(windows)]
    root: Option<PathBuf>,
    #[cfg(windows)]
    capture: Option<super::nemu_ipc::NemuIpc>,
    #[cfg(windows)]
    touch: Option<super::minitouch::Minitouch>,
    #[cfg(windows)]
    frame_size: Option<(usize, usize)>,
}

impl TargetSession for AdbTargetSession {
    #[cfg(windows)]
    fn restart_game(&mut self) -> Result<(), ConnectionError> {
        let command = |args: &[&str]| {
            let mut arguments = vec![OsStr::new("-s"), OsStr::new(&self.serial)];
            arguments.extend(args.iter().map(OsStr::new));
            let output =
                run_command(&self.adb_path, &arguments, ADB_TIMEOUT).map_err(connection_error)?;
            if !output.status.success() {
                return Err(connection_error(
                    String::from_utf8_lossy(&output.stderr).trim(),
                ));
            }
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        };
        let activities = command(&[
            "shell",
            "dumpsys activity activities | grep -E 'mResumedActivity|topResumedActivity'",
        ])?;
        let component = activities
            .lines()
            .filter(|line| line.contains("mResumedActivity") || line.contains("topResumedActivity"))
            .flat_map(str::split_whitespace)
            .find(|word| {
                let Some((package, activity)) = word.split_once('/') else {
                    return false;
                };
                (package == "com.netease.onmyoji" || package.starts_with("com.netease.onmyoji."))
                    && package
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._".contains(&byte))
                    && !activity.is_empty()
                    && activity
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._$".contains(&byte))
            })
            .ok_or_else(|| {
                ConnectionError::new("未确认绑定的 MuMu 实例前台为阴阳师，请手动重启游戏")
            })?;
        let (package, _) = component.split_once('/').unwrap();
        let launcher = command(&[
            "shell",
            "cmd",
            "package",
            "resolve-activity",
            "--brief",
            "-a",
            "android.intent.action.MAIN",
            "-c",
            "android.intent.category.LAUNCHER",
            package,
        ])?;
        let launcher = launcher
            .lines()
            .next_back()
            .map(str::trim)
            .filter(|line| {
                line.split_once('/').is_some_and(|(owner, activity)| {
                    owner == package
                        && !activity.is_empty()
                        && activity
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._$".contains(&byte))
                })
            })
            .ok_or_else(|| ConnectionError::new("未找到当前阴阳师安装包的启动入口"))?;
        command(&["shell", "am", "force-stop", package])?;
        let launcher = format!("'{launcher}'");
        let output = command(&["shell", "am", "start", "-n", &launcher])?;
        if output.contains("Error") || output.contains("Exception") {
            return Err(ConnectionError::new(format!(
                "阴阳师启动失败：{}",
                output.trim()
            )));
        }
        Ok(())
    }

    #[cfg(windows)]
    fn screenshot(&mut self) -> Result<super::PreviewImage, ConnectionError> {
        if self.capture.is_none() {
            let root = self
                .root
                .as_deref()
                .ok_or_else(|| ConnectionError::new("找不到 MuMu 安装目录"))?;
            let mut instances = managed_instances(root);
            let instance = instances
                .remove(&self.serial)
                .ok_or_else(|| ConnectionError::new("MuMuManager 找不到绑定的实例编号"))?;
            self.capture = Some(super::nemu_ipc::NemuIpc::open(
                root,
                instance.index,
                &instance.android_version,
            )?);
        }
        let result = self.capture.as_mut().unwrap().screenshot();
        self.frame_size = result
            .as_ref()
            .ok()
            .map(|frame| (frame.width, frame.height));
        if result.is_err() {
            self.capture = None;
        }
        result
    }

    #[cfg(windows)]
    fn pointer(&mut self, points: &[super::Point]) -> Result<(), ConnectionError> {
        let size = self
            .frame_size
            .ok_or_else(|| ConnectionError::new("请先获取当前 MuMu 截图"))?;
        if self.touch.is_none() {
            self.touch = Some(super::minitouch::Minitouch::open(
                self.adb_path.clone(),
                self.serial.clone(),
            )?);
        }
        self.touch.as_mut().unwrap().send(points, size)
    }

    fn check_available(&self) -> Result<(), ConnectionError> {
        let output = run_command(
            &self.adb_path,
            &[
                OsStr::new("-s"),
                OsStr::new(&self.serial),
                OsStr::new("get-state"),
            ],
            ADB_TIMEOUT,
        )
        .map_err(connection_error)?;
        let state = String::from_utf8_lossy(&output.stdout);
        if output.status.success() && state.trim() == "device" {
            Ok(())
        } else {
            Err(ConnectionError {
                message: format!("MuMu ADB 设备不可用：{}", self.serial),
            })
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MumuInstance {
    name: String,
    serial: String,
}

fn parse_online_serials(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let serial = columns.next()?;
            let state = columns.next()?;
            (state == "device").then(|| serial.to_owned())
        })
        .collect()
}

fn parse_nemu_config(name: &str, config: &str) -> Vec<MumuInstance> {
    let forwardings: Vec<_> = config
        .split('<')
        .filter_map(|fragment| fragment.split_once('>').map(|(tag, _)| tag))
        .filter(|tag| attribute(tag, "guestport") == Some("5555"))
        .filter_map(|tag| {
            let port = attribute(tag, "hostport")?;
            if !port.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            Some((attribute(tag, "name") == Some("ADB_PORT"), port))
        })
        .collect();

    let selected_port = forwardings
        .iter()
        .find(|(primary, _)| *primary)
        .or_else(|| forwardings.first())
        .map(|(_, port)| *port);

    selected_port
        .into_iter()
        .map(|port| MumuInstance {
            name: name.to_owned(),
            serial: format!("127.0.0.1:{port}"),
        })
        .collect()
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!("{name}=\"");
    let value_start = tag.find(&marker)? + marker.len();
    let value_end = tag[value_start..].find('"')? + value_start;
    Some(&tag[value_start..value_end])
}

#[cfg(target_os = "windows")]
fn find_mumu_root() -> Result<Option<PathBuf>, std::io::Error> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    let registry_keys = [
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Nemu",
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Nemu",
    ];
    let hives = [
        RegKey::predef(HKEY_LOCAL_MACHINE),
        RegKey::predef(HKEY_CURRENT_USER),
    ];

    for hive in hives {
        for registry_path in registry_keys {
            let Ok(key) = hive.open_subkey(registry_path) else {
                continue;
            };
            let Ok(uninstall_string) = key.get_value::<String, _>("UninstallString") else {
                continue;
            };
            if let Some(root) = root_from_uninstall_string(&uninstall_string) {
                return Ok(Some(root));
            }
        }
    }
    find_running_mumu_root()
}

#[cfg(target_os = "windows")]
fn find_running_mumu_root() -> Result<Option<PathBuf>, std::io::Error> {
    use std::ffi::OsString;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }

    let mut process: PROCESSENTRY32W = unsafe { zeroed() };
    process.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut root = None;

    if unsafe { Process32FirstW(snapshot, &mut process) } != 0 {
        loop {
            let name_end = process
                .szExeFile
                .iter()
                .position(|character| *character == 0)
                .unwrap_or(process.szExeFile.len());
            let process_name = OsString::from_wide(&process.szExeFile[..name_end]);
            if process_name
                .to_string_lossy()
                .eq_ignore_ascii_case("MuMuNxMain.exe")
                || process_name
                    .to_string_lossy()
                    .eq_ignore_ascii_case("MuMuNxService.exe")
            {
                let handle = unsafe {
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process.th32ProcessID)
                };
                if handle != 0 {
                    let mut buffer = [0u16; 32_768];
                    let mut length = buffer.len() as u32;
                    let queried = unsafe {
                        QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length)
                    };
                    unsafe { CloseHandle(handle) };

                    if queried != 0 {
                        let image_path =
                            PathBuf::from(OsString::from_wide(&buffer[..length as usize]));
                        if let Some(found_root) = root_from_mumu_process_path(&image_path) {
                            root = Some(found_root);
                            break;
                        }
                    }
                }
            }

            if unsafe { Process32NextW(snapshot, &mut process) } == 0 {
                break;
            }
        }
    }

    unsafe { CloseHandle(snapshot) };
    Ok(root)
}

fn root_from_mumu_process_path(image_path: &Path) -> Option<PathBuf> {
    let process_directory = image_path.parent()?;
    if !process_directory
        .file_name()?
        .to_string_lossy()
        .eq_ignore_ascii_case("nx_main")
    {
        return None;
    }
    process_directory.parent().map(Path::to_path_buf)
}

fn root_from_uninstall_string(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let executable = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split_once('"')?.0
    } else {
        command.split_whitespace().next()?
    };
    Path::new(executable).parent().map(Path::to_path_buf)
}

#[cfg(target_os = "windows")]
fn find_mumu_instances(root: &Path) -> Result<Vec<MumuInstance>, std::io::Error> {
    let mut pending = vec![root.join("vms")];
    let mut instances = Vec::new();
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "nemu")
            {
                let data = fs::read(&path)?;
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                instances.extend(parse_nemu_config(&name, &String::from_utf8_lossy(&data)));
            }
        }
    }
    instances.sort_by(|left, right| left.name.cmp(&right.name));
    let mut known_serials = std::collections::HashSet::new();
    instances.retain(|instance| known_serials.insert(instance.serial.clone()));
    Ok(instances)
}

#[cfg(target_os = "windows")]
fn find_adb_path(root: &Path) -> PathBuf {
    let standard_paths = [
        root.join("adb.exe"),
        root.join("EmulatorShell").join("adb.exe"),
        root.join("shell").join("adb.exe"),
    ];
    if let Some(path) = standard_paths.into_iter().find(|path| path.is_file()) {
        return path;
    }

    let mut versioned_paths: Vec<_> = fs::read_dir(root.join("nx_device"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("shell").join("adb.exe"))
        .filter(|path| path.is_file())
        .collect();
    versioned_paths.sort();
    versioned_paths
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("adb.exe"))
}

pub(super) fn run_command(
    executable: &Path,
    arguments: &[&OsStr],
    timeout: Duration,
) -> Result<Output, CommandError> {
    let mut command = Command::new(executable);
    command
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        command.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = command
        .spawn()
        .map_err(|error| CommandError::Io(error.to_string()))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|error| CommandError::Io(error.to_string()));
            }
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CommandError::Timeout);
            }
            Err(error) => return Err(CommandError::Io(error.to_string())),
        }
    }
}

pub(super) enum CommandError {
    Io(String),
    Timeout,
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(message) => write!(formatter, "ADB 命令执行失败：{message}"),
            Self::Timeout => write!(formatter, "ADB 命令超时"),
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn find_mumu_root() -> Result<Option<PathBuf>, std::io::Error> {
    Ok(None)
}

fn discovery_error(error: impl std::fmt::Display) -> DiscoveryError {
    DiscoveryError {
        kind: TargetKind::MumuAdb,
        message: error.to_string(),
    }
}

fn connection_error(error: impl std::fmt::Display) -> ConnectionError {
    ConnectionError {
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_nemu_config, parse_online_serials, root_from_mumu_process_path,
        root_from_uninstall_string,
    };

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a running Windows MuMu instance with ADB enabled"]
    fn live_capture_ocr_and_minitouch_handshake() {
        use super::{MumuAdbBackend, TargetConnector, TargetDiscovery};
        let backend = MumuAdbBackend;
        let candidate = backend.discover().unwrap().into_iter().next().unwrap();
        let mut target = backend.connect(&candidate.id).unwrap();
        let frame = target.screenshot().unwrap();
        assert!(frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] != [0, 0, 0]));
        let lines = crate::ocr::Ocr::new().unwrap().read(&frame).unwrap();
        eprintln!(
            "nemu_ipc: {}×{}, OCR: {} lines",
            frame.width,
            frame.height,
            lines.len()
        );

        let super::TargetId::AdbSerial(serial) = candidate.id else {
            unreachable!()
        };
        let root = super::find_mumu_root().unwrap().unwrap();
        let _touch =
            super::super::minitouch::Minitouch::open(super::find_adb_path(&root), serial).unwrap();
    }

    #[test]
    fn adb_device_parser_keeps_only_online_rows() {
        let output = "List of devices attached\n127.0.0.1:16384\tdevice\n127.0.0.1:16385\toffline\n127.0.0.1:16386\tunauthorized\n";
        assert_eq!(
            parse_online_serials(output),
            vec!["127.0.0.1:16384".to_owned()]
        );
    }

    #[test]
    fn nemu_config_extracts_only_adb_forwarding_ports() {
        let config = "<Forwarding name=\"port2\" proto=\"1\" hostip=\"127.0.0.1\" hostport=\"62026\" guestport=\"5555\"/>\n<Forwarding hostport=\"62027\" guestport=\"5556\"/>";
        assert_eq!(
            parse_nemu_config("NemuPlayer1", config),
            vec![super::MumuInstance {
                name: "NemuPlayer1".into(),
                serial: "127.0.0.1:62026".into(),
            }]
        );
    }

    #[test]
    fn nemu_config_prefers_primary_adb_port_over_legacy_aliases() {
        let config = "<Forwarding name=\"ADB_PORT\" hostport=\"16384\" guestport=\"5555\"/><Forwarding name=\"ADB_PORT_EX\" hostport=\"5555\" guestport=\"5555\"/><Forwarding name=\"ADB_PORT_OLD\" hostport=\"7555\" guestport=\"5555\"/>";
        assert_eq!(
            parse_nemu_config("MuMuPlayer-12.0-0", config),
            vec![super::MumuInstance {
                name: "MuMuPlayer-12.0-0".into(),
                serial: "127.0.0.1:16384".into(),
            }]
        );
    }

    #[test]
    fn uninstall_path_supports_quoted_install_directories() {
        assert_eq!(
            root_from_uninstall_string("\"C:\\Program Files\\MuMu\\uninstall.exe\" /S"),
            Some(std::path::PathBuf::from("C:\\Program Files\\MuMu"))
        );
    }

    #[test]
    fn running_mumu_process_path_identifies_install_root() {
        assert_eq!(
            root_from_mumu_process_path(std::path::Path::new(r"C:\A\MuMu\nx_main\MuMuNxMain.exe")),
            Some(std::path::PathBuf::from(r"C:\A\MuMu"))
        );
    }
}
