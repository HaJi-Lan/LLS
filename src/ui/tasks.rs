use eframe::egui;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::profiles::{ScheduleSettings, TaskProfile};
use crate::tasks::abyss::{AbyssSettings, AREAS, ORDERS};
use crate::tasks::bondling::{BONDLINGS, PLATES};
use crate::tasks::climb::ClimbSettings;
use crate::tasks::common::battle::{BattleSettings, LAYERS};
use crate::tasks::common::invite::{BattleTaskSettings, FindMode, InviteCount, TeamMode};
use crate::tasks::exploration::{ExplorationSettings, BONUSES, CHAPTERS, TARGETS};
use crate::tasks::goryou::GORYOU;
use crate::tasks::instances::{InstanceSettings, KIRIN};
use crate::tasks::raid::{OnFailure, RaidSettings};
use crate::tasks::{SougenbiStage, TaskDefinition};

use super::{shell::DetailTab, theme};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileAction {
    None,
    Create,
    Select(u64),
    Rename(u64, String),
    Delete(u64),
    Start(u64),
    Stop(u64),
    CancelSchedule(u64, String),
    Update {
        profile_id: u64,
        task_id: String,
        repeat_count: u32,
        sougenbi_stage: SougenbiStage,
        orochi: Box<BattleTaskSettings>,
        instances: Box<InstanceSettings>,
        schedule: ScheduleSettings,
    },
}

pub fn settings(
    ui: &mut egui::Ui,
    task: Option<&TaskDefinition>,
    profile: &TaskProfile,
    running: bool,
    target_name: &str,
    tab: &mut DetailTab,
) -> ProfileAction {
    let mut repeat_count = profile.repeat_count;
    let mut sougenbi_stage = profile.sougenbi_stage;
    let mut orochi = profile.orochi.clone();
    let mut instances = profile.instances.clone();
    let mut schedule = profile.schedule.clone();

    theme::tile(theme::SIDEBAR, 20.0).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if ui.available_width() >= 480.0 {
            let rect = ui.max_rect();
            let painter = ui.painter();
            let color = theme::BORDER;
            for (offset, radius) in [(0.0, 37.0), (0.0, 21.0), (35.0, 13.0)] {
                let center = egui::pos2(rect.right() - 51.0 + offset, rect.top() + 49.0);
                painter.circle_stroke(center, radius, egui::Stroke::new(1.0_f32, color));
            }
            painter.circle_filled(
                egui::pos2(rect.right() - 32.0, rect.top() + 31.0),
                3.0,
                color,
            );
        }
        ui.label(theme::heading(
            task.map_or("任务设置", |task| task.name.as_str()),
            31.0,
        ));
        if let Some(task) = task {
            ui.label(egui::RichText::new(&task.description).color(theme::MUTED));
        } else {
            ui.label("请从左侧选择任务。");
        }
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            if ui.button("窗口绑定").clicked() {
                *tab = DetailTab::Binding;
            }
            ui.add(
                egui::Label::new(egui::RichText::new(target_name).color(
                    if profile.target.is_some() {
                        theme::ACCENT
                    } else {
                        theme::MUTED
                    },
                ))
                .truncate(),
            )
            .on_hover_text(target_name);
        });
    });

    let instance_task = matches!(
        profile.task_id.as_str(),
        "abyss" | "climb" | "memory_scrolls"
    ) || instances.common(&profile.task_id).is_some();
    if profile.task_id != "soul_run" && !instance_task {
        theme::card(ui, |ui| {
            theme::field(ui, "运行次数", |ui| {
                ui.add_enabled(
                    !running,
                    egui::DragValue::new(&mut repeat_count)
                        .range(1..=999)
                        .suffix(" 次"),
                );
            });
            if profile.task_id == "sougenbi" {
                ui.add_enabled_ui(!running, |ui| {
                    theme::field(ui, "业原火关卡", |ui| {
                        theme::combo(ui, "业原火关卡", 176.0)
                            .selected_text(sougenbi_stage.label())
                            .show_ui(ui, |ui| {
                                for stage in [
                                    SougenbiStage::Greed,
                                    SougenbiStage::Anger,
                                    SougenbiStage::Foolery,
                                ] {
                                    theme::select(ui, &mut sougenbi_stage, stage, stage.label());
                                }
                            });
                    });
                    let settings = &mut instances.sougenbi;
                    let mut limit_time = settings.time_limit_seconds.is_some();
                    if ui.checkbox(&mut limit_time, "限制总运行时长").changed() {
                        settings.time_limit_seconds = limit_time.then_some(1800);
                    }
                    if let Some(seconds) = &mut settings.time_limit_seconds {
                        theme::field(ui, "总运行时长", |ui| {
                            ui.add(
                                egui::DragValue::new(seconds)
                                    .range(1..=86_400)
                                    .suffix(" 秒"),
                            );
                        });
                    }
                    theme::check(ui, &mut settings.lock_team, "锁定阵容");
                    for (selected, label) in settings.bonuses.iter_mut().zip(BONUSES) {
                        theme::check(ui, selected, label);
                    }
                });
            }
        });
    }
    if profile.task_id == "soul_run" {
        ui.add_enabled_ui(!running, |ui| {
            orochi_settings(ui, &mut orochi, &mut repeat_count, profile.id)
        });
    }
    if instance_task {
        ui.add_enabled_ui(!running, |ui| {
            instance_settings(ui, &mut instances, profile);
        });
    }
    let mut cancel_schedule = None;
    theme::card(ui, |ui| {
        theme::section(ui, "自动运行计划", true, |ui| {
            theme::check(
                ui,
                &mut schedule.enabled,
                "任务结束后按间隔自动安排下一次运行",
            );
            if schedule.enabled {
                theme::field(ui, "成功后间隔", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut schedule.success_interval_minutes)
                            .range(1..=10080)
                            .suffix(" 分钟"),
                    );
                });
                theme::field(ui, "失败后间隔", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut schedule.failure_interval_minutes)
                            .range(1..=10080)
                            .suffix(" 分钟"),
                    );
                });
            }
            for scheduled in &profile.scheduled_runs {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let remaining = scheduled.run_at_unix_seconds.saturating_sub(now);
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} · {} 分钟后",
                        scheduled.task_id,
                        remaining.div_ceil(60)
                    ));
                    if ui.small_button("取消").clicked() {
                        cancel_schedule = Some(scheduled.task_id.clone());
                    }
                });
            }
        });
    });
    if let Some(task_id) = cancel_schedule {
        ProfileAction::CancelSchedule(profile.id, task_id)
    } else if !running
        && (repeat_count != profile.repeat_count
            || sougenbi_stage != profile.sougenbi_stage
            || orochi != profile.orochi
            || instances != profile.instances
            || schedule != profile.schedule)
    {
        ProfileAction::Update {
            profile_id: profile.id,
            task_id: profile.task_id.clone(),
            repeat_count,
            sougenbi_stage,
            orochi: Box::new(orochi),
            instances: Box::new(instances),
            schedule,
        }
    } else {
        ProfileAction::None
    }
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(13.0).color(theme::MUTED));
}

fn choose(ui: &mut egui::Ui, label: &str, index: &mut u8, options: &[&str]) {
    theme::field(ui, label, |ui| {
        theme::combo(ui, label, 176.0)
            .selected_text(
                options
                    .get(usize::from(*index))
                    .copied()
                    .unwrap_or("请选择"),
            )
            .show_ui(ui, |ui| {
                for (value, &name) in options.iter().enumerate() {
                    theme::select(ui, index, value as u8, name);
                }
            });
    });
}

fn instance_settings(ui: &mut egui::Ui, settings: &mut InstanceSettings, profile: &TaskProfile) {
    let task = profile.task_id.as_str();
    if task == "memory_scrolls" {
        let memory = &mut settings.memory_scrolls;
        theme::section(ui, "记忆绘卷", true, |ui| {
            theme::field(ui, "目标分卷", |ui| {
                ui.add(egui::DragValue::new(&mut memory.scroll_number).range(0..=5));
            });
            theme::check(ui, &mut memory.auto_contribute, "自动贡献可用碎片");
            theme::check(
                ui,
                &mut memory.auto_finish_exploration,
                "小绘卷满 50 后安排次日探索",
            );
            theme::check(
                ui,
                &mut memory.auto_close_exploration,
                "绘卷完成后停止探索计划",
            );
        });
    }
    if task == "scrolls" {
        let scrolls = &mut settings.scrolls;
        theme::section(ui, "联动规则", true, |ui| {
            theme::check(ui, &mut scrolls.enabled, "启用探索与个人突破联动");
            theme::field(ui, "绘卷总时长", |ui| {
                ui.add(
                    egui::DragValue::new(&mut scrolls.minutes)
                        .range(1..=10080)
                        .suffix(" 分钟"),
                );
            });
            theme::field(ui, "切换到突破所需票数", |ui| {
                ui.add(egui::DragValue::new(&mut scrolls.ticket_threshold).range(0..=30));
            });
            theme::check(ui, &mut scrolls.random_wait, "切换时随机等待 5～25 秒");
        });
        theme::section(ui, "探索配置", true, |ui| {
            exploration_settings(ui, &mut settings.exploration, profile.id, true);
        });
        theme::section(ui, "个人突破配置", true, |ui| {
            raid_settings(ui, &mut settings.raid, profile.id, true);
        });
    }
    let common = match task {
        "abyss" => {
            abyss_settings(ui, &mut settings.abyss, profile.id);
            None
        }
        "climb" => {
            climb_settings(ui, &mut settings.climb, profile.id);
            None
        }
        "bondling" => {
            let bondling = &mut settings.bondling;
            theme::section(ui, "契灵与交接", true, |ui| {
                choose(ui, "契灵", &mut bondling.target, &BONDLINGS);
                choose(ui, "式盘", &mut bondling.plate, &PLATES);
                if bondling.plate > 0 {
                    choose(
                        ui,
                        "交接顺序",
                        &mut bondling.handoff,
                        &["关闭", "先带队，再接邀请", "先接邀请，再带队"],
                    );
                    if bondling.handoff != 0 {
                        labeled_text(ui, "交接队友全名", &mut bondling.common.invite.friend_1);
                        duration_field(
                            ui,
                            "交接等待时间",
                            &mut bondling.common.invite.wait_seconds,
                        );
                    }
                    theme::check(ui, &mut bondling.buy, "缺少契灵时使用鸣契石");
                    theme::check(ui, &mut bondling.search, "单刷缺少契灵时自动探查");
                } else {
                    bondling.handoff = 0;
                    bondling.common.mode = TeamMode::Solo;
                }
                bondling.common.invite.count = InviteCount::One;
                theme::check(ui, &mut bondling.check_memory, "启动时检查契忆数量");
                if bondling.check_memory {
                    theme::field(ui, "契忆上限", |ui| {
                        ui.add(egui::DragValue::new(&mut bondling.memory_limit).range(1..=99999));
                    });
                }
            });
            Some(&mut bondling.common)
        }
        "evo" => {
            theme::card(ui, |ui| choose(ui, "麒麟", &mut settings.evo.stage, &KIRIN));
            Some(&mut settings.evo.common)
        }
        "goryou" => {
            theme::card(ui, |ui| {
                choose(ui, "御灵", &mut settings.goryou.stage, &GORYOU)
            });
            Some(&mut settings.goryou.common)
        }
        "raid" => {
            raid_settings(ui, &mut settings.raid, profile.id, false);
            None
        }
        "exploration" => {
            exploration_settings(ui, &mut settings.exploration, profile.id, false);
            None
        }
        _ => None,
    };
    if let Some(common) = common {
        instance_battle_settings(ui, common, profile.id, task);
    }
    if let Err(message) = settings.validate(task) {
        ui.colored_label(ui.visuals().warn_fg_color, message);
    }
}

fn raid_settings(ui: &mut egui::Ui, raid: &mut RaidSettings, profile_id: u64, cycle: bool) {
    theme::section(ui, "突破规则", true, |ui| {
        labeled_text(ui, "勋章优先顺序", &mut raid.order);
        if !cycle {
            theme::field(ui, "最低突破券数量", |ui| {
                ui.add(egui::DragValue::new(&mut raid.minimum_tickets).range(0..=20));
            });
        }
        theme::field(ui, "本轮最多挑战次数", |ui| {
            ui.add(egui::DragValue::new(&mut raid.max_battles).range(1..=30));
        });
        theme::check(ui, &mut raid.retreat_four, "首个结界退四次");
        theme::check(ui, &mut raid.refresh_three, "三胜后刷新");
        let options = [
            (OnFailure::Continue, "继续挑战下一结界"),
            (OnFailure::Refresh, "刷新列表"),
            (OnFailure::Exit, "结束任务"),
        ];
        theme::field(ui, "战败处理", |ui| {
            theme::combo(ui, "战败处理", 176.0)
                .selected_text(
                    options
                        .iter()
                        .find(|(value, _)| *value == raid.on_failure)
                        .unwrap()
                        .1,
                )
                .show_ui(ui, |ui| {
                    for (value, label) in options {
                        theme::select(ui, &mut raid.on_failure, value, label);
                    }
                });
        });
    });
    instance_battle_settings(ui, &mut raid.common, profile_id, "raid");
}

fn exploration_settings(
    ui: &mut egui::Ui,
    exploration: &mut ExplorationSettings,
    profile_id: u64,
    cycle: bool,
) {
    theme::section(ui, "探索路线", true, |ui| {
        choose(ui, "探索章节", &mut exploration.chapter, &CHAPTERS);
        choose(ui, "优先怪物", &mut exploration.target, &TARGETS);
        theme::check(ui, &mut exploration.auto_fill, "自动补充候补式神");
        if exploration.auto_fill {
            let mut rarity = u8::from(exploration.material);
            choose(ui, "候补式神稀有度", &mut rarity, &["N 卡", "素材"]);
            exploration.material = rarity != 0;
        }
        for (selected, label) in exploration.bonuses.iter_mut().zip(BONUSES) {
            theme::check(ui, selected, label);
        }
    });
    instance_battle_settings(
        ui,
        &mut exploration.common,
        profile_id,
        if cycle {
            "scroll_exploration"
        } else {
            "exploration"
        },
    );
}

fn orochi_settings(
    ui: &mut egui::Ui,
    settings: &mut BattleTaskSettings,
    repeat_count: &mut u32,
    profile_id: u64,
) {
    ui.push_id((profile_id, "soul_run"), |ui| {
        theme::section(ui, "副本设置", true, |ui| {
            theme::field(ui, "组队身份", |ui| {
                theme::combo(ui, "组队身份", 176.0)
                    .selected_text(settings.mode.label())
                    .show_ui(ui, |ui| {
                        for mode in [
                            TeamMode::Solo,
                            TeamMode::Leader,
                            TeamMode::Member,
                            TeamMode::Wild,
                        ] {
                            theme::select(ui, &mut settings.mode, mode, mode.label());
                        }
                    });
            });
            let dungeon = &mut settings.dungeon;
            ui.add_enabled_ui(settings.mode != TeamMode::Member, |ui| {
                choose(ui, "挑战层数", &mut dungeon.layer, &LAYERS);
            });
            theme::check(ui, &mut dungeon.limit_time, "限制运行时间");
            ui.add_enabled_ui(dungeon.limit_time, |ui| {
                duration_field(ui, "最长运行时间", &mut dungeon.seconds);
            });
            theme::check(ui, &mut dungeon.limit_count, "限制挑战次数");
            theme::field(ui, "最多挑战次数", |ui| {
                ui.add_enabled(
                    dungeon.limit_count,
                    egui::DragValue::new(repeat_count)
                        .range(1..=999)
                        .suffix(" 次"),
                );
            });
            hint(ui, "同时启用时，先达到的上限会结束任务。");
            theme::check(ui, &mut dungeon.soul_buff, "开启御魂加成");
        });
        orochi_invite_settings(ui, settings);
        battle_settings(ui, &mut settings.battle, Some(settings.mode));
        if let Err(message) = settings.validate() {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
    });
}

fn orochi_invite_settings(ui: &mut egui::Ui, settings: &mut BattleTaskSettings) {
    theme::section(ui, "通用邀请配置", true, |ui| {
        let invite = &mut settings.invite;
        match settings.mode {
            TeamMode::Solo => hint(ui, "选择队长或队员后可配置邀请。"),
            TeamMode::Member => duration_field(ui, "等待时间", &mut invite.wait_seconds),
            TeamMode::Wild => duration_field(ui, "等待开战时间", &mut invite.wait_seconds),
            TeamMode::Leader => {
                theme::field(ui, "邀请人数", |ui| {
                    theme::combo(ui, "邀请人数", 176.0)
                        .selected_text(invite.count.label())
                        .show_ui(ui, |ui| {
                            for count in [InviteCount::One, InviteCount::Two] {
                                theme::select(ui, &mut invite.count, count, count.label());
                            }
                        });
                });
                invite_name_field(ui, "第一个队友全名", &mut invite.friend_1);
                if invite.count == InviteCount::Two {
                    invite_name_field(ui, "第二个队友全名", &mut invite.friend_2);
                }
                theme::field(ui, "查找队友方式", |ui| {
                    theme::combo(ui, "查找队友方式", 176.0)
                        .selected_text(invite.find_mode.label())
                        .show_ui(ui, |ui| {
                            for mode in [FindMode::AutoFind, FindMode::RecentFriend] {
                                theme::select(ui, &mut invite.find_mode, mode, mode.label());
                            }
                        });
                });
                duration_field(ui, "等待时间", &mut invite.wait_seconds);
                hint(ui, "等待期间每隔 20 秒重邀，直到队友到齐或超时。");
                theme::check(ui, &mut invite.default_invite, "战斗结束后勾选默认邀请");
            }
        }
    });
}

fn invite_name_field(ui: &mut egui::Ui, label: &str, name: &mut String) {
    theme::field(ui, label, |ui| {
        let width = ui.available_width().min(280.0);
        ui.add_sized(
            [width, 32.0],
            egui::TextEdit::singleline(name).hint_text("输入游戏内全名"),
        );
    });
}

fn instance_battle_settings(
    ui: &mut egui::Ui,
    settings: &mut BattleTaskSettings,
    profile_id: u64,
    task: &str,
) {
    ui.push_id((profile_id, task), |ui| {
        battle_settings(ui, &mut settings.battle, Some(settings.mode));
    });
}

fn climb_settings(ui: &mut egui::Ui, settings: &mut ClimbSettings, profile_id: u64) {
    ui.push_id((profile_id, "climb"), |ui| {
        theme::section(ui, "通用爬塔", true, |ui| {
            for (name, enabled, limit) in [
                (
                    "门票爬塔",
                    &mut settings.enable_pass,
                    &mut settings.pass_limit,
                ),
                ("体力爬塔", &mut settings.enable_ap, &mut settings.ap_limit),
                (
                    "偿还之夜 Boss",
                    &mut settings.enable_boss,
                    &mut settings.boss_limit,
                ),
            ] {
                theme::check(ui, enabled, name);
                let label = format!("{name}次数");
                theme::field(ui, &label, |ui| {
                    ui.add_enabled(
                        *enabled,
                        egui::DragValue::new(limit).range(0..=9999).suffix(" 次"),
                    );
                });
            }
            ui.add_enabled_ui(settings.enable_pass && settings.enable_ap, |ui| {
                theme::field(ui, "爬塔顺序", |ui| {
                    theme::combo(ui, "爬塔顺序", 176.0)
                        .selected_text(if settings.ap_first {
                            "先体力，后门票"
                        } else {
                            "先门票，后体力"
                        })
                        .show_ui(ui, |ui| {
                            theme::select(ui, &mut settings.ap_first, false, "先门票，后体力");
                            theme::select(ui, &mut settings.ap_first, true, "先体力，后门票");
                        });
                });
            });
            if settings.enable_boss && (settings.enable_pass || settings.enable_ap) {
                hint(ui, "偿还之夜在门票和体力爬塔结束后运行。");
            }
            let mut limit_time = settings.time_limit_seconds.is_some();
            if ui.checkbox(&mut limit_time, "限制总运行时长").changed() {
                settings.time_limit_seconds = limit_time.then_some(1800);
            }
            if let Some(seconds) = &mut settings.time_limit_seconds {
                theme::field(ui, "总运行时长", |ui| {
                    ui.add(
                        egui::DragValue::new(seconds)
                            .range(1..=86_400)
                            .suffix(" 秒"),
                    );
                });
            }
            theme::check(ui, &mut settings.random_pause, "挑战前随机短暂停留");
            theme::check(ui, &mut settings.random_input, "战斗中随机点击或滑动");
        });
    });
}

fn abyss_settings(ui: &mut egui::Ui, settings: &mut AbyssSettings, profile_id: u64) {
    ui.push_id((profile_id, "abyss"), |ui| {
        theme::section(ui, "挑战路线", true, |ui| {
            choose(ui, "起始领域", &mut settings.area, &AREAS);
            choose(ui, "敌人挑战顺序", &mut settings.order, &ORDERS);
        });
        theme::section(ui, "战斗时长", true, |ui| {
            theme::check(ui, &mut settings.timed_combat, "自定义战斗时长");
            if settings.timed_combat {
                for (label, seconds) in ["首领", "副将", "精英"]
                    .into_iter()
                    .zip(&mut settings.combat_seconds)
                {
                    theme::field(ui, label, |ui| {
                        ui.add(
                            egui::DragValue::new(seconds)
                                .range(1..=86_399)
                                .suffix(" 秒"),
                        );
                    });
                }
            } else {
                hint(ui, "关闭时，进入战斗后立即退出。");
            }
        });
        battle_settings(ui, &mut settings.battle, None);
    });
}

fn battle_settings(ui: &mut egui::Ui, battle: &mut BattleSettings, mode: Option<TeamMode>) {
    theme::section(ui, "通用战斗配置", true, |ui| {
        if let Some(mode) = mode {
            ui.add_enabled_ui(mode != TeamMode::Member, |ui| {
                theme::check(ui, &mut battle.lock_team, "锁定阵容");
            });
        }
        theme::check(ui, &mut battle.green, "战斗绿标");
        if battle.green {
            let slots = ["式神全名", "左一", "左二", "左三", "左四", "左五", "阴阳师"];
            theme::field(ui, "绿标目标", |ui| {
                theme::combo(ui, "绿标目标", 176.0)
                    .selected_text(
                        slots
                            .get(usize::from(battle.green_slot))
                            .copied()
                            .unwrap_or("请选择"),
                    )
                    .show_ui(ui, |ui| {
                        for (index, slot) in slots.into_iter().enumerate() {
                            theme::select(ui, &mut battle.green_slot, index as u8, slot);
                        }
                    });
            });
            if battle.green_slot == 0 {
                labeled_text(ui, "式神全名", &mut battle.green_name);
            }
        }
        theme::check(ui, &mut battle.random_input, "战斗中随机点击或滑动");
    });
}

fn labeled_text(ui: &mut egui::Ui, label: &str, value: &mut String) {
    theme::field(ui, label, |ui| {
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(ui.available_width().clamp(72.0, 176.0)),
        );
    });
}

fn duration_field(ui: &mut egui::Ui, label: &str, value: &mut u32) {
    theme::field(ui, label, |ui| {
        ui.add(
            egui::DragValue::new(value)
                .range(1..=86_399)
                .custom_formatter(|seconds, _| {
                    let seconds = seconds as u32;
                    format!(
                        "{:02}:{:02}:{:02}",
                        seconds / 3600,
                        seconds / 60 % 60,
                        seconds % 60
                    )
                })
                .custom_parser(parse_wait_time),
        );
    });
}

fn parse_wait_time(value: &str) -> Option<f64> {
    let mut parts = value.trim().split(':').map(str::parse::<u32>);
    let hours = parts.next()?.ok()?;
    let minutes = parts.next()?.ok()?;
    let seconds = parts.next()?.ok()?;
    (parts.next().is_none() && hours < 24 && minutes < 60 && seconds < 60)
        .then(|| f64::from(hours * 3600 + minutes * 60 + seconds))
}
