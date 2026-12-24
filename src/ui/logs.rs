use eframe::egui::{self, RichText};

use super::theme;

pub fn show(ui: &mut egui::Ui, lines: &[String], status: &str, running: bool) {
    let (dot, fill) = if running {
        (theme::SUCCESS, theme::SUCCESS_TINT)
    } else {
        (theme::MUTED, theme::SIDEBAR)
    };
    theme::tile(fill, 11.0).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 19.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 3.5, dot);
            ui.label(RichText::new(status).strong());
        });
    });

    if lines.is_empty() {
        ui.add_space(22.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("暂无运行日志").color(theme::MUTED));
        });
    } else {
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                for (index, line) in lines.iter().enumerate() {
                    egui::Frame::none()
                        .fill(if index % 2 == 0 {
                            theme::SIDEBAR
                        } else {
                            theme::SURFACE
                        })
                        .rounding(8.0)
                        .inner_margin(egui::Margin::symmetric(9.0, 7.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(line);
                        });
                }
            });
    }
}
