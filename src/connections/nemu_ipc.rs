use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;

use libloading::os::windows::{
    Library, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
};

use super::{ConnectionError, PreviewImage};

type Connect = unsafe extern "C" fn(*const u16, i32) -> i32;
type Disconnect = unsafe extern "C" fn(i32);
type Capture = unsafe extern "C" fn(i32, i32, i32, *mut i32, *mut i32, *mut u8) -> i32;

pub struct NemuIpc {
    id: i32,
    disconnect: Disconnect,
    capture: Capture,
    _library: Library,
}

impl NemuIpc {
    pub fn open(root: &Path, instance: i32, version: &str) -> Result<Self, ConnectionError> {
        let versioned = root
            .join("nx_device")
            .join(version)
            .join("shell/sdk/external_renderer_ipc.dll");
        let path = [
            versioned,
            root.join("shell/sdk/external_renderer_ipc.dll"),
            root.join("nx_main/sdk/external_renderer_ipc.dll"),
        ]
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| ConnectionError::new("MuMu 安装目录中找不到截图 SDK"))?;
        // An absolute path and restricted DLL search keep dependency resolution scoped.
        let load_error = |error| ConnectionError::new(format!("加载 MuMu 截图 SDK 失败：{error}"));
        unsafe {
            let library = Library::load_with_flags(
                path,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )
            .map_err(load_error)?;
            let connect = *library
                .get::<Connect>(b"nemu_connect\0")
                .map_err(load_error)?;
            let disconnect = *library
                .get::<Disconnect>(b"nemu_disconnect\0")
                .map_err(load_error)?;
            let capture = *library
                .get::<Capture>(b"nemu_capture_display\0")
                .map_err(load_error)?;
            let wide: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
            let id = connect(wide.as_ptr(), instance);
            if id <= 0 {
                return Err(ConnectionError::new(format!(
                    "nemu_ipc 无法连接 MuMu 实例 {instance}"
                )));
            }
            Ok(Self {
                id,
                disconnect,
                capture,
                _library: library,
            })
        }
    }

    pub fn screenshot(&mut self) -> Result<PreviewImage, ConnectionError> {
        let (mut width, mut height) = (0, 0);
        let status = unsafe { (self.capture)(self.id, 0, 0, &mut width, &mut height, null_mut()) };
        if status != 0 || !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
            return Err(ConnectionError::new(format!(
                "nemu_ipc 无法读取截图尺寸（{status}，{width}×{height}）"
            )));
        }
        let size = width * height * 4;
        let expected = (width, height);
        let mut rgba = vec![0; size as usize];
        let status =
            unsafe { (self.capture)(self.id, 0, size, &mut width, &mut height, rgba.as_mut_ptr()) };
        if status != 0 || (width, height) != expected {
            return Err(ConnectionError::new(format!(
                "nemu_ipc 截图失败或尺寸发生变化（{status}）"
            )));
        }
        let stride = width as usize * 4;
        for y in 0..height as usize / 2 {
            let (top, bottom) = rgba.split_at_mut((height as usize - y - 1) * stride);
            top[y * stride..(y + 1) * stride].swap_with_slice(&mut bottom[..stride]);
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Ok(PreviewImage {
            width: width as usize,
            height: height as usize,
            rgba,
        })
    }
}

impl Drop for NemuIpc {
    fn drop(&mut self) {
        unsafe { (self.disconnect)(self.id) };
    }
}
