use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, TryLockError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::connections::{Point, TargetId, TargetSession};
use crate::logs::screenshots::ErrorScreenshots;
use crate::profiles::TaskProfile;
use crate::tasks::{
    abyss::AbyssRun, climb::ClimbRun, common::Action, soul::SoulRun, TaskDefinition,
};
use crate::{
    costume::CostumeDetector,
    emergency::{self, NetworkAlert},
    global_config::GlobalConfig,
    ocr::Ocr,
    vision,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEvent {
    pub profile_id: u64,
    pub kind: RunEventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunEventKind {
    Status(String),
    Warning(String),
    Finished(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    AlreadyRunning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopError {
    NotRunning,
}

struct Worker {
    cancellation: Arc<AtomicBool>,
    target_lost: Arc<AtomicBool>,
    events: Receiver<RunEventKind>,
    terminal: Option<RunEventKind>,
    handle: JoinHandle<()>,
}

#[derive(Default)]
pub struct RunRegistry {
    workers: HashMap<u64, Worker>,
    ocr: Weak<Mutex<Option<Ocr>>>,
}

impl RunRegistry {
    pub fn start(
        &mut self,
        profile: TaskProfile,
        task: TaskDefinition,
        session: Box<dyn TargetSession>,
        config: GlobalConfig,
    ) -> Result<(), StartError> {
        if self.workers.contains_key(&profile.id) {
            return Err(StartError::AlreadyRunning);
        }

        let (sender, events) = mpsc::channel();
        let cancellation = Arc::new(AtomicBool::new(false));
        let worker_cancellation = Arc::clone(&cancellation);
        let target_lost = Arc::new(AtomicBool::new(false));
        let worker_target_lost = Arc::clone(&target_lost);
        let profile_id = profile.id;
        let task_name = task.name;
        let ocr = self.ocr.upgrade().unwrap_or_else(|| {
            let shared = Arc::new(Mutex::new(None));
            self.ocr = Arc::downgrade(&shared);
            shared
        });
        let handle = thread::spawn(move || {
            execute_task(
                profile,
                task_name,
                session,
                config,
                worker_cancellation,
                worker_target_lost,
                sender,
                &ocr,
            );
        });

        self.workers.insert(
            profile_id,
            Worker {
                cancellation,
                target_lost,
                events,
                terminal: None,
                handle,
            },
        );
        Ok(())
    }

    pub fn stop(&mut self, profile_id: u64) -> Result<(), StopError> {
        let worker = self
            .workers
            .get_mut(&profile_id)
            .ok_or(StopError::NotRunning)?;
        worker.cancellation.store(true, Ordering::Release);
        worker.terminal = Some(RunEventKind::Finished("任务已停止".into()));
        Ok(())
    }

    pub fn target_lost(&mut self, profile_id: u64, reason: String) {
        if let Some(worker) = self.workers.get_mut(&profile_id) {
            worker.target_lost.store(true, Ordering::Release);
            worker.cancellation.store(true, Ordering::Release);
            worker.terminal = Some(RunEventKind::Failed(reason));
        }
    }

    pub fn poll(&mut self) -> Vec<RunEvent> {
        let mut completed = Vec::new();
        let mut events = Vec::new();

        for (&profile_id, worker) in &mut self.workers {
            if worker.terminal.is_some() && !worker.handle.is_finished() {
                continue;
            }
            if let Some(terminal) = worker.terminal.take() {
                for kind in worker.events.try_iter() {
                    if matches!(kind, RunEventKind::Status(_) | RunEventKind::Warning(_)) {
                        events.push(RunEvent { profile_id, kind });
                    }
                }
                events.push(RunEvent {
                    profile_id,
                    kind: terminal,
                });
                completed.push(profile_id);
                continue;
            }

            loop {
                match worker.events.try_recv() {
                    Ok(kind @ (RunEventKind::Finished(_) | RunEventKind::Failed(_))) => {
                        worker.terminal = Some(kind);
                        break;
                    }
                    Ok(kind) => events.push(RunEvent { profile_id, kind }),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        worker.terminal = Some(RunEventKind::Failed("任务运行线程意外退出".into()));
                        break;
                    }
                }
            }
        }

        for profile_id in completed {
            if let Some(worker) = self.workers.remove(&profile_id) {
                let _ = worker.handle.join();
            }
        }
        events
    }

    pub fn is_running(&self, profile_id: u64) -> bool {
        self.workers.contains_key(&profile_id)
    }

    pub fn shutdown(&mut self) -> Vec<RunEvent> {
        let mut events = Vec::new();
        for (profile_id, worker) in self.workers.drain() {
            worker.cancellation.store(true, Ordering::Release);
            let mut terminal = worker.terminal;
            for kind in worker.events.try_iter() {
                match kind {
                    RunEventKind::Status(_) | RunEventKind::Warning(_) => {
                        events.push(RunEvent { profile_id, kind });
                    }
                    _ => {
                        terminal.get_or_insert(kind);
                    }
                }
            }
            events.push(RunEvent {
                profile_id,
                kind: terminal
                    .unwrap_or_else(|| RunEventKind::Finished("面板关闭，任务已中断".into())),
            });
        }
        events
    }
}

fn execute_task(
    profile: TaskProfile,
    task_name: String,
    mut session: Box<dyn TargetSession>,
    config: GlobalConfig,
    cancellation: Arc<AtomicBool>,
    target_lost: Arc<AtomicBool>,
    events: Sender<RunEventKind>,
    ocr: &Mutex<Option<Ocr>>,
) {
    let mut screenshots = ErrorScreenshots::default();
    let result = monitor(
        &profile,
        &task_name,
        session.as_mut(),
        config,
        &cancellation,
        &events,
        &mut screenshots,
        ocr,
    );
    if result.is_err() && !cancellation.load(Ordering::Acquire) {
        wait_for_next_frame(Duration::from_millis(500), &cancellation);
    }
    if target_lost.load(Ordering::Acquire) {
        let _ = events.send(RunEventKind::Warning(
            screenshots.save(profile.id, session.screenshot()),
        ));
    } else if let Err(error) = result {
        if cancellation.load(Ordering::Acquire) {
            return;
        }
        let after = session.screenshot();
        let diagnostics = screenshots.save(profile.id, after);
        let _ = events.send(RunEventKind::Failed(format!("{error} · {diagnostics}")));
    }
}

enum TaskRun {
    Dungeon(Box<SoulRun>),
    Abyss(Box<AbyssRun>),
    Climb(Box<ClimbRun>),
}

fn monitor(
    profile: &TaskProfile,
    task_name: &str,
    session: &mut dyn TargetSession,
    config: GlobalConfig,
    cancellation: &AtomicBool,
    events: &Sender<RunEventKind>,
    screenshots: &mut ErrorScreenshots,
    ocr: &Mutex<Option<Ocr>>,
) -> Result<(), String> {
    let cancelled = || cancellation.load(Ordering::Acquire);
    let log = |text| {
        let _ = events.send(RunEventKind::Status(text));
    };
    let warn = |text| {
        let _ = events.send(RunEventKind::Warning(text));
    };
    if cancelled() {
        return Ok(());
    }
    session.check_available().map_err(|error| error.message)?;
    let source = match profile.target.as_ref() {
        Some(TargetId::DesktopWindow { .. }) => "桌面端 BitBlt",
        Some(TargetId::AdbSerial(_)) => "MuMu nemu_ipc",
        None => "游戏窗口",
    };
    log(format!(
        "{} · {task_name} · 正在启动画面监测 · {source}",
        profile.name
    ));
    if profile.task_id == "abyss" {
        if let Some(message) = crate::tasks::abyss::AbyssSettings::day_notice() {
            let _ = events.send(RunEventKind::Finished(message));
            return Ok(());
        }
    }
    let costumes = CostumeDetector::new(&config).map_err(|error| error.to_string())?;
    let mut task = if profile.task_id == "abyss" {
        Some(TaskRun::Abyss(Box::new(AbyssRun::new(
            profile.instances.abyss.clone(),
            &config,
        )?)))
    } else if profile.task_id == "climb" {
        Some(TaskRun::Climb(Box::new(ClimbRun::new(
            &profile.instances.climb,
            &config,
        )?)))
    } else {
        SoulRun::with_instances(
            &profile.task_id,
            profile.sougenbi_stage,
            profile.repeat_count,
            &config,
            &profile.orochi,
            &profile.instances,
        )?
        .map(|run| TaskRun::Dungeon(Box::new(run)))
    };
    let mut next_costume = Instant::now();
    let mut previous_costumes: Vec<&str> = Vec::new();
    let mut next_popup = Instant::now();
    let mut previous_network = None;
    let mut last_restart = None;
    let mut reported_size = None;
    while !cancelled() {
        let frame = screenshots
            .capture(session)
            .map_err(|error| error.message)?;
        if cancelled() {
            break;
        }
        let Some(gray) = vision::normalize(&frame) else {
            return Err(format!(
                "收到 {}×{} 的画面，识别需要 16:9 游戏画面",
                frame.width, frame.height
            ));
        };
        if let Some(alert) = emergency::network(&gray) {
            if alert == NetworkAlert::Temporary && config.when_network_abnormal == "wait_10s" {
                if previous_network != Some(alert) {
                    warn("检测到网络异常，等待 10 秒后复查".into());
                }
            } else {
                if last_restart
                    .is_some_and(|last: Instant| last.elapsed() < Duration::from_secs(60))
                {
                    return Err("重启后仍出现网络错误，请检查游戏连接".into());
                }
                warn("检测到网络故障，正在重启游戏".into());
                if cancelled() {
                    break;
                }
                session.restart_game().map_err(|error| error.message)?;
                match &mut task {
                    Some(TaskRun::Dungeon(run)) => run.recover(),
                    Some(TaskRun::Abyss(run)) => run.recover(),
                    Some(TaskRun::Climb(run)) => run.recover(),
                    None => {}
                }
                last_restart = Some(Instant::now());
            }
            previous_network = Some(alert);
            let retry_delay = Duration::from_secs(10);
            match &mut task {
                Some(TaskRun::Dungeon(run)) => run.pause_for(retry_delay),
                Some(TaskRun::Abyss(run)) => run.pause_for(retry_delay),
                Some(TaskRun::Climb(run)) => run.pause_for(retry_delay),
                None => {}
            }
            wait_for_next_frame(retry_delay, cancellation);
            continue;
        }
        if previous_network.take().is_some() {
            log("游戏画面已恢复，继续监测".into());
        }

        if Instant::now() >= next_popup {
            let mut action = emergency::invitation(&gray, &config.friend_invitation);
            if action.is_none() && config.home_client_clear {
                if let Some(point) = emergency::cache_confirm_button(&gray) {
                    let text = with_ocr(ocr, cancellation, |engine| engine.read(&frame))?;
                    if emergency::is_cache_prompt(&text) {
                        // OCR takes time. Recheck the button in a fresh frame before clicking.
                        let current = screenshots
                            .capture(session)
                            .map_err(|error| error.message)?;
                        let button = vision::normalize(&current)
                            .as_ref()
                            .filter(|current| vision::same_dialog(&gray, current))
                            .and_then(emergency::cache_confirm_button);
                        if (current.width, current.height) == (frame.width, frame.height)
                            && button
                                .is_some_and(|button| button.x == point.x && button.y == point.y)
                        {
                            action = Some((point, "确认庭院缓存清理提示"));
                        }
                    }
                    next_popup = Instant::now() + Duration::from_millis(800);
                }
            }
            if let Some((point, message)) = action {
                if cancelled() {
                    break;
                }
                let point = vision::frame_point(point, &frame);
                log(send_pointer(session, &[point], Some(message))?);
                next_popup = Instant::now() + Duration::from_millis(800);
                wait_for_next_frame(Duration::from_millis(300), cancellation);
                continue;
            }
        }

        if reported_size != Some((frame.width, frame.height)) {
            log(format!(
                "{source} · 原始采集 {}×{} · 任务识别 {}×{}",
                frame.width,
                frame.height,
                gray.width(),
                gray.height()
            ));
            reported_size = Some((frame.width, frame.height));
        }

        if Instant::now() >= next_costume {
            let detected = costumes.detect(&gray);
            for label in detected
                .iter()
                .filter(|label| !previous_costumes.contains(*label))
            {
                log(format!("已识别配置装饰 · {label}"));
            }
            previous_costumes = detected;
            next_costume = Instant::now() + Duration::from_secs(2);
        }
        if let Some(task) = &mut task {
            let mut read = |crop: &image::RgbImage, mode| {
                with_ocr(ocr, cancellation, |engine| engine.read_lines(crop, mode))
            };
            let action = match task {
                TaskRun::Dungeon(run) => run.step(&gray, &costumes, read)?,
                TaskRun::Abyss(run) => run.step(&gray, &costumes, &mut read)?,
                TaskRun::Climb(run) => run.step(&gray, &costumes, &mut read)?,
            };
            match action {
                Action::Wait => {}
                Action::Progress(message) => log(message),
                Action::Done(message) => {
                    let _ = events.send(RunEventKind::Finished(message));
                    return Ok(());
                }
                Action::Click(point) | Action::ClickWithProgress(point, _) => {
                    if cancelled() {
                        break;
                    }
                    let description = match &action {
                        Action::ClickWithProgress(_, message) => Some(message.as_str()),
                        _ => None,
                    };
                    let point = vision::frame_point(point, &frame);
                    log(send_pointer(session, &[point], description)?);
                }
                Action::Drag(start, end) => {
                    if cancelled() {
                        break;
                    }
                    let points: [_; 12] = std::array::from_fn(|index| {
                        let interpolate = |from: u32, to: u32| {
                            (from * (11 - index as u32) + to * index as u32) / 11
                        };
                        vision::frame_point(
                            Point {
                                x: interpolate(start.x, end.x),
                                y: interpolate(start.y, end.y),
                            },
                            &frame,
                        )
                    });
                    log(send_pointer(session, &points, None)?);
                }
            }
        }
        wait_for_next_frame(Duration::from_millis(350), cancellation);
    }
    Ok(())
}

fn send_pointer(
    session: &mut dyn TargetSession,
    points: &[Point],
    description: Option<&str>,
) -> Result<String, String> {
    let position = |point: &Point| format!("({}, {})", point.x, point.y);
    let operation = match points {
        [point] => format!("点击 {}", position(point)),
        [start, .., end] => format!("拖动 {} → {}", position(start), position(end)),
        [] => return Err("输入操作没有坐标".into()),
    };
    let step = match description {
        Some(description) => format!("{description} · {operation}"),
        None => operation,
    };
    session
        .pointer(points)
        .map_err(|error| format!("{step}失败：{}", error.message))?;
    Ok(step)
}

fn with_ocr<T>(
    shared: &Mutex<Option<Ocr>>,
    cancellation: &AtomicBool,
    read: impl FnOnce(&mut Ocr) -> Result<T, Box<dyn std::error::Error>>,
) -> Result<T, String> {
    let mut ocr = loop {
        if cancellation.load(Ordering::Acquire) {
            return Err("OCR 等待已取消".into());
        }
        match shared.try_lock() {
            Ok(ocr) => break ocr,
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(10)),
            Err(TryLockError::Poisoned(_)) => return Err("OCR 会话意外中断".into()),
        }
    };
    let engine = match ocr.as_mut() {
        Some(engine) => engine,
        None => ocr.insert(Ocr::new().map_err(|error| format!("PP-OCRv6 初始化失败：{error}"))?),
    };
    if cancellation.load(Ordering::Acquire) {
        return Err("OCR 推理已取消".into());
    }
    read(engine).map_err(|error| format!("PP-OCRv6 推理失败：{error}"))
}

fn wait_for_next_frame(delay: Duration, cancellation: &AtomicBool) {
    let deadline = Instant::now() + delay;
    while !cancellation.load(Ordering::Acquire) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{send_pointer, with_ocr, RunEventKind, RunRegistry, StartError, StopError};
    use crate::connections::{ConnectionError, Point, TargetSession};
    use crate::global_config::GlobalConfig;
    use crate::profiles::TaskProfile;
    use crate::tasks::TaskDefinition;

    struct FakeSession {
        available: bool,
    }

    impl TargetSession for FakeSession {
        fn pointer(&mut self, _: &[Point]) -> Result<(), ConnectionError> {
            self.check_available()
        }

        fn screenshot(&mut self) -> Result<crate::connections::PreviewImage, ConnectionError> {
            std::thread::sleep(std::time::Duration::from_millis(100));
            Err(ConnectionError::new("fixture has no frame"))
        }

        fn check_available(&self) -> Result<(), ConnectionError> {
            if self.available {
                Ok(())
            } else {
                Err(ConnectionError {
                    message: "target offline".into(),
                })
            }
        }
    }

    #[test]
    fn pointer_steps_report_coordinates_and_preserve_operation_context() {
        let mut session = FakeSession { available: true };
        let start = Point { x: 10, y: 20 };
        let end = Point { x: 30, y: 45 };
        assert_eq!(
            send_pointer(&mut session, &[start], None).unwrap(),
            "点击 (10, 20)"
        );
        assert_eq!(
            send_pointer(&mut session, &[start], Some("选择契灵")).unwrap(),
            "选择契灵 · 点击 (10, 20)"
        );
        assert_eq!(
            send_pointer(&mut session, &[start, end], None).unwrap(),
            "拖动 (10, 20) → (30, 45)"
        );
        session.available = false;
        assert_eq!(
            send_pointer(&mut session, &[start], None).unwrap_err(),
            "点击 (10, 20)失败：target offline"
        );
    }

    fn profile(id: u64) -> TaskProfile {
        TaskProfile {
            id,
            name: format!("Profile {id}"),
            task_id: "soul_run".into(),
            repeat_count: 10,
            target: None,
            sougenbi_stage: Default::default(),
            orochi: Default::default(),
            instances: Default::default(),
            scheduled_runs: Vec::new(),
            schedule: Default::default(),
        }
    }

    fn task() -> TaskDefinition {
        TaskDefinition {
            id: "soul_run".into(),
            name: "Soul run".into(),

            description: String::new(),
        }
    }

    fn session(available: bool) -> Box<dyn TargetSession> {
        Box::new(FakeSession { available })
    }

    fn wait_for_profile(registry: &mut RunRegistry, id: u64) -> Vec<super::RunEvent> {
        let mut events = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while registry.is_running(id) && std::time::Instant::now() < deadline {
            events.extend(
                registry
                    .poll()
                    .into_iter()
                    .filter(|event| event.profile_id == id),
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        events
    }

    #[test]
    fn different_profiles_can_run_and_duplicate_start_is_rejected() {
        let mut registry = RunRegistry::default();
        registry
            .start(profile(1), task(), session(true), GlobalConfig::default())
            .unwrap();
        let shared_ocr = registry.ocr.clone();
        registry
            .start(profile(2), task(), session(true), GlobalConfig::default())
            .unwrap();

        assert!(shared_ocr.ptr_eq(&registry.ocr));
        assert!(registry
            .ocr
            .upgrade()
            .unwrap()
            .try_lock()
            .unwrap()
            .is_none());
        assert!(registry.is_running(1));
        assert!(registry.is_running(2));
        assert_eq!(
            registry.start(profile(1), task(), session(true), GlobalConfig::default()),
            Err(StartError::AlreadyRunning)
        );
    }

    #[test]
    fn stopping_one_profile_does_not_stop_another() {
        let mut registry = RunRegistry::default();
        registry
            .start(profile(1), task(), session(true), GlobalConfig::default())
            .unwrap();
        registry
            .start(profile(2), task(), session(true), GlobalConfig::default())
            .unwrap();

        registry.stop(1).unwrap();
        assert_eq!(registry.stop(999), Err(StopError::NotRunning));
        let events = wait_for_profile(&mut registry, 1);

        assert!(events.iter().any(|event| {
            event.profile_id == 1 && event.kind == RunEventKind::Finished("任务已停止".into())
        }));
        assert!(!registry.is_running(1));
        assert!(registry.is_running(2));
    }

    #[test]
    fn target_loss_fails_only_the_affected_profile() {
        let mut registry = RunRegistry::default();
        registry
            .start(profile(1), task(), session(true), GlobalConfig::default())
            .unwrap();
        registry
            .start(profile(2), task(), session(true), GlobalConfig::default())
            .unwrap();

        registry.target_lost(1, "window closed".into());
        let events = wait_for_profile(&mut registry, 1);

        assert!(events.iter().any(|event| {
            event.profile_id == 1 && event.kind == RunEventKind::Failed("window closed".into())
        }));
        assert!(!registry.is_running(1));
        assert_ne!(registry.stop(2), Err(StopError::NotRunning));
    }

    #[test]
    fn unavailable_target_produces_a_failed_event() {
        let mut registry = RunRegistry::default();
        registry
            .start(profile(1), task(), session(false), GlobalConfig::default())
            .unwrap();
        let events = wait_for_profile(&mut registry, 1);
        assert!(events.iter().any(|event| {
            event.profile_id == 1
                && matches!(&event.kind, RunEventKind::Failed(message) if message.starts_with("target offline"))
        }));
        assert!(!registry.is_running(1));
        assert!(registry.ocr.upgrade().is_none());
    }

    #[test]
    fn cancelled_ocr_request_can_leave_while_another_task_holds_the_session() {
        let shared = std::sync::Mutex::new(None);
        let cancellation = AtomicBool::new(false);
        let session = shared.lock().unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                with_ocr::<()>(&shared, &cancellation, |_| panic!("request was cancelled"))
            });
            cancellation.store(true, Ordering::Release);
            let result = waiting.join().unwrap();
            assert!(matches!(result, Err(error) if error.contains("取消")));
        });
        assert!(session.is_none());
    }

    #[test]
    fn cancellation_token_is_atomic() {
        let token = AtomicBool::new(false);
        token.store(true, Ordering::Release);
        assert!(token.load(Ordering::Acquire));
    }
}
