use std::collections::HashMap;

use eframe::egui::{self, RichText};

use crate::connections::{TargetCandidate, TargetId, TargetKind};
use crate::profiles::TaskProfile;

use super::theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionAction {
    None,
    Refresh,
    Bind {
        profile_id: u64,
        target_id: TargetId,
    },
    Unbind {
        profile_id: u64,
    },
}

pub fn show(
    ui: &mut egui::Ui,
    candidates: &[TargetCandidate],
    profiles: &[TaskProfile],
    selected_profile_id: u64,
    running: bool,
    previews: &HashMap<TargetId, egui::TextureHandle>,
    error: Option<&str>,
) -> ConnectionAction {
    let Some(profile) = profiles
        .iter()
        .find(|profile| profile.id == selected_profile_id)
    else {
        ui.label("请先创建任务配置。");
        return ConnectionAction::None;
    };

    let mut action = ConnectionAction::None;
    ui.horizontal(|ui| {
        ui.label(theme::heading("可绑定设备", 16.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("重新扫描").clicked() {
                action = ConnectionAction::Refresh;
            }
        });
    });

    if let Some(error) = error {
        ui.colored_label(theme::ERROR, error);
    }

    if let Some(target) = &profile.target {
        theme::tile(theme::SUCCESS_TINT, 10.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("已绑定").color(theme::SUCCESS).strong());
                if !running {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("解除绑定").clicked() {
                            action = ConnectionAction::Unbind {
                                profile_id: profile.id,
                            };
                        }
                    });
                }
            });
            let target_name = candidates
                .iter()
                .find(|candidate| &candidate.id == target)
                .map_or("等待确认设备状态", |candidate| {
                    candidate.title.as_str()
                });
            ui.label(target_name);
        });
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        if candidates.is_empty() {
            theme::tile(theme::SIDEBAR, 13.0).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading("未发现可用设备", 16.0));
                ui.label(
                    RichText::new("打开 MuMu 模拟器或阴阳师桌面端后会自动扫描。")
                        .color(theme::MUTED),
                );
            });
        }

        for candidate in candidates {
            let owner = profiles
                .iter()
                .find(|other| other.target.as_ref() == Some(&candidate.id));
            let owned_by_other = owner.is_some_and(|owner| owner.id != profile.id);
            let unavailable = owned_by_other || running;
            let mut bind_clicked = false;

            let bound = profile.target.as_ref() == Some(&candidate.id);
            let fill = if bound {
                theme::SUCCESS_TINT
            } else {
                theme::SIDEBAR
            };
            theme::tile(fill, 11.0).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let kind = match candidate.kind {
                    TargetKind::MumuAdb => "MuMu 模拟器",
                    TargetKind::DesktopWindow => "阴阳师桌面端",
                };
                ui.label(theme::heading(&candidate.title, 16.0));
                ui.label(RichText::new(kind).size(12.0).color(theme::MUTED));
                if let Some(texture) = previews.get(&candidate.id) {
                    let source = texture.size_vec2();
                    let scale = (ui.available_width() / source.x).min(138.0 / source.y);
                    ui.add(egui::Image::new((texture.id(), source * scale)).rounding(8.0));
                    ui.weak("窗口缩略预览 · 任务识别 1280×720");
                }
                if let Some(owner) = owner.filter(|_| owned_by_other) {
                    ui.label(
                        RichText::new(format!("已由「{}」占用", owner.name)).color(theme::MUTED),
                    );
                } else if bound {
                    ui.label(RichText::new("当前配置已绑定").color(theme::SUCCESS));
                } else if ui
                    .add_enabled(!unavailable, egui::Button::new("绑定到当前配置"))
                    .clicked()
                {
                    bind_clicked = true;
                }
            });

            if bind_clicked {
                action = ConnectionAction::Bind {
                    profile_id: profile.id,
                    target_id: candidate.id.clone(),
                };
            }
        }
    });
    action
}
