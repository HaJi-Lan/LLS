use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{mumu::run_command, ConnectionError, Point};

const TIMEOUT: Duration = Duration::from_secs(3);
const REMOTE: &str = "/data/local/tmp/lls-minitouch-1.3.3";

pub struct Minitouch {
    adb: PathBuf,
    serial: String,
    server: Child,
    port: Option<String>,
    stream: Option<TcpStream>,
    limits: (u32, u32, u32),
}

impl Minitouch {
    pub fn open(adb: PathBuf, serial: String) -> Result<Self, ConnectionError> {
        let abi = adb_text(&adb, &serial, &["shell", "getprop", "ro.product.cpu.abi"])?;
        let binary: &[u8] = match abi.trim() {
            "x86_64" => include_bytes!("../../assets/minitouch/x86_64/minitouch"),
            "x86" => include_bytes!("../../assets/minitouch/x86/minitouch"),
            "arm64-v8a" => include_bytes!("../../assets/minitouch/arm64-v8a/minitouch"),
            "armeabi-v7a" => include_bytes!("../../assets/minitouch/armeabi-v7a/minitouch"),
            _ => {
                return Err(ConnectionError::new(format!(
                    "minitouch 不支持 ABI {}",
                    abi.trim()
                )))
            }
        };
        let mut local = tempfile::NamedTempFile::new().map_err(touch_error)?;
        local.write_all(binary).map_err(touch_error)?;
        let local = local.into_temp_path();
        adb_command(
            &adb,
            &serial,
            &[OsStr::new("push"), local.as_os_str(), OsStr::new(REMOTE)],
        )?;
        adb_text(&adb, &serial, &["shell", "chmod", "700", REMOTE])?;

        let name = format!("lls-minitouch-{}", std::process::id());
        let server = Command::new(&adb)
            .args(["-s", &serial, "shell", REMOTE, "-n", &name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(touch_error)?;
        let mut touch = Self {
            adb,
            serial,
            server,
            port: None,
            stream: None,
            limits: (0, 0, 0),
        };
        let port = adb_text(
            &touch.adb,
            &touch.serial,
            &["forward", "tcp:0", &format!("localabstract:{name}")],
        )?;
        let port = port.trim().parse::<u16>().map_err(touch_error)?;
        touch.port = Some(format!("tcp:{port}"));
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match handshake(port) {
                Ok((stream, limits)) => {
                    touch.stream = Some(stream);
                    touch.limits = limits;
                    return Ok(touch);
                }
                Err(error) => {
                    if Instant::now() >= deadline
                        || touch.server.try_wait().map_err(touch_error)?.is_some()
                    {
                        return Err(touch_error(format!("Android 服务握手失败：{error}")));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    pub fn send(&mut self, points: &[Point], size: (usize, usize)) -> Result<(), ConnectionError> {
        let orientation = adb_text(
            &self.adb,
            &self.serial,
            &["shell", "dumpsys input | grep -m 1 SurfaceOrientation"],
        )?;
        let rotation: u32 = orientation
            .split_once(':')
            .and_then(|(_, value)| value.trim().parse().ok())
            .filter(|value| *value <= 3)
            .ok_or_else(|| touch_error("无法获取屏幕旋转方向"))?;
        if points.is_empty() {
            return Err(touch_error("请输入至少一个坐标"));
        }
        let mut command = String::new();
        for (index, &point) in points.iter().enumerate() {
            let (x, y) = touch_coordinates(point, size, rotation, self.limits)?;
            let op = if index == 0 { 'd' } else { 'm' };
            write!(
                command,
                "{op} 0 {x} {y} {}\nc\nw 16\n",
                self.limits.2.div_ceil(2)
            )
            .unwrap();
        }
        command.push_str("u 0\nc\n");
        let stream = self.stream.as_mut().unwrap();
        stream.write_all(command.as_bytes()).map_err(touch_error)
    }
}

fn touch_coordinates(
    point: Point,
    (width, height): (usize, usize),
    rotation: u32,
    limits: (u32, u32, u32),
) -> Result<(u32, u32), ConnectionError> {
    if point.x as usize >= width || point.y as usize >= height {
        return Err(touch_error("输入坐标超出当前截图"));
    }
    let x = f64::from(point.x) / width.saturating_sub(1).max(1) as f64;
    let y = f64::from(point.y) / height.saturating_sub(1).max(1) as f64;
    let (x, y) = match rotation {
        0 => (x, y),
        1 => (1.0 - y, x),
        2 => (1.0 - x, 1.0 - y),
        _ => (y, 1.0 - x),
    };
    Ok((
        (x * f64::from(limits.0)).round() as u32,
        (y * f64::from(limits.1)).round() as u32,
    ))
}

fn handshake(port: u16) -> std::io::Result<(TcpStream, (u32, u32, u32))> {
    let address = (Ipv4Addr::LOCALHOST, port).into();
    let timeout = Duration::from_millis(350);
    let stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut reader = BufReader::new(stream);
    let mut lines = [String::new(), String::new(), String::new()];
    for line in &mut lines {
        reader.read_line(line)?;
    }
    let [version, capabilities, pid] = lines;
    let fields: Vec<_> = capabilities.split_whitespace().collect();
    if let ["^", contacts, x, y, pressure] = fields.as_slice() {
        // Some touch devices do not report a pressure axis and advertise zero.
        if let (Ok(1..), Ok(x @ 1..), Ok(y @ 1..), Ok(pressure)) = (
            contacts.parse::<u32>(),
            x.parse::<u32>(),
            y.parse::<u32>(),
            pressure.parse::<u32>(),
        ) {
            if version.trim() == "v 1" && pid.starts_with("$ ") {
                return Ok((reader.into_inner(), (x, y, pressure)));
            }
        }
    }
    Err(std::io::Error::other("minitouch 握手格式无效"))
}

impl Drop for Minitouch {
    fn drop(&mut self) {
        if let Some(mut stream) = self.stream.take() {
            let _ = stream.write_all(b"r\nc\n");
        }
        if let Some(port) = self.port.take() {
            let _ = adb_text(&self.adb, &self.serial, &["forward", "--remove", &port]);
        }
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

fn adb_text(adb: &Path, serial: &str, args: &[&str]) -> Result<String, ConnectionError> {
    let args: Vec<_> = args.iter().map(OsStr::new).collect();
    Ok(String::from_utf8_lossy(&adb_command(adb, serial, &args)?.stdout).into_owned())
}

fn adb_command(adb: &Path, serial: &str, args: &[&OsStr]) -> Result<Output, ConnectionError> {
    let mut full_args = vec![OsStr::new("-s"), OsStr::new(serial)];
    full_args.extend_from_slice(args);
    let output = run_command(adb, &full_args, TIMEOUT).map_err(touch_error)?;
    if !output.status.success() {
        return Err(touch_error(String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(output)
}

fn touch_error(error: impl std::fmt::Display) -> ConnectionError {
    ConnectionError::new(format!("minitouch：{error}"))
}
