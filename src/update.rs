use std::{
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Component, Path, PathBuf},
    process::{self, Command},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
    System::Threading::{OpenProcess, WaitForSingleObject, CREATE_NO_WINDOW},
    UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR},
};

mod source;
pub use source::{check as check_source, SourceStatus};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = "HaJi-Lan/LLS";
const PACKAGE: &str = "LLS-windows-x64.zip";
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;
const MAX_EXTRACTED: u64 = 1024 * 1024 * 1024;
const APPLY_FLAG: &str = "--apply-lls-update";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone)]
pub struct Update {
    pub version: String,
    url: String,
    size: u64,
    sha256: String,
}

impl Update {
    pub fn size_mb(&self) -> f64 {
        self.size as f64 / 1_000_000.0
    }
}

fn curl() -> Result<Command, String> {
    let root = env::var_os("SystemRoot").ok_or("找不到 Windows 系统目录")?;
    let mut command = Command::new(PathBuf::from(root).join("System32/curl.exe"));
    command.creation_flags(CREATE_NO_WINDOW).args([
        "--disable",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "15",
        "--user-agent",
        "LLS-updater",
    ]);
    Ok(command)
}

fn version(tag: &str) -> Option<[u64; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut parsed = [0; 3];
    for value in &mut parsed {
        let part = parts.next()?;
        if !part.bytes().all(|byte| byte.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        *value = part.parse().ok()?;
    }
    parts.next().is_none().then_some(parsed)
}

fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<Option<T>, String> {
    let output = curl()?
        .args([
            "--max-time",
            "30",
            "--max-filesize",
            "1048576",
            "--write-out",
            "\n%{http_code}",
            "--header",
            "Accept: application/vnd.github+json",
        ])
        .arg(url)
        .output()
        .map_err(|error| format!("无法启动 Windows curl：{error}"))?;
    if !output.status.success() {
        return Err(format!(
            "检查更新失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let response = String::from_utf8_lossy(&output.stdout);
    let (body, status) = response.rsplit_once('\n').ok_or("GitHub 响应缺少状态码")?;
    match status {
        "404" => return Ok(None),
        "200" => {}
        _ => return Err(format!("GitHub 返回 HTTP {status}")),
    }
    serde_json::from_str(body)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub fn check_release() -> Result<Option<Update>, String> {
    let release = get_json(&format!(
        "https://api.github.com/repos/{REPOSITORY}/releases/latest"
    ))?
    .ok_or("GitHub 暂无可读取的正式 Release。")?;
    update_from_release(release)
}

fn update_from_release(release: Release) -> Result<Option<Update>, String> {
    let latest = version(&release.tag_name).ok_or("正式 Release 标签须为 vX.Y.Z 或 X.Y.Z")?;
    let current = version(VERSION).ok_or("当前程序版本格式无效")?;
    if latest <= current {
        return Ok(None);
    }
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == PACKAGE)
        .ok_or_else(|| format!("{} 缺少 {PACKAGE} 更新包", release.tag_name))?;
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .ok_or("更新包缺少 GitHub SHA-256 摘要")?;
    checked_update(
        release.tag_name.clone(),
        format!(
            "https://github.com/{REPOSITORY}/releases/download/{}/{PACKAGE}",
            release.tag_name
        ),
        asset.size,
        sha256,
    )
    .map(Some)
}

fn checked_update(version: String, url: String, size: u64, digest: &str) -> Result<Update, String> {
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("更新包的 SHA-256 摘要无效".into());
    }
    if !(1..=MAX_PACKAGE).contains(&size) {
        return Err("更新包大小超出支持范围".into());
    }
    Ok(Update {
        version,
        url,
        size,
        sha256: digest.to_ascii_lowercase(),
    })
}

pub enum DownloadSource {
    GitHub,
    Mirror,
    GitHubFallback,
}

fn mirror_url(prefix: &str, official_url: &str) -> Result<String, String> {
    let host = prefix
        .strip_prefix("https://")
        .and_then(|rest| rest.split('/').next());
    if host.is_none_or(|host| host.is_empty() || host.contains('@'))
        || prefix.contains(['?', '#', '\\'])
        || prefix
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err("镜像前缀须为 HTTPS 地址，不能包含账号、查询参数或片段".into());
    }
    Ok(format!("{}/{official_url}", prefix.trim_end_matches('/')))
}

pub fn download(
    update: &Update,
    mirror: &str,
) -> Result<(tempfile::TempDir, DownloadSource), String> {
    let executable = env::current_exe().map_err(|error| error.to_string())?;
    if executable.file_name().and_then(|name| name.to_str()) != Some("LLS.exe") {
        return Err("请从名为 LLS.exe 的程序安装更新".into());
    }
    let root = executable.parent().ok_or("找不到 LLS 程序目录")?;
    let stage = tempfile::Builder::new()
        .prefix(".lls-update-")
        .tempdir_in(root)
        .map_err(|error| format!("无法创建更新目录：{error}"))?;
    let package = stage.path().join(PACKAGE);
    let mirror = if update.url.starts_with("https://github.com/") {
        mirror
    } else {
        ""
    };
    let source = fetch_package(&package, update, mirror, |url| {
        download_file(url, &package, update.size)
    })?;
    let payload = stage.path().join("payload");
    extract_package(&package, &payload).map_err(|error| format!("解压更新包失败：{error}"))?;
    fs::remove_file(package).map_err(|error| error.to_string())?;
    fs::copy(executable, stage.path().join("update-helper.exe"))
        .map_err(|error| error.to_string())?;
    Ok((stage, source))
}

fn fetch_package(
    package: &Path,
    update: &Update,
    mirror: &str,
    mut fetch: impl FnMut(&str) -> Result<(), String>,
) -> Result<DownloadSource, String> {
    let mut attempt = |url: &str| {
        File::create(package).map_err(|error| format!("无法写入更新包：{error}"))?;
        fetch(url)?;
        verify_package(package, update).map_err(|error| format!("校验更新包失败：{error}"))
    };
    let mirror = mirror.trim();
    if mirror.is_empty() {
        attempt(&update.url)?;
        return Ok(DownloadSource::GitHub);
    }

    match mirror_url(mirror, &update.url).and_then(|url| attempt(&url)) {
        Ok(()) => Ok(DownloadSource::Mirror),
        Err(mirror_error) => {
            attempt(&update.url).map_err(|error| {
                format!("镜像下载失败：{mirror_error}\nGitHub 下载失败：{error}")
            })?;
            Ok(DownloadSource::GitHubFallback)
        }
    }
}

fn download_file(url: &str, package: &Path, size: u64) -> Result<(), String> {
    let output = curl()?
        .args(["--fail", "--globoff", "--max-time", "600", "--max-filesize"])
        .arg(size.to_string())
        .arg("--output")
        .arg(package)
        .arg("--url")
        .arg(url)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "下载失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn verify_package(path: &Path, update: &Update) -> io::Result<()> {
    if fs::metadata(path)?.len() != update.size {
        return Err(invalid("下载大小与发布记录不一致"));
    }
    if file_digest(path)? != update.sha256 {
        return Err(invalid("SHA-256 摘要不匹配"));
    }
    Ok(())
}

fn file_digest(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut sha256 = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        sha256.update(&buffer[..count]);
    }
    Ok(format!("{:x}", sha256.finalize()))
}

fn package_path(path: &Path) -> bool {
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Normal(name)) if name == "LLS.exe" => return parts.next().is_none(),
        Some(Component::Normal(name)) if name == "assets" => {}
        _ => return false,
    }
    parts.all(|part| {
        let Component::Normal(name) = part else {
            return false;
        };
        let Some(name) = name.to_str() else {
            return false;
        };
        let stem = name
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4);
        !device
            && !name.ends_with([' ', '.'])
            && !name
                .chars()
                .any(|ch| ch.is_control() || ":*?\"<>|".contains(ch))
    })
}

fn extract_package(package: &Path, target: &Path) -> io::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(package)?)?;
    if archive.len() > 20_000 {
        return Err(invalid("更新包文件数量超出限制"));
    }
    fs::create_dir(target)?;
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let path = entry
            .enclosed_name()
            .filter(|path| package_path(path))
            .ok_or_else(|| invalid("更新包含无效路径"))?;
        if entry.is_symlink() {
            return Err(invalid("更新包不支持符号链接"));
        }
        let dest = target.join(path);
        if entry.is_dir() {
            fs::create_dir_all(dest)?;
        } else {
            let size = entry.size();
            total = total
                .checked_add(size)
                .filter(|&n| n <= MAX_EXTRACTED)
                .ok_or_else(|| invalid("解压大小超出限制"))?;
            fs::create_dir_all(dest.parent().expect("archive destination has a parent"))?;
            let mut file = OpenOptions::new().write(true).create_new(true).open(dest)?;
            if io::copy(&mut entry.by_ref().take(size + 1), &mut file)? != size {
                return Err(invalid("更新包内文件大小不符"));
            }
        }
    }
    if !target.join("LLS.exe").is_file()
        || !target.join("assets/tasks").is_dir()
        || !target.join("assets/ocr").is_dir()
    {
        return Err(invalid("更新包缺少 LLS.exe、任务素材或 OCR 运行库"));
    }
    Ok(())
}

pub fn launch(stage: tempfile::TempDir) -> io::Result<()> {
    Command::new(stage.path().join("update-helper.exe"))
        .arg(APPLY_FLAG)
        .arg(process::id().to_string())
        .spawn()?;
    let _ = stage.keep();
    Ok(())
}

pub fn handle_helper() -> bool {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(APPLY_FLAG.as_ref()) {
        return false;
    }
    let result = args
        .next()
        .and_then(|pid| pid.to_str()?.parse::<u32>().ok())
        .ok_or_else(|| invalid("更新助手缺少主程序进程编号"))
        .and_then(apply_update);
    if let Err(error) = result {
        let message = format!("安装更新失败。\n{error}");
        let wide: Vec<_> = message.encode_utf16().chain([0]).collect();
        let title: Vec<_> = "LLS 更新".encode_utf16().chain([0]).collect();
        unsafe { MessageBoxW(0, wide.as_ptr(), title.as_ptr(), MB_ICONERROR) };
        process::exit(1);
    }
    true
}

fn wait_for_parent(pid: u32) -> io::Result<()> {
    const SYNCHRONIZE: u32 = 0x00100000;
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if handle == 0 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            Ok(())
        } else {
            Err(error)
        };
    }
    let result = unsafe { WaitForSingleObject(handle, 30_000) };
    unsafe { CloseHandle(handle) };
    if result == WAIT_OBJECT_0 {
        Ok(())
    } else {
        Err(io::Error::other("等待原程序退出失败，请关闭 LLS 后重试"))
    }
}

fn apply_update(pid: u32) -> io::Result<()> {
    let helper = env::current_exe()?;
    let stage = helper.parent().ok_or_else(|| invalid("更新目录无效"))?;
    if helper.file_name().and_then(|name| name.to_str()) != Some("update-helper.exe")
        || !stage
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".lls-update-"))
    {
        return Err(invalid("更新助手位置无效"));
    }
    let root = stage.parent().ok_or_else(|| invalid("程序目录无效"))?;
    let _lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(root.join(".lls-update.lock"))?;
    wait_for_parent(pid)?;
    if file_digest(&root.join("LLS.exe"))? != file_digest(&helper)? {
        return Err(invalid("程序文件在下载后已变更，请重新检查更新"));
    }
    install(root, stage, |executable| {
        Command::new(executable)
            .current_dir(root)
            .spawn()
            .map(|_| ())
    })
}

fn install(
    root: &Path,
    stage: &Path,
    restart: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let payload = stage.join("payload");
    let backup = stage.join("previous");
    fs::create_dir(&backup)?;
    let exe = root.join("LLS.exe");
    let assets = root.join("assets");
    let old_exe = backup.join("LLS.exe");
    let old_assets = backup.join("assets");
    let mut moved_exe = false;
    let mut moved_assets = false;
    let mut installed_exe = false;
    let mut installed_assets = false;
    let result = (|| {
        fs::rename(&exe, &old_exe)?;
        moved_exe = true;
        if assets.try_exists()? {
            fs::rename(&assets, &old_assets)?;
            moved_assets = true;
        }
        fs::rename(payload.join("assets"), &assets)?;
        installed_assets = true;
        fs::rename(payload.join("LLS.exe"), &exe)?;
        installed_exe = true;
        restart(&exe)
    })();
    if let Err(error) = result {
        let restore = |installed, moved, live: &Path, old: &Path, new: &Path| -> io::Result<()> {
            if installed {
                fs::rename(live, new)?;
            }
            if moved {
                fs::rename(old, live)?;
            }
            Ok(())
        };
        let assets_result = restore(
            installed_assets,
            moved_assets,
            &assets,
            &old_assets,
            &payload.join("assets"),
        );
        let exe_result = restore(
            installed_exe,
            moved_exe,
            &exe,
            &old_exe,
            &payload.join("LLS.exe"),
        );
        if let Err(rollback) = assets_result.and(exe_result) {
            return Err(io::Error::other(format!(
                "{error}；恢复失败：{rollback}。备份位于 {}",
                backup.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn compares_release_versions_and_requires_a_package_digest() {
        assert!(version("v0.10.0") > version("0.9.9"));
        assert!(version("v1.0.0-beta").is_none());
        let release = Release {
            tag_name: "v999.0.0".into(),
            assets: vec![Asset {
                name: PACKAGE.into(),
                size: 9,
                digest: None,
            }],
        };
        assert!(update_from_release(release).is_err());
        assert!(update_from_release(Release {
            tag_name: VERSION.into(),
            assets: vec![]
        })
        .unwrap()
        .is_none());
    }

    #[test]
    fn chooses_a_verified_download_source() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join(PACKAGE);
        let official =
            "https://github.com/HaJi-Lan/LLS/releases/download/v1.0.0/LLS-windows-x64.zip";
        let mirror = "https://mirror.example.com/cache/";
        let accelerated = format!("https://mirror.example.com/cache/{official}");
        let expected = b"valid package";
        let update = Update {
            version: "v1.0.0".into(),
            url: official.into(),
            size: expected.len() as u64,
            sha256: format!("{:x}", Sha256::digest(expected)),
        };

        for (prefix, mirror_payload, requests) in [
            ("  ", Ok(expected.as_slice()), vec![official]),
            (
                "http://mirror.example.com",
                Ok(expected.as_slice()),
                vec![official],
            ),
            (mirror, Ok(expected.as_slice()), vec![accelerated.as_str()]),
            (mirror, Err("timeout"), vec![accelerated.as_str(), official]),
            (mirror, Ok(b"partial"), vec![accelerated.as_str(), official]),
            (
                mirror,
                Ok(b"bogus package"),
                vec![accelerated.as_str(), official],
            ),
        ] {
            let mut urls = Vec::new();
            let source = fetch_package(&package, &update, prefix, |url| {
                urls.push(url.to_owned());
                assert_eq!(fs::metadata(&package).unwrap().len(), 0);
                if url == official {
                    fs::write(&package, expected).unwrap();
                } else {
                    match mirror_payload {
                        Ok(bytes) => fs::write(&package, bytes).unwrap(),
                        Err(error) => {
                            fs::write(&package, b"interrupted").unwrap();
                            return Err(error.into());
                        }
                    }
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(urls, requests);
            assert_eq!(fs::read(&package).unwrap(), expected);
            match source {
                DownloadSource::GitHub => assert!(prefix.trim().is_empty()),
                DownloadSource::Mirror => assert_eq!(urls, [accelerated.as_str()]),
                DownloadSource::GitHubFallback => {
                    assert!(!prefix.trim().is_empty());
                    assert_eq!(urls.last().unwrap(), official);
                }
            }
        }

        let error = fetch_package(&package, &update, mirror, |url| {
            Err(if url == official {
                "official error"
            } else {
                "mirror error"
            }
            .into())
        })
        .err()
        .expect("both sources failed");
        assert!(error.contains("mirror error") && error.contains("official error"));
    }

    #[test]
    fn verifies_digest_and_rejects_unmanaged_archive_entries() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join(PACKAGE);
        let mut archive = zip::ZipWriter::new(File::create(&zip).unwrap());
        for (name, data) in [
            ("LLS.exe", b"new".as_slice()),
            ("assets/tasks/templates.json", b"{}"),
            ("assets/ocr/runtime.dll", b"OCR"),
        ] {
            archive
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(data).unwrap();
        }
        archive.finish().unwrap();
        let mut update = Update {
            version: "v999.0.0".into(),
            url: String::new(),
            size: fs::metadata(&zip).unwrap().len(),
            sha256: file_digest(&zip).unwrap(),
        };
        verify_package(&zip, &update).unwrap();
        extract_package(&zip, &dir.path().join("good")).unwrap();
        update.sha256 = "0".repeat(64);
        assert!(verify_package(&zip, &update).is_err());
        let mut archive = zip::ZipWriter::new(File::create(&zip).unwrap());
        archive
            .start_file(
                "assets/../../profiles.json",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive.finish().unwrap();
        assert!(extract_package(&zip, &dir.path().join("bad")).is_err());
    }

    #[test]
    fn replaces_program_and_assets_and_rolls_back_if_restart_fails() {
        for fail in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let stage = root.join(".lls-update-fixture");
            fs::create_dir_all(stage.join("payload/assets")).unwrap();
            fs::create_dir(root.join("assets")).unwrap();
            fs::write(root.join("LLS.exe"), "old").unwrap();
            fs::write(root.join("assets/old.png"), "old asset").unwrap();
            fs::write(root.join("profiles.json"), "local config").unwrap();
            fs::write(stage.join("payload/LLS.exe"), "new").unwrap();
            fs::write(stage.join("payload/assets/new.png"), "new asset").unwrap();
            let result = install(root, &stage, |exe| {
                assert_eq!(fs::read_to_string(exe).unwrap(), "new");
                assert!(root.join("assets/new.png").is_file());
                if fail {
                    Err(io::Error::other("test restart error"))
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.is_err(), fail);
            assert_eq!(
                fs::read_to_string(root.join("profiles.json")).unwrap(),
                "local config"
            );
            assert_eq!(
                fs::read_to_string(root.join("LLS.exe")).unwrap(),
                if fail { "old" } else { "new" }
            );
            assert_eq!(root.join("assets/old.png").exists(), fail);
            if !fail {
                assert!(stage.join("previous/LLS.exe").is_file());
            }
        }
    }
}
