use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use eframe::egui;

use super::theme;
use crate::update::{self, DownloadSource, SourceStatus, Update};

#[derive(Default)]
pub struct Panel {
    status: String,
    available: Option<Update>,
    pending: Option<Receiver<Result<Outcome, String>>>,
    ready: Option<tempfile::TempDir>,
}

enum Outcome {
    SourceChecked(SourceStatus),
    ReleaseChecked(Option<Update>),
    Downloaded(tempfile::TempDir, DownloadSource),
}

impl Panel {
    fn start(
        &mut self,
        status: &str,
        work: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(work());
        });
        self.pending = Some(receiver);
        self.status = status.into();
    }

    pub fn show(&mut self, ui: &mut egui::Ui, running: bool, mirror: &mut String) -> (bool, bool) {
        if let Some(receiver) = &self.pending {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("更新后台任务已中断".into())),
            };
            if let Some(result) = result {
                self.pending = None;
                self.status = match result {
                    Ok(Outcome::SourceChecked(SourceStatus::Available(update)))
                    | Ok(Outcome::ReleaseChecked(Some(update))) => {
                        let status = format!(
                            "发现新版 {}，更新包 {:.1} MB。",
                            update.version,
                            update.size_mb()
                        );
                        self.available = Some(update);
                        status
                    }
                    Ok(Outcome::SourceChecked(SourceStatus::Unchanged)) => {
                        "GitHub 上的程序源码和素材与当前构建一致。".into()
                    }
                    Ok(Outcome::SourceChecked(SourceStatus::WaitingForBuild)) => {
                        "检测到源码或素材变更，更新包尚未就绪。".into()
                    }
                    Ok(Outcome::ReleaseChecked(None)) => "当前已经是最新正式版本。".into(),
                    Ok(Outcome::Downloaded(stage, source)) => {
                        self.ready = Some(stage);
                        match source {
                            DownloadSource::GitHub => "已从 GitHub 下载更新包并通过校验。",
                            DownloadSource::Mirror => "已从镜像下载更新包并通过校验。",
                            DownloadSource::GitHubFallback => {
                                "镜像下载失败或校验未通过，已从 GitHub 下载并通过校验。"
                            }
                        }
                        .into()
                    }
                    Err(error) => error,
                };
            }
        }
        let mut restart = false;
        let mut changed = false;
        theme::section(ui, "软件更新", true, |ui| {
            ui.label(format!("当前版本 v{}", update::VERSION));
            ui.label("文件加速镜像（可选）");
            changed = ui
                .add_enabled(
                    self.pending.is_none(),
                    egui::TextEdit::singleline(mirror)
                        .desired_width(360.0)
                        .hint_text("https://mirror.example.com"),
                )
                .changed();
            ui.weak("镜像用于正式版更新包。代码更新包从 GitHub Pages 下载。");
            if !self.status.is_empty() {
                ui.label(&self.status);
            }
            ui.horizontal(|ui| {
                if self.pending.is_some() {
                    ui.spinner();
                    return;
                }
                if self.ready.is_some() {
                    if ui
                        .add_enabled(!running, egui::Button::new("安装并重启"))
                        .on_disabled_hover_text("请先停止所有正在运行的任务")
                        .clicked()
                    {
                        match update::launch(self.ready.take().expect("update is ready")) {
                            Ok(()) => restart = true,
                            Err(error) => self.status = format!("启动更新助手失败：{error}"),
                        }
                    }
                    if ui.button("取消").clicked() {
                        self.ready = None;
                        self.status.clear();
                    }
                    return;
                }
                if ui.button("检查更新").clicked() {
                    self.available = None;
                    self.start("正在比较 GitHub 源码和素材…", || {
                        update::check_source().map(Outcome::SourceChecked)
                    });
                } else if ui.button("检查正式版").clicked() {
                    self.available = None;
                    self.start("正在检查 GitHub Release…", || {
                        update::check_release().map(Outcome::ReleaseChecked)
                    });
                } else if self.available.is_some() && ui.button("下载更新").clicked() {
                    let update = self.available.clone().expect("update is available");
                    let mirror = mirror.clone();
                    self.start("正在下载、校验并解压更新包…", move || {
                        update::download(&update, &mirror)
                            .map(|(stage, source)| Outcome::Downloaded(stage, source))
                    });
                }
            });
        });
        (restart, changed)
    }
}
