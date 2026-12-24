use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::{PreviewImage, PreviewWindow};

const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 24);

pub struct PreviewStream {
    pub window: PreviewWindow,
    latest: Arc<Mutex<Option<PreviewImage>>>,
}

impl PreviewStream {
    pub fn start(window: PreviewWindow, context: eframe::egui::Context) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let output = Arc::downgrade(&latest);
        thread::spawn(move || {
            let mut next_frame = Instant::now();
            while output.strong_count() > 0 {
                #[cfg(target_os = "windows")]
                let frame = super::desktop::capture_window_preview(window);
                #[cfg(not(target_os = "windows"))]
                let frame = None;
                let Some(slot) = output.upgrade() else {
                    break;
                };
                if let Some(frame) = frame {
                    *slot.lock().unwrap() = Some(frame);
                    context.request_repaint();
                }
                drop(slot);
                next_frame += FRAME_INTERVAL;
                let now = Instant::now();
                if next_frame < now {
                    next_frame = now;
                }
                thread::sleep(next_frame.saturating_duration_since(now));
            }
        });
        Self { window, latest }
    }

    pub fn take_frame(&self) -> Option<PreviewImage> {
        self.latest.lock().unwrap().take()
    }
}
