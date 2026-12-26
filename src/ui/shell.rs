use eframe::egui::{self, RichText};

use crate::profiles::TaskProfile;
use crate::tasks::TaskDefinition;

use super::{tasks::ProfileAction, theme};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DetailTab {
    #[default]
    Logs,
    Binding,
}

pub fn header(
    context: &egui::Context,
    icon: &egui::TextureHandle,
    profiles: &[TaskProfile],
    profile: &TaskProfile,
    running: bool,
    task_available: bool,
    show_global_config: &mut bool,
) -> ProfileAction {
    let mut action = ProfileAction::None;
    let rename_id = egui::Id::new("rename-task-profile");
    egui::TopBottomPanel::top("workspace-header")
        .frame(
            egui::Frame::none()
                .fill(theme::SURFACE)
                .inner_margin(egui::Margin::symmetric(18.0, 12.0)),
        )
        .show_separator_line(true)
        .show(context, |ui| {
            ui.horizontal(|ui| {
                ui.image((icon.id(), egui::vec2(32.0, 32.0)));
                ui.label(theme::heading("LLS", 22.0));
                ui.add_space(10.0);

                if theme::tab(ui, "任务面板", !*show_global_config, 74.0).clicked() {
                    *show_global_config = false;
                }
                if theme::tab(ui, "全局配置", *show_global_config, 74.0).clicked() {
                    *show_global_config = !*show_global_config;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if running {
                        if ui.add(theme::primary("停止", theme::ERROR)).clicked() {
                            action = ProfileAction::Stop(profile.id);
                        }
                    } else if ui
                        .add_enabled(
                            task_available && profile.target.is_some(),
                            theme::primary("启动", theme::ACCENT),
                        )
                        .on_disabled_hover_text(if task_available {
                            "请先在「窗口绑定」中选择设备"
                        } else {
                            "请先从左侧选择任务"
                        })
                        .clicked()
                    {
                        action = ProfileAction::Start(profile.id);
                    }

                    ui.add_space(4.0);
                    ui.menu_button("管理", |ui| {
                        ui.set_min_width(148.0);
                        if theme::option(ui, false, "新建配置").clicked() {
                            action = ProfileAction::Create;
                            ui.close_menu();
                        }
                        ui.add_enabled_ui(!running, |ui| {
                            if theme::option(ui, false, "重命名当前配置").clicked() {
                                context.data_mut(|data| {
                                    data.insert_temp(rename_id, (profile.id, profile.name.clone()))
                                });
                                ui.memory_mut(|memory| {
                                    memory.request_focus(rename_id.with("name"))
                                });
                                ui.close_menu();
                            }
                            if theme::option(ui, false, "删除当前配置").clicked() {
                                action = ProfileAction::Delete(profile.id);
                                ui.close_menu();
                            }
                        });
                    })
                    .response
                    .on_hover_text("新建、重命名或删除配置");

                    theme::combo(ui, "task-profile", 156.0)
                        .selected_text(&profile.name)
                        .show_ui(ui, |ui| {
                            for candidate in profiles {
                                if theme::option(ui, candidate.id == profile.id, &candidate.name)
                                    .on_hover_text(&candidate.name)
                                    .clicked()
                                {
                                    action = ProfileAction::Select(candidate.id);
                                }
                            }
                        })
                        .response
                        .on_hover_text(&profile.name);
                    ui.label(RichText::new("配置").color(theme::MUTED));
                });
            });
        });
    let draft = context.data_mut(|data| data.remove_temp::<(u64, String)>(rename_id));
    if let Some((profile_id, mut name)) =
        draft.filter(|(id, _)| *id == profile.id && !running && action == ProfileAction::None)
    {
        let mut keep_editing = true;
        egui::Window::new("重命名配置")
            .id(rename_id)
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-18.0, 66.0))
            .collapsible(false)
            .resizable(false)
            .show(context, |ui| {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .id(rename_id.with("name"))
                        .hint_text("配置名称")
                        .desired_width(212.0),
                );
                let enter =
                    response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    let valid = !name.trim().is_empty();
                    let save = ui.add_enabled(valid, egui::Button::new("保存")).clicked();
                    if save || (valid && enter) {
                        action = ProfileAction::Rename(profile_id, name.trim().to_owned());
                        keep_editing = false;
                    }
                    if ui.button("取消").clicked()
                        || ui.input(|input| input.key_pressed(egui::Key::Escape))
                    {
                        keep_editing = false;
                    }
                });
            });
        if keep_editing {
            context.data_mut(|data| data.insert_temp(rename_id, (profile_id, name)));
        }
    }
    action
}

pub fn task_list(
    context: &egui::Context,
    catalog: &[TaskDefinition],
    profile: &TaskProfile,
    running: bool,
) -> Option<String> {
    let mut selected = None;
    egui::SidePanel::left("task-list")
        .exact_width(180.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(theme::canvas(egui::Margin {
            left: 16.0,
            right: 0.0,
            top: 16.0,
            bottom: 16.0,
        }))
        .show(context, |ui| {
            theme::tile(theme::SIDEBAR, 15.0).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.label(theme::heading("任务", 20.0));
                egui::ScrollArea::vertical()
                    .id_salt("task-list-scroll")
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 7.0;
                        ui.visuals_mut().widgets.inactive.weak_bg_fill = theme::SURFACE;
                        for task in catalog {
                            let is_current = task.id == profile.task_id;
                            let mut label = RichText::new(&task.name);
                            if is_current {
                                label = label.strong();
                            }
                            let button = egui::Button::new(label)
                                .selected(is_current)
                                .rounding(10.0)
                                .min_size(egui::vec2(ui.available_width(), 40.0))
                                .truncate();
                            let response = ui
                                .push_id(&task.id, |ui| ui.add_enabled(!running, button))
                                .inner;
                            if response.clicked() {
                                selected = Some(task.id.clone());
                            }
                        }
                    });
            });
        });
    selected
}

pub fn detail_tabs(ui: &mut egui::Ui, tab: &mut DetailTab) {
    theme::tile(theme::SIDEBAR, 4.0).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = (ui.available_width() - 4.0) * 0.5;
            for (page, text) in [
                (DetailTab::Logs, "运行日志"),
                (DetailTab::Binding, "窗口绑定"),
            ] {
                if theme::tab(ui, text, *tab == page, width).clicked() {
                    *tab = page;
                }
            }
        });
    });
}
