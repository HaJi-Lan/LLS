use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::connections::{ConnectionError, PreviewImage, TargetSession};

const BEFORE_LIMIT: usize = 2;

#[derive(Default)]
pub(crate) struct ErrorScreenshots {
    before: VecDeque<Arc<PreviewImage>>,
    current: Option<Arc<PreviewImage>>,
}

impl ErrorScreenshots {
    pub(crate) fn capture(
        &mut self,
        session: &mut dyn TargetSession,
    ) -> Result<Arc<PreviewImage>, ConnectionError> {
        if let Some(frame) = self.current.take() {
            if self.before.len() == BEFORE_LIMIT {
                self.before.pop_front();
            }
            self.before.push_back(frame);
        }
        let frame = Arc::new(session.screenshot()?);
        self.current = Some(Arc::clone(&frame));
        Ok(frame)
    }

    pub(crate) fn save(
        &self,
        profile_id: u64,
        after: Result<PreviewImage, ConnectionError>,
    ) -> String {
        if self.before.is_empty() && self.current.is_none() {
            if let Err(error) = &after {
                return format!("无可保存的错误截图（出错后补拍失败：{}）", error.message);
            }
        }
        match crate::global_config::data_directory()
            .and_then(|path| Self::new_directory(&path.join("logs"), profile_id))
        {
            Ok(directory) => self.write(&directory, after),
            Err(error) => format!("创建错误截图目录失败：{error}"),
        }
    }

    fn new_directory(logs: &Path, profile_id: u64) -> io::Result<PathBuf> {
        let (date, time) = super::local_timestamp();
        let parent = logs.join("screenshots").join(date);
        fs::create_dir_all(&parent)?;
        let time = time.replace(':', "-");
        for sequence in 1.. {
            let path = parent.join(format!("{time}-profile-{profile_id}-{sequence}"));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        unreachable!()
    }

    fn write(&self, directory: &Path, after: Result<PreviewImage, ConnectionError>) -> String {
        let mut saved = 0;
        let mut errors = Vec::new();
        let mut write_frame = |name: &str, frame: &PreviewImage| {
            let expected_size = frame
                .width
                .checked_mul(frame.height)
                .and_then(|size| size.checked_mul(4));
            if expected_size != Some(frame.rgba.len())
                || frame.width == 0
                || frame.height == 0
                || u32::try_from(frame.width).is_err()
                || u32::try_from(frame.height).is_err()
            {
                errors.push(format!("{name} 保存失败：截图尺寸无效"));
                return;
            }
            match image::save_buffer(
                directory.join(name),
                &frame.rgba,
                frame.width as u32,
                frame.height as u32,
                image::ColorType::Rgba8,
            ) {
                Ok(()) => saved += 1,
                Err(error) => errors.push(format!("{name} 保存失败：{error}")),
            }
        };

        for (index, frame) in self.before.iter().enumerate() {
            write_frame(&format!("before-{:02}.png", index + 1), frame);
        }
        if let Some(frame) = &self.current {
            write_frame("at-error.png", frame);
        }
        match after {
            Ok(frame) => write_frame("after.png", &frame),
            Err(error) => errors.push(format!("出错后补拍失败：{}", error.message)),
        }

        let mut message = format!("错误截图已保存 {saved} 张 · {}", directory.display());
        if !errors.is_empty() {
            message.push_str(" · ");
            message.push_str(&errors.join(" · "));
        }
        message
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    struct Frames(u8);

    impl TargetSession for Frames {
        fn check_available(&self) -> Result<(), ConnectionError> {
            Ok(())
        }

        fn screenshot(&mut self) -> Result<PreviewImage, ConnectionError> {
            self.0 += 1;
            if self.0 == 6 {
                return Err(ConnectionError::new("窗口已关闭"));
            }
            Ok(PreviewImage {
                width: 1,
                height: 1,
                rgba: vec![self.0, 0, 0, 255],
            })
        }
    }

    #[test]
    fn saves_recent_frames_in_order_and_keeps_them_if_the_window_closes() {
        let temp = tempfile::tempdir().unwrap();
        let mut source = Frames(0);
        let mut screenshots = ErrorScreenshots::default();
        for _ in 0..4 {
            screenshots.capture(&mut source).unwrap();
        }
        let first = ErrorScreenshots::new_directory(temp.path(), 9).unwrap();
        assert!(screenshots
            .write(&first, source.screenshot())
            .contains("4 张"));
        for (name, red) in [
            ("before-01.png", 2),
            ("before-02.png", 3),
            ("at-error.png", 4),
            ("after.png", 5),
        ] {
            let pixels = image::open(first.join(name)).unwrap().into_rgba8();
            assert_eq!(pixels.get_pixel(0, 0).0, [red, 0, 0, 255]);
        }
        assert!(screenshots.capture(&mut source).is_err());
        let second = ErrorScreenshots::new_directory(temp.path(), 9).unwrap();
        let result = screenshots.write(&second, Err(ConnectionError::new("窗口已关闭")));
        assert_ne!(first, second);
        assert!(result.contains("2 张"));
        assert!(result.contains("出错后补拍失败"));
        assert!(second.join("before-02.png").is_file());
        assert!(!second.join("at-error.png").exists());
        assert!(!second.join("after.png").exists());
    }
}
