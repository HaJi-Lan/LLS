use eframe::egui::{self, RichText};

use super::theme;
use crate::logs::{Level, TaskLogs};

#[derive(Default)]
pub struct Panel {
    errors_only: bool,
    open_error: Option<String>,
}

impl Panel {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        logs: &TaskLogs,
        profile_id: u64,
        status: &str,
        running: bool,
    ) {
        let entries = logs.entries(profile_id);
        let latest = entries.clone().next_back();
        let status_level = latest.map_or(Level::Info, |entry| entry.level);
        let (dot, fill) = match status_level {
            Level::Error | Level::Warning => colors(status_level),
            _ if running => (theme::SUCCESS, theme::SUCCESS_TINT),
            _ => (theme::MUTED, theme::SIDEBAR),
        };
        theme::tile(fill, 11.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 19.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.5, dot);
                ui.add(egui::Label::new(RichText::new(status).strong()).truncate())
                    .on_hover_text(status);
            });
        });

        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(!self.errors_only, "全部").clicked() {
                self.errors_only = false;
            }
            if ui.selectable_label(self.errors_only, "仅错误").clicked() {
                self.errors_only = true;
            }
            let location = logs.directory().map(|path| path.display().to_string());
            if ui
                .add_enabled(location.is_some(), egui::Button::new("打开日志目录"))
                .on_hover_text(location.unwrap_or_default())
                .clicked()
            {
                self.open_error = logs.open_directory().err().map(|error| error.to_string());
            }
        });
        for (label, error) in [
            ("日志保存失败", &logs.save_error),
            ("无法打开日志目录", &self.open_error),
        ] {
            if let Some(error) = error {
                let message = format!("{label}：{error}");
                ui.add(egui::Label::new(RichText::new(&message).color(theme::ERROR)).truncate())
                    .on_hover_text(message);
            }
        }

        let entries = entries.filter(|entry| !self.errors_only || entry.level == Level::Error);
        if entries.clone().next().is_none() {
            ui.add_space(18.0);
            ui.vertical_centered(|ui| {
                ui.weak(if self.errors_only {
                    "本次会话暂无错误"
                } else {
                    "本次会话暂无运行日志"
                });
            });
            return;
        }

        // Keep long messages and scroll state from resizing the enclosing side panel.
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        let mut viewport = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        viewport.set_clip_rect(rect.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt(("task-log", profile_id, self.errors_only))
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(&mut viewport, |ui| {
                for entry in entries {
                    let (accent, fill) = colors(entry.level);
                    theme::tile(fill, 9.0).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&entry.time).monospace().small().weak());
                            ui.label(
                                RichText::new(entry.level.label())
                                    .small()
                                    .strong()
                                    .color(accent),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(&entry.task).small().weak())
                                    .truncate(),
                            )
                            .on_hover_text(&entry.task);
                        });
                        let mut message = egui::text::LayoutJob::simple(
                            entry.message.clone(),
                            egui::TextStyle::Body.resolve(ui.style()),
                            ui.visuals().text_color(),
                            ui.available_width(),
                        );
                        message.wrap.break_anywhere = true;
                        ui.add(egui::Label::new(message).wrap().selectable(true));
                    });
                }
            });
    }
}

fn colors(level: Level) -> (egui::Color32, egui::Color32) {
    match level {
        Level::Info => (theme::MUTED, theme::SIDEBAR),
        Level::Warning => (
            egui::Color32::from_rgb(130, 83, 20),
            egui::Color32::from_rgb(255, 247, 231),
        ),
        Level::Finished => (theme::SUCCESS, theme::SUCCESS_TINT),
        Level::Error => (theme::ERROR, egui::Color32::from_rgb(255, 240, 241)),
    }
}
