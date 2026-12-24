use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use eframe::egui;

use super::theme;
use crate::update::{self, Update};

#[derive(Default)]
pub struct Panel {
    status: String,
    available: Option<Update>,
    pending: Option<Receiver<Result<Outcome, String>>>,
    ready: Option<tempfile::TempDir>,
}

enum Outcome {
    Checked(Option<Update>),
    Downloaded(tempfile::TempDir),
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

    pub fn show(&mut self, ui: &mut egui::Ui, running: bool) -> bool {
        if let Some(receiver) = &self.pending {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("更新后台任务已中断".into())),
            };
            if let Some(result) = result {
                self.pending = None;
                self.status = match result {
                    Ok(Outcome::Checked(Some(update))) => {
                        let status = format!(
                            "发现新版 {}，更新包 {:.1} MB。",
                            update.version,
                            update.size_mb()
                        );
                        self.available = Some(update);
                        status
                    }
                    Ok(Outcome::Checked(None)) => "当前已经是最新正式版本。".into(),
                    Ok(Outcome::Downloaded(stage)) => {
                        self.ready = Some(stage);
                        "更新包已下载并校验。".into()
                    }
                    Err(error) => error,
                };
            }
        }
        let mut restart = false;
        theme::section(ui, "软件更新", true, |ui| {
            ui.label(format!("当前版本 v{}", update::VERSION));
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
                    self.start("正在检查 GitHub Release…", || {
                        update::check().map(Outcome::Checked)
                    });
                } else if self.available.is_some() && ui.button("下载更新").clicked() {
                    let update = self.available.take().expect("update is available");
                    self.start("正在下载、校验并解压更新包…", move || {
                        update::download(&update).map(Outcome::Downloaded)
                    });
                }
            });
        });
        restart
    }
}
