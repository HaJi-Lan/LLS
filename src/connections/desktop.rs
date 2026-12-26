#[cfg(target_os = "windows")]
use super::PreviewImage;
use super::{
    ConnectionError, DiscoveryError, TargetCandidate, TargetConnector, TargetDiscovery, TargetId,
    TargetKind, TargetSession,
};

const GAME_WINDOW_TITLES: [&str; 2] = [
    "\u{9634}\u{9633}\u{5e08}-\u{7f51}\u{6613}\u{6e38}\u{620f}",
    "\u{9634}\u{9633}\u{5e08}-MuMu\u{6a21}\u{62df}\u{5668}\u{4e13}\u{7248}",
];
const PREVIEW_MAX_WIDTH: usize = 480;
const PREVIEW_MAX_HEIGHT: usize = 270;
#[cfg(windows)]
const GAME_CLIENT_SIZE: (i32, i32) = (1280, 720);

#[cfg(windows)]
fn near_game_client_size((width, height): (i32, i32)) -> bool {
    width.abs_diff(GAME_CLIENT_SIZE.0) <= 2 && height.abs_diff(GAME_CLIENT_SIZE.1) <= 2
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DesktopWindowBackend;

impl TargetDiscovery for DesktopWindowBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::DesktopWindow
    }

    fn discover(&self) -> Result<Vec<TargetCandidate>, DiscoveryError> {
        #[cfg(not(target_os = "windows"))]
        {
            return Err(DiscoveryError {
                kind: TargetKind::DesktopWindow,
                message: "桌面端窗口自动发现仅支持 Windows".into(),
            });
        }

        #[cfg(target_os = "windows")]
        {
            let windows = enumerate_visible_windows().map_err(|message| DiscoveryError {
                kind: TargetKind::DesktopWindow,
                message,
            })?;
            let mut candidates: Vec<_> = windows
                .into_iter()
                .filter(|window| is_target_title(&window.title))
                .map(|window| TargetCandidate {
                    id: TargetId::DesktopWindow {
                        pid: window.pid,
                        hwnd: window.hwnd,
                    },
                    kind: TargetKind::DesktopWindow,
                    title: window.title,
                    detail: format!("进程 {} · 窗口 0x{:X}", window.pid, window.hwnd),
                    preview: Some(super::PreviewWindow {
                        pid: window.pid,
                        hwnd: window.hwnd,
                    }),
                })
                .collect();
            candidates.sort_by(|left, right| left.id.cmp(&right.id));
            Ok(candidates)
        }
    }
}

impl TargetConnector for DesktopWindowBackend {
    fn kind(&self) -> TargetKind {
        TargetKind::DesktopWindow
    }

    fn prepare_binding(&self, id: &TargetId) -> Result<(), ConnectionError> {
        let session = DesktopWindowSession::from_id(id)?;
        session.check_available()?;
        #[cfg(windows)]
        session.calibrate_client_size()?;
        Ok(())
    }

    fn connect(&self, id: &TargetId) -> Result<Box<dyn TargetSession>, ConnectionError> {
        let session = DesktopWindowSession::from_id(id)?;
        session.check_available()?;
        #[cfg(windows)]
        session.calibrate_client_size()?;
        Ok(Box::new(session))
    }
}

struct DesktopWindowSession {
    pid: u32,
    hwnd: isize,
}

impl DesktopWindowSession {
    fn from_id(id: &TargetId) -> Result<Self, ConnectionError> {
        let TargetId::DesktopWindow { pid, hwnd } = id else {
            return Err(ConnectionError {
                message: "所选目标不是桌面端窗口".into(),
            });
        };
        Ok(Self {
            pid: *pid,
            hwnd: *hwnd,
        })
    }

    #[cfg(windows)]
    fn calibrate_client_size(&self) -> Result<(), ConnectionError> {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetClientRect, GetWindowRect, IsIconic, IsZoomed, SetWindowPos, ShowWindow,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_RESTORE, SW_SHOWNOACTIVATE,
        };

        let hwnd = self.hwnd;
        if unsafe { IsZoomed(hwnd) != 0 } {
            unsafe { ShowWindow(hwnd, SW_RESTORE) };
        } else if unsafe { IsIconic(hwnd) != 0 } {
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
        let client_size = || {
            let mut client = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
                return Err(ConnectionError::new("无法读取桌面端客户区尺寸"));
            }
            Ok((client.right - client.left, client.bottom - client.top))
        };
        // Measure the actual frame because window styles and DPI affect the border.
        for _ in 0..3 {
            let current = client_size()?;
            if current == GAME_CLIENT_SIZE {
                return Ok(());
            }
            let mut outer = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetWindowRect(hwnd, &mut outer) } == 0 {
                return Err(ConnectionError::new("无法读取桌面端窗口尺寸"));
            }
            let width = outer.right - outer.left + GAME_CLIENT_SIZE.0 - current.0;
            let height = outer.bottom - outer.top + GAME_CLIENT_SIZE.1 - current.1;
            self.check_available()?;
            if unsafe {
                SetWindowPos(
                    hwnd,
                    0,
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            } == 0
            {
                return Err(ConnectionError::new(format!(
                    "调整桌面端窗口失败：{}",
                    std::io::Error::last_os_error()
                )));
            }
        }
        let (width, height) = client_size()?;
        // Some windows round their client size, even after correcting the outer frame.
        // Recognition uses 1280×720 and input uses the measured capture size.
        if near_game_client_size((width, height)) {
            return Ok(());
        }
        Err(ConnectionError::new(format!(
            "桌面端客户区校准失败，当前 {width}×{height}，需要 1280×720"
        )))
    }
}

impl TargetSession for DesktopWindowSession {
    #[cfg(windows)]
    fn screenshot(&mut self) -> Result<PreviewImage, ConnectionError> {
        let window = super::PreviewWindow {
            pid: self.pid,
            hwnd: self.hwnd,
        };
        let capture = || {
            capture_window(window, false)
                .ok_or_else(|| ConnectionError::new("桌面端客户区截图失败"))
        };
        let mut frame = capture()?;
        if !near_game_client_size((frame.width as i32, frame.height as i32)) {
            self.calibrate_client_size()?;
            frame = capture()?;
        }
        let size = (frame.width as i32, frame.height as i32);
        if !near_game_client_size(size) {
            return Err(ConnectionError::new(format!(
                "桌面端截图尺寸为 {}×{}，校准后仍未接近 1280×720",
                frame.width, frame.height
            )));
        }
        Ok(frame)
    }

    #[cfg(windows)]
    fn pointer(&mut self, points: &[super::Point]) -> Result<(), ConnectionError> {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetClientRect, PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        };

        self.check_available()?;
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetClientRect(self.hwnd, &mut rect) } == 0 {
            return Err(ConnectionError::new("无法获取桌面端客户区"));
        }
        if points.is_empty() {
            return Err(ConnectionError::new("请输入至少一个坐标"));
        }
        let coordinates: Vec<_> = points
            .iter()
            .map(|point| {
                if point.x >= rect.right.min(i16::MAX as i32).max(0) as u32
                    || point.y >= rect.bottom.min(i16::MAX as i32).max(0) as u32
                {
                    return Err(ConnectionError::new("输入坐标超出桌面端客户区"));
                }
                Ok((point.x | (point.y << 16)) as isize)
            })
            .collect::<Result<_, _>>()?;
        let post = |message, flags, point| {
            if unsafe { PostMessageW(self.hwnd, message, flags, point) } == 0 {
                return Err(ConnectionError::new(format!(
                    "PostMessageW 失败：{}",
                    std::io::Error::last_os_error()
                )));
            }
            Ok(())
        };
        let mut last = coordinates[0];
        post(WM_MOUSEMOVE, 0, last)?;
        post(WM_LBUTTONDOWN, 1, last)?;
        for &point in &coordinates[1..] {
            std::thread::sleep(std::time::Duration::from_millis(16));
            if let Err(error) = post(WM_MOUSEMOVE, 1, point) {
                let _ = post(WM_LBUTTONUP, 0, last);
                return Err(error);
            }
            last = point;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
        post(WM_LBUTTONUP, 0, last)
    }

    fn check_available(&self) -> Result<(), ConnectionError> {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};

            let hwnd = self.hwnd as windows_sys::Win32::Foundation::HWND;
            if unsafe { IsWindow(hwnd) } == 0 {
                return Err(ConnectionError {
                    message: "阴阳师桌面窗口已关闭".into(),
                });
            }
            let mut current_pid = 0;
            if unsafe { GetWindowThreadProcessId(hwnd, &mut current_pid) } == 0
                || current_pid != self.pid
            {
                return Err(ConnectionError {
                    message: "阴阳师桌面窗口实例已变化".into(),
                });
            }
            Ok(())
        }

        #[cfg(not(target_os = "windows"))]
        {
            Err(ConnectionError {
                message: "桌面端窗口连接仅支持 Windows".into(),
            })
        }
    }
}

fn is_target_title(title: &str) -> bool {
    GAME_WINDOW_TITLES.contains(&title)
}

#[cfg(target_os = "windows")]
#[derive(Clone, Debug)]
struct WindowInfo {
    hwnd: isize,
    pid: u32,
    title: String,
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn collect_window(
    hwnd: windows_sys::Win32::Foundation::HWND,
    parameter: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::BOOL {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    };

    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }

    let title_length = GetWindowTextLengthW(hwnd);
    if title_length <= 0 || title_length > 512 {
        return 1;
    }

    let mut title = vec![0u16; title_length as usize + 1];
    let copied = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
    if copied <= 0 {
        return 1;
    }

    let mut pid = 0;
    if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == 0 {
        return 1;
    }

    let windows = &mut *(parameter as *mut Vec<WindowInfo>);
    windows.push(WindowInfo {
        hwnd,
        pid,
        title: String::from_utf16_lossy(&title[..copied as usize]),
    });
    1
}

#[cfg(target_os = "windows")]
fn enumerate_visible_windows() -> Result<Vec<WindowInfo>, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;

    let mut windows = Vec::new();
    let succeeded = unsafe {
        EnumWindows(
            Some(collect_window),
            (&mut windows as *mut Vec<WindowInfo>) as isize,
        )
    };
    if succeeded == 0 {
        Err("Windows 窗口枚举失败".into())
    } else {
        Ok(windows)
    }
}

#[cfg(target_os = "windows")]
pub(super) fn capture_window_preview(window: super::PreviewWindow) -> Option<PreviewImage> {
    capture_window(window, true)
}

#[cfg(target_os = "windows")]
fn capture_window(window: super::PreviewWindow, preview: bool) -> Option<PreviewImage> {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
        ReleaseDC, SelectObject, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        HBITMAP, HGDIOBJ, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowThreadProcessId};

    let hwnd = window.hwnd;
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 || pid != window.pid {
        return None;
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return None;
    }
    let source_width = (rect.right - rect.left).max(1) as usize;
    let source_height = (rect.bottom - rect.top).max(1) as usize;
    let scale = if preview {
        (PREVIEW_MAX_WIDTH as f64 / source_width as f64)
            .min(PREVIEW_MAX_HEIGHT as f64 / source_height as f64)
            .min(1.0)
    } else {
        1.0
    };
    let width = (source_width as f64 * scale).round().max(1.0) as usize;
    let height = (source_height as f64 * scale).round().max(1.0) as usize;

    unsafe {
        let source_dc = GetDC(hwnd);
        if source_dc == 0 {
            return None;
        }
        let memory_dc = CreateCompatibleDC(source_dc);
        if memory_dc == 0 {
            ReleaseDC(hwnd, source_dc);
            return None;
        }

        let mut bitmap_info: BITMAPINFO = std::mem::zeroed();
        bitmap_info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut c_void = null_mut();
        let bitmap: HBITMAP =
            CreateDIBSection(source_dc, &bitmap_info, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bitmap == 0 || bits.is_null() {
            if bitmap != 0 {
                DeleteObject(bitmap as HGDIOBJ);
            }
            DeleteDC(memory_dc);
            ReleaseDC(hwnd, source_dc);
            return None;
        }

        let previous = SelectObject(memory_dc, bitmap as HGDIOBJ);
        let copied = if previous == 0 || previous == -1 {
            0
        } else if preview {
            StretchBlt(
                memory_dc,
                0,
                0,
                width as i32,
                height as i32,
                source_dc,
                0,
                0,
                source_width as i32,
                source_height as i32,
                SRCCOPY,
            )
        } else {
            BitBlt(
                memory_dc,
                0,
                0,
                width as i32,
                height as i32,
                source_dc,
                0,
                0,
                SRCCOPY,
            )
        };
        let flushed = GdiFlush();
        let preview = if previous == 0 || previous == -1 || copied == 0 || flushed == 0 {
            None
        } else {
            let bgra = std::slice::from_raw_parts(bits.cast::<u8>(), width * height * 4);
            let mut rgba = Vec::with_capacity(bgra.len());
            let (pixels, _) = bgra.as_chunks::<4>();
            for pixel in pixels {
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
            Some(PreviewImage {
                width,
                height,
                rgba,
            })
        };

        if previous != 0 && previous != -1 {
            SelectObject(memory_dc, previous);
        }
        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(memory_dc);
        ReleaseDC(hwnd, source_dc);
        preview
    }
}

#[cfg(test)]
mod tests {
    use crate::connections::TargetId;

    use super::is_target_title;

    #[cfg(windows)]
    #[test]
    fn desktop_binding_calibrates_the_client_rectangle_for_bitblt() {
        use super::{DesktopWindowBackend, DesktopWindowSession, TargetConnector, TargetSession};
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{
            CreateSolidBrush, DeleteObject, FillRect, GdiFlush, GetDC, ReleaseDC,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        let class: Vec<_> = "STATIC".encode_utf16().chain([0]).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                80,
                80,
                260,
                160,
                0,
                0,
                0,
                std::ptr::null(),
            )
        };
        assert_ne!(hwnd, 0);
        let mut session = DesktopWindowSession {
            pid: std::process::id(),
            hwnd,
        };
        let binding = DesktopWindowBackend.prepare_binding(&TargetId::DesktopWindow {
            pid: session.pid,
            hwnd,
        });
        binding.unwrap();
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            assert_ne!(
                SetWindowPos(
                    hwnd,
                    0,
                    0,
                    0,
                    640,
                    400,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                ),
                0
            );
        }
        let recalibrated = session.screenshot().unwrap();
        assert_eq!((recalibrated.width, recalibrated.height), (1280, 720));
        let mut client: RECT = unsafe { std::mem::zeroed() };
        let mut window: RECT = unsafe { std::mem::zeroed() };
        let (client_ok, window_ok, painted) = unsafe {
            let client_ok = GetClientRect(hwnd, &mut client);
            let window_ok = GetWindowRect(hwnd, &mut window);
            let dc = GetDC(hwnd);
            let brush = CreateSolidBrush(0x563412);
            let painted = FillRect(dc, &client, brush);
            GdiFlush();
            DeleteObject(brush);
            ReleaseDC(hwnd, dc);
            (client_ok, window_ok, painted)
        };
        let result = session.screenshot();
        unsafe { DestroyWindow(hwnd) };
        assert_ne!(client_ok, 0);
        assert_ne!(window_ok, 0);
        assert_ne!(painted, 0);
        let frame = result.unwrap();
        assert_eq!((frame.width, frame.height), (1280, 720));
        assert_eq!(
            (frame.width, frame.height),
            (client.right as usize, client.bottom as usize)
        );
        assert!(frame.height < (window.bottom - window.top) as usize);
        let center = (frame.height / 2 * frame.width + frame.width / 2) * 4;
        assert_eq!(&frame.rgba[center..center + 4], &[0x12, 0x34, 0x56, 255]);
    }

    #[cfg(windows)]
    #[test]
    fn background_drag_posts_client_mouse_messages() {
        use super::{DesktopWindowSession, TargetSession};
        use crate::connections::Point;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        let class: Vec<_> = "STATIC".encode_utf16().chain([0]).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                100,
                100,
                0,
                0,
                0,
                std::ptr::null(),
            )
        };
        assert_ne!(hwnd, 0);
        let session = DesktopWindowSession {
            pid: std::process::id(),
            hwnd,
        };
        let mut session = session;
        let result = session.pointer(&[Point { x: 10, y: 20 }, Point { x: 30, y: 40 }]);
        let mut messages = Vec::new();
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut message, hwnd, WM_MOUSEFIRST, WM_MOUSELAST, PM_REMOVE) }
            != 0
        {
            messages.push((message.message, message.wParam, message.lParam));
        }
        unsafe { DestroyWindow(hwnd) };
        result.unwrap();
        let start = 10 | (20 << 16);
        let end = 30 | (40 << 16);
        assert_eq!(
            messages,
            [
                (WM_MOUSEMOVE, 0, start),
                (WM_LBUTTONDOWN, 1, start),
                (WM_MOUSEMOVE, 1, end),
                (WM_LBUTTONUP, 0, end),
            ]
        );
    }

    #[test]
    fn desktop_filter_accepts_only_special_edition_title() {
        assert!(is_target_title(
            "\u{9634}\u{9633}\u{5e08}-\u{7f51}\u{6613}\u{6e38}\u{620f}"
        ));
        assert!(is_target_title(
            "\u{9634}\u{9633}\u{5e08}-MuMu\u{6a21}\u{62df}\u{5668}\u{4e13}\u{7248}"
        ));
        assert!(!is_target_title("\u{9634}\u{9633}\u{5e08}"));
        assert!(!is_target_title(
            "\u{9634}\u{9633}\u{5e08}-\u{7f51}\u{6613}\u{6e38}\u{620f} - Chrome"
        ));
        assert!(!is_target_title("\u{9634}\u{9633}\u{5e08}-MuMu"));
        assert!(!is_target_title("Browser"));
    }

    #[test]
    fn desktop_window_identity_includes_pid_and_handle() {
        let first = TargetId::DesktopWindow { pid: 42, hwnd: 100 };
        let second = TargetId::DesktopWindow { pid: 42, hwnd: 101 };
        let third = TargetId::DesktopWindow { pid: 43, hwnd: 100 };

        assert_ne!(first, second);
        assert_ne!(first, third);
    }
}
