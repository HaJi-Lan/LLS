use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{env, fs};

use eframe::egui;

use crate::connections::desktop::DesktopWindowBackend;
use crate::connections::manager::{BindingError, ConnectionManager};
use crate::connections::mumu::MumuAdbBackend;
use crate::connections::preview::PreviewStream;
use crate::connections::{discover_all, TargetCandidate, TargetDiscovery, TargetId};
use crate::logs::{Level, TaskLogs};
use crate::profiles::ProfileStore;
use crate::{runtime, tasks, ui};

pub struct LlsApp {
    icon: egui::TextureHandle,
    show_global_config: bool,
    global_config: crate::global_config::GlobalConfig,
    detail_tab: ui::shell::DetailTab,
    task_catalog: Vec<tasks::TaskDefinition>,
    profiles: ProfileStore,
    selected_profile_id: u64,
    connections: ConnectionManager,
    discovery_backends: Vec<Arc<dyn TargetDiscovery>>,
    discovery_receiver: Option<Receiver<crate::connections::DiscoveryReport>>,
    runtime: runtime::RunRegistry,
    status_by_profile: HashMap<u64, String>,
    logs: TaskLogs,
    log_panel: ui::logs::Panel,
    previews: HashMap<TargetId, egui::TextureHandle>,
    preview_streams: HashMap<TargetId, PreviewStream>,
    message: Option<String>,
    next_discovery: Instant,
    #[cfg(windows)]
    updater: ui::update::Panel,
}

impl LlsApp {
    pub fn new(context: &eframe::CreationContext<'_>, icon: &egui::IconData) -> Self {
        let icon = context.egui_ctx.load_texture(
            "lls-app-icon",
            egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            egui::TextureOptions::LINEAR,
        );
        install_chinese_font(&context.egui_ctx);
        ui::theme::install(&context.egui_ctx);

        let catalog = tasks::catalog();
        let mut profiles = ProfileStore::open_default().unwrap_or_default();
        if profiles.profiles().is_empty() {
            profiles.create("配置 1".into(), "soul_run".into(), 10);
            let _ = profiles.save_default();
        }
        let selected_profile_id = profiles.profiles()[0].id;
        let discovery_backends: Vec<Arc<dyn TargetDiscovery>> =
            vec![Arc::new(MumuAdbBackend), Arc::new(DesktopWindowBackend)];
        let discovery_workers = discovery_backends.clone();
        let (sender, discovery_receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(discover_all(&discovery_workers));
        });

        Self {
            icon,
            show_global_config: false,
            global_config: crate::global_config::GlobalConfig::load_default(),
            detail_tab: ui::shell::DetailTab::Logs,
            task_catalog: catalog,
            profiles,
            selected_profile_id,
            connections: ConnectionManager::new(vec![
                Box::new(MumuAdbBackend),
                Box::new(DesktopWindowBackend),
            ]),
            discovery_backends,
            discovery_receiver: Some(discovery_receiver),
            runtime: runtime::RunRegistry::default(),
            status_by_profile: HashMap::new(),
            logs: TaskLogs::new(),
            log_panel: ui::logs::Panel::default(),
            previews: HashMap::new(),
            preview_streams: HashMap::new(),
            message: None,
            next_discovery: Instant::now() + Duration::from_secs(2),
            #[cfg(windows)]
            updater: ui::update::Panel::default(),
        }
    }

    fn request_discovery(&mut self) {
        if self.discovery_receiver.is_some() {
            return;
        }
        let backends = self.discovery_backends.clone();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(discover_all(&backends));
        });
        self.discovery_receiver = Some(receiver);
    }

    fn poll_discovery(&mut self) {
        if Instant::now() >= self.next_discovery {
            self.request_discovery();
            self.next_discovery = Instant::now() + Duration::from_secs(2);
        }
        let Some(receiver) = &self.discovery_receiver else {
            return;
        };
        let Ok(report) = receiver.try_recv() else {
            return;
        };
        self.discovery_receiver = None;
        let summary = self.connections.refresh(&mut self.profiles, report);
        for (profile_id, _) in &summary.released {
            self.runtime
                .target_lost(*profile_id, "绑定目标已离线或窗口已关闭，请重新绑定".into());
        }
        for error in summary.errors {
            self.message = Some(error.message);
        }
        self.profiles_changed();
    }

    fn update_previews(&mut self, context: &egui::Context, candidates: &[TargetCandidate]) {
        self.preview_streams.retain(|id, stream| {
            candidates
                .iter()
                .any(|candidate| &candidate.id == id && candidate.preview == Some(stream.window))
        });
        self.previews
            .retain(|id, _| self.preview_streams.contains_key(id));

        for candidate in candidates {
            if let Some(window) = candidate.preview {
                self.preview_streams
                    .entry(candidate.id.clone())
                    .or_insert_with(|| PreviewStream::start(window, context.clone()));
            }
        }
        for (id, stream) in &self.preview_streams {
            let Some(frame) = stream.take_frame() else {
                continue;
            };
            let image =
                egui::ColorImage::from_rgba_unmultiplied([frame.width, frame.height], &frame.rgba);
            let options = egui::TextureOptions::LINEAR;
            match self.previews.get_mut(id) {
                Some(texture) => texture.set(image, options),
                None => {
                    let texture =
                        context.load_texture(format!("target-preview-{id:?}"), image, options);
                    self.previews.insert(id.clone(), texture);
                }
            }
        }
    }

    fn profiles_changed(&mut self) {
        if let Err(error) = self.profiles.save_default() {
            self.message = Some(error.to_string());
        }
    }

    fn apply_connection_action(&mut self, action: ui::connections::ConnectionAction) {
        match action {
            ui::connections::ConnectionAction::None => {}
            ui::connections::ConnectionAction::Refresh => self.request_discovery(),
            ui::connections::ConnectionAction::Bind {
                profile_id,
                target_id,
            } => match self
                .connections
                .bind(&mut self.profiles, profile_id, &target_id)
            {
                Ok(()) => {
                    self.message = None;
                    self.profiles_changed();
                }
                Err(error) => self.message = Some(binding_error_text(error)),
            },
            ui::connections::ConnectionAction::Unbind { profile_id } => {
                if self
                    .connections
                    .unbind(&mut self.profiles, profile_id)
                    .is_ok()
                {
                    self.profiles_changed();
                }
            }
        }
    }

    fn apply_profile_action(&mut self, action: ui::tasks::ProfileAction) {
        match action {
            ui::tasks::ProfileAction::None => {}
            ui::tasks::ProfileAction::Create => {
                let source = self
                    .profiles
                    .profiles()
                    .iter()
                    .find(|profile| profile.id == self.selected_profile_id)
                    .filter(|profile| {
                        self.task_catalog
                            .iter()
                            .any(|task| task.id == profile.task_id)
                    });
                let has_source = source.is_some();
                let (task_id, repeat_count, sougenbi_stage, orochi, instances, schedule) = source
                    .map(|profile| {
                        (
                            profile.task_id.clone(),
                            profile.repeat_count,
                            profile.sougenbi_stage,
                            profile.orochi.clone(),
                            profile.instances.clone(),
                            profile.schedule.clone(),
                        )
                    })
                    .unwrap_or_else(|| {
                        (
                            "soul_run".into(),
                            10,
                            Default::default(),
                            Default::default(),
                            Default::default(),
                            Default::default(),
                        )
                    });
                let id = self.profiles.create(
                    format!("配置 {}", self.profiles.profiles().len() + 1),
                    task_id,
                    repeat_count,
                );
                if let Some(profile) = self.profiles.get_mut(id) {
                    profile.sougenbi_stage = sougenbi_stage;
                    profile.orochi = orochi;
                    profile.schedule = schedule;
                    if has_source {
                        profile.instances = instances;
                    }
                }
                self.selected_profile_id = id;
                self.profiles_changed();
            }
            ui::tasks::ProfileAction::Select(id) => self.selected_profile_id = id,
            ui::tasks::ProfileAction::Rename(id, name) => {
                if !self.runtime.is_running(id) {
                    match self.profiles.rename(id, name) {
                        Ok(()) => self.profiles_changed(),
                        Err(error) => self.message = Some(error.to_string()),
                    }
                }
            }
            ui::tasks::ProfileAction::Delete(id) => {
                if !self.runtime.is_running(id) {
                    let _ = self.connections.unbind(&mut self.profiles, id);
                    self.profiles.remove(id);
                    if let Some(profile) = self.profiles.profiles().first() {
                        self.selected_profile_id = profile.id;
                    } else {
                        self.selected_profile_id =
                            self.profiles.create("配置 1".into(), "soul_run".into(), 10);
                    }
                    self.profiles_changed();
                }
            }
            ui::tasks::ProfileAction::Update {
                profile_id,
                task_id,
                repeat_count,
                sougenbi_stage,
                orochi,
                instances,
                schedule,
            } => {
                if let Some(profile) = self.profiles.get_mut(profile_id) {
                    if profile.task_id != task_id || !schedule.enabled {
                        profile.scheduled_runs.clear();
                    }
                    profile.task_id = task_id;
                    profile.repeat_count = repeat_count;
                    profile.sougenbi_stage = sougenbi_stage;
                    profile.orochi = *orochi;
                    profile.instances = *instances;
                    profile.schedule = schedule;
                    self.profiles_changed();
                }
            }
            ui::tasks::ProfileAction::Start(profile_id) => self.start_profile(profile_id),
            ui::tasks::ProfileAction::Stop(profile_id) => {
                let _ = self.runtime.stop(profile_id);
            }
            ui::tasks::ProfileAction::CancelSchedule(profile_id, task_id) => {
                if self.profiles.remove_scheduled_run(profile_id, &task_id) {
                    self.profiles_changed();
                    self.record_log(profile_id, Level::Info, format!("已取消计划任务 {task_id}"));
                }
            }
        }
    }

    fn start_profile(&mut self, profile_id: u64) {
        self.start_profile_task(profile_id, None);
    }

    fn start_profile_task(&mut self, profile_id: u64, task_override: Option<&str>) -> bool {
        let Some(profile) = self
            .profiles
            .profiles()
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned()
        else {
            return false;
        };
        let mut profile = profile;
        if let Some(task_id) = task_override {
            profile.task_id = task_id.to_owned();
        }
        let Some(target_id) = self
            .connections
            .bound_target(&self.profiles, profile_id)
            .cloned()
        else {
            self.report_start_error(profile_id, "请先为任务配置绑定目标".into());
            return false;
        };
        if let Err(message) = profile.instances.validate(&profile.task_id) {
            self.report_start_error(profile_id, message.into());
            return false;
        }
        if profile.task_id == "soul_run" {
            if let Err(message) = profile.orochi.validate() {
                self.report_start_error(profile_id, message.into());
                return false;
            }
        }
        let Some(task) = self
            .task_catalog
            .iter()
            .find(|task| task.id == profile.task_id)
            .cloned()
        else {
            self.report_start_error(profile_id, "所选任务不可用".into());
            return false;
        };
        let session = match self.connections.connect(&target_id) {
            Ok(session) => session,
            Err(error) => {
                self.report_start_error(profile_id, error.message);
                return false;
            }
        };
        let config = self.global_config.clone();
        match self.runtime.start(profile, task, session, config) {
            Ok(()) => {
                self.status_by_profile.insert(profile_id, "准备任务".into());
                self.record_log(profile_id, Level::Info, "任务已启动".into());
                self.message = None;
                true
            }
            Err(error) => {
                self.report_start_error(profile_id, format!("无法启动任务：{error:?}"));
                false
            }
        }
    }

    fn report_start_error(&mut self, profile_id: u64, message: String) {
        self.message = Some(message.clone());
        self.status_by_profile.insert(profile_id, message.clone());
        self.record_log(profile_id, Level::Error, message);
    }

    fn record_log(&mut self, profile_id: u64, level: Level, message: String) {
        let Some(profile) = self
            .profiles
            .profiles()
            .iter()
            .find(|profile| profile.id == profile_id)
        else {
            return;
        };
        let task = self
            .task_catalog
            .iter()
            .find(|task| task.id == profile.task_id)
            .map_or(profile.task_id.as_str(), |task| task.name.as_str());
        self.logs
            .record(profile_id, &profile.name, task, level, message);
    }

    fn poll_runtime(&mut self) {
        for event in self.runtime.poll() {
            self.schedule_after_terminal_event(&event);
            self.record_event(event);
        }
        self.start_due_runs();
    }

    fn schedule_after_terminal_event(&mut self, event: &runtime::RunEvent) {
        let (interval_minutes, task_id) = match &event.kind {
            runtime::RunEventKind::Finished(message) if message != "任务已停止" => {
                let Some(profile) = self
                    .profiles
                    .profiles()
                    .iter()
                    .find(|profile| profile.id == event.profile_id)
                else {
                    return;
                };
                if !profile.schedule.enabled {
                    return;
                }
                (
                    profile.schedule.success_interval_minutes,
                    profile.task_id.clone(),
                )
            }
            runtime::RunEventKind::Failed(_) => {
                let Some(profile) = self
                    .profiles
                    .profiles()
                    .iter()
                    .find(|profile| profile.id == event.profile_id)
                else {
                    return;
                };
                if !profile.schedule.enabled {
                    return;
                }
                (
                    profile.schedule.failure_interval_minutes,
                    profile.task_id.clone(),
                )
            }
            _ => return,
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let run_at = now.saturating_add(u64::from(interval_minutes) * 60);
        self.profiles
            .schedule(event.profile_id, task_id.clone(), run_at);
        self.profiles_changed();
        self.record_log(
            event.profile_id,
            Level::Info,
            format!("已安排 {task_id} 在 {interval_minutes} 分钟后运行"),
        );
    }

    fn start_due_runs(&mut self) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        for (profile_id, scheduled) in self.profiles.due_runs(now) {
            if self.runtime.is_running(profile_id) {
                continue;
            }
            let is_bound = self
                .profiles
                .profiles()
                .iter()
                .find(|profile| profile.id == profile_id)
                .and_then(|profile| profile.target.as_ref())
                .is_some_and(|target| {
                    self.connections
                        .candidates()
                        .iter()
                        .any(|candidate| &candidate.id == target)
                });
            if !is_bound {
                continue;
            }
            if self.start_profile_task(profile_id, Some(&scheduled.task_id)) {
                self.profiles
                    .remove_scheduled_run(profile_id, &scheduled.task_id);
                self.profiles_changed();
            } else {
                let retry_at = now.saturating_add(60);
                self.profiles
                    .schedule(profile_id, scheduled.task_id, retry_at);
                self.profiles_changed();
            }
        }
    }

    fn record_event(&mut self, event: runtime::RunEvent) {
        let (level, message) = match event.kind {
            runtime::RunEventKind::Status(message) => (Level::Info, message),
            runtime::RunEventKind::Warning(message) => (Level::Warning, message),
            runtime::RunEventKind::Finished(message) => (Level::Finished, message),
            runtime::RunEventKind::Failed(message) => (Level::Error, message),
        };
        self.status_by_profile
            .insert(event.profile_id, message.clone());
        self.record_log(event.profile_id, level, message);
    }

    fn selected_running(&self) -> bool {
        self.runtime.is_running(self.selected_profile_id)
    }
}

fn binding_error_text(error: BindingError) -> String {
    match error {
        BindingError::ProfileNotFound => "任务配置不存在".into(),
        BindingError::CandidateNotFound => "目标已离线，请重新扫描".into(),
        BindingError::TargetAlreadyBound { profile_id } => {
            format!("目标已由配置 {profile_id} 绑定")
        }
        BindingError::TargetPreparationFailed(error) => error.message,
    }
}

fn install_chinese_font(context: &egui::Context) {
    let windows_directory = env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
    let font_directory = std::path::PathBuf::from(windows_directory).join("Fonts");
    let candidates = ["DENG.TTF", "msyh.ttc", "simhei.ttf", "simsun.ttc"];

    let mut definitions = egui::FontDefinitions::default();
    let font_name = "windows-cjk".to_owned();
    if let Some(bytes) = candidates
        .iter()
        .find_map(|name| fs::read(font_directory.join(name)).ok())
    {
        definitions
            .font_data
            .insert(font_name.clone(), egui::FontData::from_owned(bytes));
        definitions
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, font_name.clone());
        definitions
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push(font_name);
    }
    let mut headings = definitions.families[&egui::FontFamily::Proportional].clone();
    if let Ok(bytes) = fs::read(font_directory.join("DENGB.TTF")) {
        let heading = "windows-cjk-heading".to_owned();
        definitions
            .font_data
            .insert(heading.clone(), egui::FontData::from_owned(bytes));
        headings.insert(0, heading);
    }
    definitions
        .families
        .insert(egui::FontFamily::Name("lls-heading".into()), headings);
    context.set_fonts(definitions);
}

impl eframe::App for LlsApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        for event in self.runtime.shutdown() {
            self.record_event(event);
        }
    }

    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_discovery();
        self.poll_runtime();
        context.request_repaint_after(Duration::from_millis(250));

        let candidates = self.connections.candidates();
        if !self.show_global_config && self.detail_tab == ui::shell::DetailTab::Binding {
            self.update_previews(context, &candidates);
        } else {
            self.preview_streams.clear();
            self.previews.clear();
        }
        let profiles = self.profiles.profiles();
        let profile = profiles
            .iter()
            .find(|profile| profile.id == self.selected_profile_id)
            .expect("the application always keeps one task profile selected");
        let running = self.selected_running();
        let current_task = self
            .task_catalog
            .iter()
            .find(|task| task.id == profile.task_id);
        let mut profile_action = ui::shell::header(
            context,
            &self.icon,
            profiles,
            profile,
            running,
            current_task.is_some(),
            &mut self.show_global_config,
        );

        if self.show_global_config {
            #[cfg(windows)]
            let running_any = profiles
                .iter()
                .any(|profile| self.runtime.is_running(profile.id));
            #[cfg(windows)]
            let mut restart = false;
            let changed = egui::CentralPanel::default()
                .frame(ui::theme::canvas(egui::Margin::same(18.0)))
                .show(context, |ui| {
                    ui::global_config::show(ui, &mut self.global_config, |_ui, _mirror| {
                        #[cfg(windows)]
                        {
                            let (should_restart, changed) =
                                self.updater.show(_ui, running_any, _mirror);
                            restart = should_restart;
                            changed
                        }
                        #[cfg(not(windows))]
                        false
                    })
                })
                .inner;
            if changed {
                if let Err(error) = self.global_config.save_default() {
                    self.message = Some(format!("全局配置保存失败：{error}"));
                } else {
                    self.message = None;
                }
            }
            #[cfg(windows)]
            if restart {
                context.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            self.apply_profile_action(profile_action);
            return;
        }

        let selected_status = self
            .status_by_profile
            .get(&self.selected_profile_id)
            .map(String::as_str)
            .unwrap_or("就绪");
        let bound_target_name = profile
            .target
            .as_ref()
            .and_then(|target| candidates.iter().find(|candidate| &candidate.id == target))
            .map(|candidate| candidate.title.as_str())
            .unwrap_or(if profile.target.is_some() {
                "等待确认设备状态"
            } else {
                "未绑定设备"
            });

        let mut connection_action = ui::connections::ConnectionAction::None;
        egui::SidePanel::right("configuration-details")
            .exact_width((context.screen_rect().width() * 0.30).clamp(284.0, 348.0))
            .resizable(false)
            .show_separator_line(false)
            .frame(ui::theme::canvas(egui::Margin {
                left: 0.0,
                right: 16.0,
                top: 16.0,
                bottom: 16.0,
            }))
            .show(context, |ui| {
                ui::theme::card(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    ui::shell::detail_tabs(ui, &mut self.detail_tab);
                    match self.detail_tab {
                        ui::shell::DetailTab::Logs => {
                            self.log_panel.show(
                                ui,
                                &self.logs,
                                profile.id,
                                selected_status,
                                running,
                            );
                        }
                        ui::shell::DetailTab::Binding => {
                            connection_action = ui::connections::show(
                                ui,
                                &candidates,
                                profiles,
                                self.selected_profile_id,
                                running,
                                &self.previews,
                                self.message.as_deref(),
                            );
                        }
                    }
                });
            });

        if let Some(task_id) = ui::shell::task_list(context, &self.task_catalog, profile, running) {
            profile_action = ui::tasks::ProfileAction::Update {
                profile_id: profile.id,
                task_id,
                repeat_count: profile.repeat_count,
                sougenbi_stage: profile.sougenbi_stage,
                orochi: Box::new(profile.orochi.clone()),
                instances: Box::new(profile.instances.clone()),
                schedule: profile.schedule.clone(),
            };
        }

        let settings_action = egui::CentralPanel::default()
            .frame(ui::theme::canvas(egui::Margin::same(16.0)))
            .show(context, |ui| {
                egui::ScrollArea::vertical()
                    .show(ui, |ui| {
                        ui::tasks::settings(
                            ui,
                            current_task,
                            profile,
                            running,
                            bound_target_name,
                            &mut self.detail_tab,
                        )
                    })
                    .inner
            })
            .inner;
        if profile_action == ui::tasks::ProfileAction::None {
            profile_action = settings_action;
        }
        self.apply_connection_action(connection_action);
        self.apply_profile_action(profile_action);
    }
}
