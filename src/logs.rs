use std::{
    collections::{HashMap, VecDeque},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) mod screenshots;

const PANEL_LIMIT: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Finished,
    Error,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "运行",
            Self::Warning => "警告",
            Self::Finished => "结束",
            Self::Error => "错误",
        }
    }
}

pub struct Entry {
    pub time: String,
    pub level: Level,
    pub task: String,
    pub message: String,
}

pub struct TaskLogs {
    directory: io::Result<PathBuf>,
    entries: HashMap<u64, VecDeque<Entry>>,
    pub save_error: Option<String>,
}

impl TaskLogs {
    pub fn new() -> Self {
        let directory = crate::global_config::data_directory().map(|path| path.join("logs"));
        let save_error = directory
            .as_ref()
            .map_err(io::Error::to_string)
            .and_then(|path| fs::create_dir_all(path).map_err(|error| error.to_string()))
            .err();
        Self {
            directory,
            entries: HashMap::new(),
            save_error,
        }
    }

    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref().ok()
    }

    pub fn entries(&self, profile_id: u64) -> impl DoubleEndedIterator<Item = &Entry> + Clone {
        self.entries.get(&profile_id).into_iter().flatten()
    }

    pub fn record(
        &mut self,
        profile_id: u64,
        profile_name: &str,
        task: &str,
        level: Level,
        message: String,
    ) {
        let (date, time) = local_timestamp();
        let entry = Entry {
            time,
            level,
            task: task.to_owned(),
            message,
        };
        self.save_error = match &self.directory {
            Ok(path) => persist(path, &date, profile_id, profile_name, &entry)
                .err()
                .map(|error| error.to_string()),
            Err(error) => Some(error.to_string()),
        };
        let entries = self.entries.entry(profile_id).or_default();
        if entries.len() == PANEL_LIMIT {
            entries.pop_front();
        }
        entries.push_back(entry);
    }

    pub fn open_directory(&self) -> io::Result<()> {
        let path = self
            .directory
            .as_ref()
            .map_err(|error| io::Error::new(error.kind(), error.to_string()))?;
        fs::create_dir_all(path)?;
        #[cfg(windows)]
        let program = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("SystemRoot is unavailable"))?
            .join("explorer.exe");
        #[cfg(not(windows))]
        let program = "xdg-open";
        Command::new(program).arg(path).spawn()?;
        Ok(())
    }
}

fn persist(
    directory: &Path,
    date: &str,
    profile_id: u64,
    profile_name: &str,
    entry: &Entry,
) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let line = format!(
        "{date} {} [{}] [配置 {profile_id} / {}] [{}] {}\n",
        entry.time,
        entry.level.label(),
        single_line(profile_name),
        single_line(&entry.task),
        single_line(&entry.message),
    );
    let append = |kind: &str| {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join(format!("{date}-{kind}.log")))?
            .write_all(line.as_bytes())
    };
    let tasks = append("tasks");
    if entry.level == Level::Error {
        let errors = append("errors");
        return tasks.and(errors);
    }
    tasks
}

fn single_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

#[cfg(windows)]
fn local_timestamp() -> (String, String) {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

    let mut time = std::mem::MaybeUninit::<SYSTEMTIME>::uninit();
    // GetLocalTime initializes the supplied SYSTEMTIME.
    let time = unsafe {
        GetLocalTime(time.as_mut_ptr());
        time.assume_init()
    };
    (
        format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay),
        format!("{:02}:{:02}:{:02}", time.wHour, time.wMinute, time.wSecond),
    )
}

#[cfg(not(windows))]
fn local_timestamp() -> (String, String) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    (
        format!("utc-day-{}", seconds / 86_400),
        format!(
            "{:02}:{:02}:{:02} UTC",
            seconds / 3_600 % 24,
            seconds / 60 % 60,
            seconds % 60
        ),
    )
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn log_panel_stays_in_bounds_as_long_errors_arrive_and_window_resizes() {
        use eframe::egui;

        let temp = tempfile::tempdir().unwrap();
        let mut logs = TaskLogs {
            directory: Ok(temp.path().join("logs")),
            entries: HashMap::new(),
            save_error: None,
        };
        let context = egui::Context::default();
        context.style_mut(|style| style.spacing.item_spacing = egui::vec2(10.0, 9.0));
        let mut panel = crate::ui::logs::Panel::default();
        let long_error = format!("capture failed\n{}", "C:\\logs\\capture.png".repeat(100));

        for (index, size) in [[348.0, 460.0], [348.0, 460.0], [284.0, 300.0]]
            .into_iter()
            .enumerate()
        {
            if index == 1 {
                for _ in 0..4 {
                    logs.record(1, "配置 1", "个人突破", Level::Error, long_error.clone());
                }
                logs.save_error = Some(long_error.clone());
            }
            let screen_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(screen_rect),
                    ..Default::default()
                },
                |context| {
                    let response = egui::CentralPanel::default().show(context, |ui| {
                        let bounds = ui.available_rect_before_wrap();
                        let status = logs.entries(1).next_back().map_or("Ready", |e| &e.message);
                        panel.show(ui, &logs, 1, status, false);
                        assert!(bounds.expand(1.0).contains_rect(ui.min_rect()));
                    });
                    assert!(screen_rect
                        .expand(1.0)
                        .contains_rect(response.response.rect));
                },
            );
        }
    }

    #[test]
    fn appends_task_and_error_logs_across_instances() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("logs");
        let open = || TaskLogs {
            directory: Ok(directory.clone()),
            entries: HashMap::new(),
            save_error: None,
        };
        open().record(1, "配置 1", "个人突破", Level::Info, "开始".into());
        open().record(
            2,
            "配置 2",
            "觉醒副本",
            Level::Error,
            "截图失败\n目标已关闭".into(),
        );

        let read = |kind: &str| {
            fs::read_dir(&directory)
                .unwrap()
                .map(|file| file.unwrap().path())
                .filter(|path| path.to_string_lossy().ends_with(&format!("-{kind}.log")))
                .map(|path| fs::read_to_string(path).unwrap())
                .collect::<String>()
        };
        let tasks = read("tasks");
        assert_eq!(tasks.lines().count(), 2);
        assert!(tasks.contains("[配置 1 / 配置 1] [个人突破] 开始"));
        let errors = read("errors");
        assert_eq!(errors.lines().count(), 1);
        assert!(errors.contains("[错误] [配置 2 / 配置 2] [觉醒副本] 截图失败 目标已关闭"));
    }
}
