use std::time::{Duration, Instant};

use image::{imageops, GrayImage, RgbImage};

use super::{
    bondling::BondlingRun,
    common::battle::{settlement, BattleControl},
    common::buff::ExperienceGoldBonuses,
    common::invite::{BattleTaskSettings, Leader, RoomAction, TeamMode},
    common::recognition::{counter_text, lock_toggle, read_area},
    common::templates::Templates,
    exploration::{ExplorationRun, ExploreAction},
    goryou::{goryou_stage, parse_ticket, TicketCheck},
    instances::{self, InstanceSettings},
    raid::{RaidAction, RaidRun},
    SougenbiStage,
};
use crate::connections::Point;
use crate::ocr::{ReadMode, TextLine};
use crate::{costume::CostumeDetector, global_config::GlobalConfig};

#[derive(Clone, Copy)]
enum Dungeon {
    Orochi,
    Sougenbi(SougenbiStage),
    Bondling,
    Evo(u8),
    Goryou(Point),
    Raid,
    Exploration,
}

impl Dungeon {
    fn page(self) -> &'static [&'static str] {
        match self {
            Self::Orochi => &[
                "orochi_check_10",
                "orochi_check_11",
                "orochi_check_12",
                "orochi_check_13",
            ],
            Self::Sougenbi(_) => &["sougenbi_check_sougenbi"],
            Self::Bondling => &["bf_store", "ball_fire"],
            Self::Evo(_) => &["evozone_fire"],
            Self::Goryou(_) => &["gr_fire"],
            Self::Raid => &["rr_person", "back_red"],
            Self::Exploration => &[],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Battle {
    Ready,
    Starting,
    InProgress {
        counted: bool,
        outcome: Option<bool>,
    },
}

use super::common::Action;

const RAID_ENTRY_SECONDS: u64 = 30;

pub struct SoulRun {
    dungeon: Dungeon,
    templates: Templates,
    battle_skin: String,
    courtyard_skin: String,
    reward_skin: String,
    battle: Battle,
    unconfirmed_return_seen: bool,
    next_reward_read: Instant,
    deadline: Instant,
    next_input: Instant,
    limit: u32,
    completed: u32,
    wins: u32,
    ticket_failures: u8,
    leader: Option<Leader>,
    orochi: Option<BattleControl>,
    stop_reason: Option<String>,
    stop_failed: bool,
    cleanup_deadline: Option<Instant>,
    exited_room: bool,
    entered_team_room: bool,
    team_room_missing_since: Option<Instant>,
    bondling: Option<BondlingRun>,
    tickets: TicketCheck,
    outstanding_ticket: Option<u32>,
    goryou_entry: bool,
    raid: Option<RaidRun>,
    exploration: Option<ExplorationRun>,
    sougenbi: Option<SougenbiRun>,
    cycle: Option<ScrollCycle>,
    cycle_ends: bool,
    cycle_switch: bool,
    phase_completed: u32,
    exploring_fight: Option<(Point, &'static str)>,
}

struct SougenbiRun {
    deadline: Option<Instant>,
    lock_team: bool,
    bonuses: ExperienceGoldBonuses,
    returned_to_exploration: bool,
}

struct ScrollCycle {
    settings: InstanceSettings,
    until: Instant,
}

impl SoulRun {
    #[cfg(test)]
    pub fn new(
        task: &str,
        stage: SougenbiStage,
        limit: u32,
        config: &GlobalConfig,
        orochi: &BattleTaskSettings,
    ) -> Result<Option<Self>, String> {
        Self::with_instances(
            task,
            stage,
            limit,
            config,
            orochi,
            &InstanceSettings::default(),
        )
    }

    pub fn with_instances(
        task: &str,
        stage: SougenbiStage,
        limit: u32,
        config: &GlobalConfig,
        orochi: &BattleTaskSettings,
        settings: &InstanceSettings,
    ) -> Result<Option<Self>, String> {
        settings.validate(task)?;
        let dungeon = match task {
            "soul_run" => Dungeon::Orochi,
            "sougenbi" => Dungeon::Sougenbi(stage),
            "bondling" => Dungeon::Bondling,
            "evo" => Dungeon::Evo(settings.evo.stage),
            "goryou" => Dungeon::Goryou(goryou_stage(settings.goryou.stage)),
            "raid" => Dungeon::Raid,
            "exploration" => Dungeon::Exploration,
            "scrolls" | "memory_scrolls" => Dungeon::Exploration,
            _ => return Ok(None),
        };
        let bondling = matches!(dungeon, Dungeon::Bondling)
            .then(|| BondlingRun::new(settings.bondling.clone()));
        let active_task = match dungeon {
            Dungeon::Raid => "raid",
            Dungeon::Exploration => "exploration",
            _ => task,
        };
        let mut control = settings.common(active_task).unwrap_or(orochi).clone();
        if matches!(task, "scrolls" | "memory_scrolls") {
            control.dungeon.limit_time = false;
            if matches!(dungeon, Dungeon::Exploration) {
                control.dungeon.limit_count = false;
            }
        }
        let cycle = matches!(task, "scrolls" | "memory_scrolls").then(|| ScrollCycle {
            settings: settings.clone(),
            until: Instant::now() + Duration::from_secs(u64::from(settings.scrolls.minutes) * 60),
        });
        if let Some(bondling) = &bondling {
            bondling.configure(&mut control);
        }
        let controlled = !matches!(dungeon, Dungeon::Sougenbi(_));
        let sougenbi = (!controlled).then(|| SougenbiRun {
            deadline: settings
                .sougenbi
                .time_limit_seconds
                .map(|seconds| Instant::now() + Duration::from_secs(seconds.into())),
            lock_team: settings.sougenbi.lock_team,
            bonuses: ExperienceGoldBonuses::new(settings.sougenbi.bonuses),
            returned_to_exploration: false,
        });
        let leader = controlled
            .then(|| {
                if matches!(dungeon, Dungeon::Bondling) {
                    Leader::two_player(control.invite.clone())
                } else if matches!(dungeon, Dungeon::Exploration) {
                    Leader::exploration(control.invite.clone())
                } else {
                    Leader::new(control.invite.clone())
                }
            })
            .transpose()?;
        let limit = if matches!(dungeon, Dungeon::Raid) {
            settings.raid.max_battles
        } else if let Some(bondling) = &bondling {
            bondling.phase_limit()
        } else if controlled && !control.dungeon.limit_count {
            u32::MAX
        } else {
            match dungeon {
                Dungeon::Sougenbi(_) => settings.sougenbi.max_battles.unwrap_or(10),
                Dungeon::Evo(_) => settings.evo.max_battles.unwrap_or(10),
                Dungeon::Goryou(_) => settings.goryou.max_battles.unwrap_or(10),
                Dungeon::Exploration if settings.exploration.max_battles == 0 => u32::MAX,
                Dungeon::Exploration => settings.exploration.max_battles,
                _ => limit,
            }
        };
        let orochi = controlled
            .then(|| {
                let mut control = BattleControl::new(control)?;
                control.awake_buff = matches!(dungeon, Dungeon::Evo(_));
                Ok::<_, String>(control)
            })
            .transpose()?;
        let mut templates = Templates::load(include_str!(
            "../../assets/tasks/common/navigation-battle-rules.json"
        ))?;
        if matches!(dungeon, Dungeon::Orochi | Dungeon::Sougenbi(_)) {
            templates.extend(include_str!("../../assets/tasks/soul-rules.json"))?;
        }
        match dungeon {
            Dungeon::Bondling => {
                templates.extend(include_str!("../../assets/tasks/bondling-rules.json"))?
            }
            Dungeon::Evo(_) => {
                templates.extend(include_str!("../../assets/tasks/evo-rules.json"))?
            }
            Dungeon::Goryou(_) => {
                templates.extend(include_str!("../../assets/tasks/goryou-rules.json"))?
            }
            _ => {}
        }
        if matches!(dungeon, Dungeon::Raid) || cycle.is_some() {
            templates.extend(include_str!("../../assets/tasks/raid-rules.json"))?;
        }
        if matches!(dungeon, Dungeon::Exploration) || cycle.is_some() {
            templates.extend(include_str!("../../assets/tasks/exploration-rules.json"))?;
        }
        if matches!(dungeon, Dungeon::Exploration | Dungeon::Sougenbi(_)) || cycle.is_some() {
            templates.extend(include_str!(
                "../../assets/tasks/common/experience-gold-rules.json"
            ))?;
        }
        if matches!(
            dungeon,
            Dungeon::Raid | Dungeon::Exploration | Dungeon::Sougenbi(_)
        ) || cycle.is_some()
        {
            templates.extend(include_str!(
                "../../assets/tasks/common/battle-control-rules.json"
            ))?;
        }
        if matches!(dungeon, Dungeon::Exploration) || cycle.is_some() {
            templates.extend(include_str!("../../assets/tasks/common/invite-rules.json"))?;
        }
        Ok(Some(Self {
            dungeon,
            templates,
            battle_skin: suffix(&config.costume_battle, "costume_battle_"),
            courtyard_skin: suffix(&config.costume_main, "costume_main_"),
            reward_skin: if controlled {
                suffix(&config.costume_battle_scene, "costume_battle_scene_")
            } else {
                String::new()
            },
            battle: Battle::Ready,
            unconfirmed_return_seen: false,
            next_reward_read: Instant::now(),
            deadline: Instant::now() + Duration::from_secs(45),
            next_input: Instant::now(),
            limit,
            completed: 0,
            wins: 0,
            ticket_failures: 0,
            leader,
            orochi,
            stop_reason: None,
            stop_failed: false,
            cleanup_deadline: None,
            exited_room: false,
            entered_team_room: false,
            team_room_missing_since: None,
            bondling,
            tickets: TicketCheck::default(),
            outstanding_ticket: None,
            goryou_entry: false,
            raid: matches!(dungeon, Dungeon::Raid)
                .then(|| RaidRun::new(settings.raid.clone(), task == "scrolls")),
            exploration: matches!(dungeon, Dungeon::Exploration).then(|| {
                ExplorationRun::new(
                    settings.exploration.clone(),
                    cycle.as_ref().map(|_| settings.scrolls.ticket_threshold),
                )
            }),
            sougenbi,
            cycle,
            cycle_ends: false,
            cycle_switch: false,
            phase_completed: 0,
            exploring_fight: None,
        }))
    }

    pub fn recover(&mut self) {
        // A restart clears any in-flight battle; only confirmed settlements are counted.
        self.battle = Battle::Ready;
        self.unconfirmed_return_seen = false;
        self.next_reward_read = Instant::now();
        self.tickets = TicketCheck::default();
        self.outstanding_ticket = None;
        self.goryou_entry = false;
        self.exploring_fight = None;
        self.entered_team_room = false;
        self.team_room_missing_since = None;
        if let Some(raid) = &mut self.raid {
            raid.reset_round();
        }
        if let Some(exploration) = &mut self.exploration {
            exploration.clear_chapter();
        }
        if let Some(bondling) = &mut self.bondling {
            bondling.recover();
        }
        self.deadline = Instant::now() + Duration::from_secs(90);
        if let Some(leader) = &mut self.leader {
            leader.reset(false);
        }
        if let Some(orochi) = &mut self.orochi {
            orochi.member_wait(Instant::now());
        }
    }

    pub fn pause_for(&mut self, delay: Duration) {
        self.deadline += delay;
        if let Some(cycle) = &mut self.cycle {
            cycle.until += delay;
        }
        if let Some(exploration) = &mut self.exploration {
            exploration.pause_for(delay);
        }
        if let Some(leader) = &mut self.leader {
            leader.pause_for(delay);
        }
        if let Some(orochi) = &mut self.orochi {
            orochi.member_deadline += delay;
        }
        if let Some(deadline) = self.sougenbi.as_mut().and_then(|run| run.deadline.as_mut()) {
            *deadline += delay;
        }
        if let Some(deadline) = &mut self.cleanup_deadline {
            *deadline += delay;
        }
    }

    pub fn step(
        &mut self,
        frame: &GrayImage,
        costumes: &CostumeDetector,
        mut read: impl FnMut(&RgbImage, ReadMode) -> Result<Vec<TextLine>, String>,
    ) -> Result<Action, String> {
        let now = Instant::now();
        if now < self.next_input {
            return Ok(Action::Wait);
        }
        self.cycle_ends |= self.cycle.as_ref().is_some_and(|cycle| now >= cycle.until);
        let mode = self.orochi.as_ref().map(|orochi| orochi.config.mode);
        let member = mode == Some(TeamMode::Member);
        let wild = matches!(self.dungeon, Dungeon::Orochi) && mode == Some(TeamMode::Wild);
        let captain = mode == Some(TeamMode::Leader) || wild;
        let grouped_orochi = matches!(self.dungeon, Dungeon::Orochi) && (member || captain);
        let waiting_for_team = self.battle == Battle::Ready
            && (member || (captain && self.leader.as_ref().is_some_and(Leader::active)));
        let retreating = self.raid.as_ref().is_some_and(RaidRun::is_retreating);
        let raid_exit = self
            .raid
            .as_ref()
            .and_then(|_| RaidRun::battle_exit(frame, &self.templates));
        let raid_entering_battle =
            raid_exit.is_some() && !retreating && !matches!(self.battle, Battle::InProgress { .. });
        if now >= self.deadline
            && !waiting_for_team
            && !raid_entering_battle
            && self.stop_reason.is_none()
        {
            if retreating
                && !matches!(
                    self.battle,
                    Battle::InProgress {
                        outcome: Some(_),
                        ..
                    }
                )
            {
                let attempt = self.raid.as_ref().unwrap().retreat_attempt();
                return Err(format!(
                    "个人突破 · 第 {attempt}/4 次撤退超时，未确认结果，任务已停止"
                ));
            }
            if matches!(self.dungeon, Dungeon::Goryou(_)) {
                return Ok(self.done("御灵之境提前结束，未能确认副本页面或战斗结果"));
            }
            if self.raid.is_some() {
                let stage = match self.battle {
                    Battle::Ready => "等待突破界面",
                    Battle::Starting => "等待开战",
                    Battle::InProgress { outcome: None, .. } => "等待战斗结算",
                    Battle::InProgress {
                        outcome: Some(_), ..
                    } => "等待返回突破列表",
                };
                return Err(format!("个人突破 · {stage}超时"));
            }
            let message = "等待副本界面或战斗结算超时，请检查游戏画面和装饰配置";
            if self
                .orochi
                .as_ref()
                .is_some_and(BattleControl::buff_needs_cleanup)
                || self
                    .exploration
                    .as_ref()
                    .is_some_and(ExplorationRun::buffs_changed)
                || self
                    .sougenbi
                    .as_ref()
                    .is_some_and(|run| run.bonuses.needs_cleanup())
            {
                if self.battle != Battle::Ready {
                    return Err(message.into());
                }
                if let Some(exploration) = &mut self.exploration {
                    exploration.reset_buff_cursor();
                }
                if let Some(sougenbi) = &mut self.sougenbi {
                    sougenbi.bonuses.reset();
                }
                self.stop_reason = Some(message.into());
                self.stop_failed = true;
            } else {
                return Err(message.into());
            }
        }
        let find = |key| self.templates.find(frame, key);
        let themed = |key| self.templates.themed(frame, key, &self.battle_skin);
        if let Some(capture) = self.bondling.as_mut().filter(|run| run.is_capture()) {
            if let Some((point, outcome)) = (self.battle != Battle::Ready || member)
                .then(|| capture.settlement(frame, &self.templates))
                .flatten()
            {
                if member && self.battle == Battle::Ready {
                    self.battle = Battle::Starting;
                }
                self.enter_battle(outcome);
                return Ok(self.click(point, Duration::from_millis(900)));
            }
        }
        if let Some((point, mut outcome)) = settlement(
            &self.templates,
            frame,
            &self.battle_skin,
            &self.reward_skin,
            self.orochi.as_ref(),
        ) {
            if grouped_orochi && matches!(self.battle, Battle::InProgress { .. }) {
                if let Some((claim, result)) = self.read_reward_button(frame, now, &mut read)? {
                    self.enter_battle(outcome.or(result));
                    return Ok(self.click(claim, Duration::from_millis(900)));
                }
            }
            if let Some(capture) = self.bondling.as_ref().filter(|run| run.is_capture()) {
                outcome = capture.capture_result().or(outcome);
            }
            self.exploring_fight = None;
            if (member || wild) && self.battle == Battle::Ready && self.stop_reason.is_none() {
                self.battle = Battle::Starting;
            }
            self.enter_battle(outcome);
            let delay = if self.raid.is_some() {
                Duration::from_secs(2)
            } else {
                Duration::from_millis(1200)
            };
            return Ok(self.click(point, delay));
        }
        if self.battle != Battle::Ready {
            if let Some(raid) = &mut self.raid {
                let remaining = if retreating {
                    40
                } else {
                    RAID_ENTRY_SECONDS - 5
                };
                let allow_ready =
                    self.deadline.saturating_duration_since(now) <= Duration::from_secs(remaining);
                if retreating {
                    let settled = matches!(
                        self.battle,
                        Battle::InProgress {
                            outcome: Some(_),
                            ..
                        }
                    );
                    if !settled {
                        if raid_exit.is_none() && raid.returned_from_retreat(frame, &self.templates)
                        {
                            self.battle = Battle::InProgress {
                                counted: true,
                                outcome: Some(false),
                            };
                        } else {
                            let action =
                                raid.retreat(frame, &self.templates, now, allow_ready, raid_exit);
                            return Ok(self.delay_action(action, Duration::from_millis(450)));
                        }
                    }
                } else if self.battle == Battle::Starting && raid_exit.is_none() {
                    if let Some(point) = raid.prepare(frame, &self.templates, allow_ready) {
                        return Ok(self.click(point, Duration::from_millis(900)));
                    }
                }
            }
        }
        if (self.exploration.is_some() && find("exit").is_some())
            || raid_exit.is_some()
            || themed("battle_info").is_some()
            || self
                .orochi
                .as_ref()
                .is_some_and(|orochi| orochi.battle_hud(frame))
        {
            if (member || wild) && self.battle == Battle::Ready && self.stop_reason.is_none() {
                self.battle = Battle::Starting;
            }
            self.exploring_fight = None;
            self.enter_battle(None);
            if let Some(raid) = &mut self.raid {
                if !retreating
                    && matches!(self.battle, Battle::InProgress { outcome: None, .. })
                    && raid.battle_progress(frame, now)
                {
                    self.deadline = now + Duration::from_secs(300);
                }
            }
            if raid_entering_battle {
                return Ok(Action::Progress(
                    "个人突破 · 已识别开战，等待战斗结算".into(),
                ));
            }
            let action = self.orochi.as_mut().map_or(Ok(Action::Wait), |orochi| {
                orochi.battle_input(frame, now, &mut read)
            })?;
            return Ok(self.delay_action(action, Duration::from_millis(650)));
        }

        let exploration_map =
            self.exploration.is_some() && ExplorationRun::in_chapter(frame, &self.templates);
        let exploration_world =
            self.exploration.is_some() && ExplorationRun::world(frame, &self.templates);
        let at_dungeon = self.dungeon.page().iter().any(|key| find(key).is_some())
            || exploration_map
            || exploration_world
            || (matches!(self.dungeon, Dungeon::Orochi)
                && find("form_team").is_some()
                && find("orochi_fire").is_some());
        if matches!(self.dungeon, Dungeon::Orochi | Dungeon::Evo(_))
            && find("pet_present").is_some()
        {
            return Ok(self.click(Point { x: 1162, y: 348 }, Duration::from_secs(1)));
        }
        let courtyard = costumes.is_courtyard(frame);
        let in_room =
            (captain || member) && self.leader.as_ref().is_some_and(|room| room.in_room(frame));
        if captain && matches!(self.dungeon, Dungeon::Orochi | Dungeon::Evo(_)) {
            self.entered_team_room |= in_room;
            let room = self.leader.as_ref().unwrap();
            let room_missing = self.entered_team_room
                && !in_room
                && self.stop_reason.is_none()
                && (find("explore").is_some()
                    || room.templates().find(frame, "matching").is_some());
            if room_missing {
                let since = self.team_room_missing_since.get_or_insert(now);
                if now.saturating_duration_since(*since) >= Duration::from_millis(500) {
                    self.stop_reason = Some("组队房间已失效".into());
                    self.stop_failed = true;
                    return self.finish_task(frame, courtyard, now, true);
                }
            } else {
                self.team_room_missing_since = None;
            }
        }
        let time_up = self
            .orochi
            .as_ref()
            .is_some_and(|orochi| orochi.time_limit(now));
        if let Battle::InProgress { counted, outcome } = self.battle {
            let mut returned =
                at_dungeon || ((member || captain) && (courtyard || find("explore").is_some()));
            if grouped_orochi {
                if let Some((claim, result)) = self.read_reward_button(frame, now, &mut read)? {
                    self.enter_battle(outcome.or(result));
                    return Ok(self.click(claim, Duration::from_millis(900)));
                }
            }
            if let Some(room) = self.leader.as_ref().filter(|_| captain || member) {
                let finished = self.cycle_ends
                    || time_up
                    || self.phase_completed + u32::from(counted) >= self.limit;
                if captain
                    && (outcome.is_some() || (grouped_orochi && room.has_rematch_options(frame)))
                {
                    if let Some(point) = room.rematch(frame, finished) {
                        self.unconfirmed_return_seen = false;
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                }
                if member && !finished && !in_room && (outcome.is_some() || grouped_orochi) {
                    returned |= self
                        .orochi
                        .as_ref()
                        .is_some_and(|control| control.invite_button(frame).is_some());
                }
                returned |= in_room || room.on_team_page(frame);
            }
            if grouped_orochi && outcome.is_none() {
                let confirmed_return = returned && self.unconfirmed_return_seen;
                self.unconfirmed_return_seen = returned;
                if confirmed_return {
                    self.reset_after_battle(now);
                    return Ok(Action::Progress(
                        "组队八岐大蛇 · 已离开战斗，结算未确认，本场未计数，继续组队".into(),
                    ));
                }
                return Ok(Action::Wait);
            }
            if returned {
                let outcome = outcome.ok_or("已返回副本页面，但未识别到本场战斗结算")?;
                let interrupted_retreat =
                    retreating.then(|| self.raid.as_ref().unwrap().retreat_attempt());
                if let Some(attempt) = interrupted_retreat {
                    if !outcome && !self.raid.as_ref().unwrap().confirmed_retreat() {
                        return Err(format!(
                            "个人突破 · 第 {attempt}/4 次战败，未确认撤退，任务已停止"
                        ));
                    }
                }
                let retreat = self.raid.as_mut().and_then(|raid| raid.record(outcome));
                if matches!(self.dungeon, Dungeon::Goryou(_)) {
                    self.tickets.previous = self.outstanding_ticket.take();
                }
                let ended_retreat_with_win = interrupted_retreat.is_some() && outcome;
                let progress = self.record_settlement(
                    counted && retreat.is_none() && !ended_retreat_with_win,
                    outcome,
                    now,
                );
                let progress = retreat.map_or(progress, |attempt| {
                    format!("个人突破 · 首个结界已撤退 {attempt}/4 次")
                });
                if let Some(attempt) = interrupted_retreat.filter(|_| outcome) {
                    return Ok(Action::Progress(format!(
                        "个人突破 · 第 {attempt}/4 次撤退期间战斗已获胜，结束本轮退四 · 不计入正常挑战次数"
                    )));
                }
                return Ok(Action::Progress(progress));
            }
            return Ok(Action::Wait);
        }

        if self.battle == Battle::Ready
            && (self.orochi.is_some() || self.sougenbi.is_some())
            && self.stop_reason.is_none()
        {
            self.stop_reason = if self.cycle_ends {
                Some("绘卷总运行时间已达到".into())
            } else if matches!(self.dungeon, Dungeon::Evo(_)) && captain && !in_room {
                None
            } else if self.phase_completed >= self.limit {
                Some("已达到设置的次数".into())
            } else if time_up
                || self
                    .sougenbi
                    .as_ref()
                    .and_then(|run| run.deadline)
                    .is_some_and(|deadline| now >= deadline)
            {
                Some("已达到设置的运行时间".into())
            } else {
                None
            };
            if self.stop_reason.is_some() {
                if let Some(exploration) = &mut self.exploration {
                    exploration.reset_buff_cursor();
                }
                if let Some(sougenbi) = &mut self.sougenbi {
                    sougenbi.bonuses.reset();
                }
            }
        }
        if self.battle == Battle::Ready && self.stop_reason.is_none() {
            if let Some(sougenbi) = &mut self.sougenbi {
                if let Some(action) = sougenbi
                    .bonuses
                    .step(frame, &self.templates, true, courtyard)
                {
                    return Ok(self.delay_action(action, Duration::from_millis(900)));
                }
            }
        }
        if let (Some(orochi), Some(room)) = (&mut self.orochi, &self.leader) {
            let back = find("back_red").or_else(|| find("back")).filter(|_| {
                at_dungeon
                    || find("soul_page").is_some()
                    || find("explore").is_some()
                    || find("check_awake").is_some()
                    || find("check_goryou").is_some()
            });
            if self.battle == Battle::Ready
                && self.stop_reason.is_none()
                && !in_room
                && !room.active()
                && !orochi.buff_opened
            {
                if let Some(action) = orochi.buff_step(frame, true, courtyard, back) {
                    if now >= self.deadline {
                        self.stop_reason = Some("开启御魂加成超时".into());
                        self.stop_failed = true;
                        return self.finish_task(frame, courtyard, now, false);
                    }
                    if member {
                        orochi.member_wait(now);
                    }
                    return Ok(self.delay_action(action, Duration::from_secs(1)));
                }
            }
            if self.stop_reason.is_none() && (self.battle == Battle::Starting || member) {
                if let Some(point) = orochi.prepare(frame) {
                    self.exploring_fight = None;
                    if self.battle == Battle::Ready && member {
                        self.battle = Battle::Starting;
                        self.deadline = now + Duration::from_secs(30);
                    }
                    return Ok(self.click(point, Duration::from_millis(900)));
                }
            }
        }

        if self.stop_reason.is_some() {
            return self.finish_task(frame, courtyard, now, captain || member);
        }
        if self.exploration.is_some() {
            if self.battle == Battle::Starting && exploration_map {
                if let Some((point, key)) = self.exploring_fight {
                    let x = point.x.saturating_sub(48);
                    let y = point.y.saturating_sub(48);
                    if let Some(point) = self.templates.find_in(frame, key, [x, y, 96, 96]) {
                        return Ok(self.click(point, Duration::from_secs(2)));
                    }
                    return Ok(Action::Wait);
                }
                self.battle = Battle::Ready;
            }
            if self.battle == Battle::Ready && !in_room {
                let exploration = self.exploration.as_mut().unwrap();
                if let Some(action) = exploration.buff(frame, &self.templates, true, courtyard) {
                    return Ok(self.delay_action(action, Duration::from_millis(900)));
                }
                match exploration.step(frame, &self.templates, &mut read)? {
                    Some(ExploreAction::Input(action)) => {
                        if matches!(action, Action::Click(_) | Action::Drag(_, _)) {
                            self.deadline = now + Duration::from_secs(45);
                        }
                        return Ok(self.delay_action(action, Duration::from_millis(850)));
                    }
                    Some(ExploreAction::Start(point, key)) => {
                        self.exploring_fight = Some((point, key));
                        self.battle = Battle::Starting;
                        self.deadline = now + Duration::from_secs(30);
                        return Ok(self.click(point, Duration::from_secs(2)));
                    }
                    Some(ExploreAction::TicketPending) => {
                        self.next_input = now + Duration::from_secs(5);
                        return Ok(Action::Wait);
                    }
                    Some(ExploreAction::Raid) => {
                        self.cycle_switch = true;
                        self.stop_reason = Some("突破券达到绘卷切换门槛".into());
                        exploration.reset_buff_cursor();
                        return self.finish_task(frame, courtyard, now, captain || member);
                    }
                    None => {}
                }
            }
        }
        if self.battle == Battle::Ready {
            if let Some(exploration) = &mut self.exploration {
                let known = courtyard
                    || exploration_map
                    || exploration_world
                    || find("e_exploration_click").is_some();
                if exploration.recovery_due(known, now)
                    && ["soul_page", "check_awake", "check_goryou", "realm_raid"]
                        .into_iter()
                        .any(|key| find(key).is_some())
                {
                    if let Some(point) = find("back_red").or_else(|| find("back")) {
                        exploration.clear_chapter();
                        self.deadline = now + Duration::from_secs(15);
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                }
            }
        }
        if self.battle == Battle::Ready && !in_room {
            if let Some(bondling) = &mut self.bondling {
                if let Some(action) =
                    bondling.prepare(frame, &self.templates, courtyard, member, &mut read)?
                {
                    if let Action::Done(reason) = action {
                        self.stop_reason = Some(reason);
                        return self.finish_task(frame, courtyard, now, captain || member);
                    }
                    return Ok(self.delay_action(action, Duration::from_millis(900)));
                }
            }
        }
        if member {
            let orochi = self.orochi.as_mut().unwrap();
            let room = self.leader.as_ref().unwrap();
            orochi.observe_member_room(in_room, now);
            if let Some(exploration) = &mut self.exploration {
                if exploration_world {
                    if let Some(point) = orochi.accept_invite(frame, room.templates(), now) {
                        exploration.accepted_invite();
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                    if exploration.reinvite_expired(now) {
                        self.stop_reason = Some("等待探索队友重新邀请超时".into());
                        exploration.reset_buff_cursor();
                        return self.finish_task(frame, courtyard, now, true);
                    }
                } else if courtyard {
                    let point = self.exploration_entry(frame);
                    return Ok(point.map_or(Action::Wait, |point| {
                        self.click(point, Duration::from_secs(1))
                    }));
                }
                return Ok(Action::Wait);
            }
            let wait_starts_in_room = matches!(self.dungeon, Dungeon::Orochi | Dungeon::Evo(_));
            if self.battle == Battle::Ready
                && (!wait_starts_in_room || in_room)
                && now >= orochi.member_deadline
            {
                self.stop_reason = Some("等待队长邀请或开战超时".into());
                self.stop_failed = matches!(self.dungeon, Dungeon::Exploration);
                return self.finish_task(frame, courtyard, now, true);
            }
            if !in_room {
                if matches!(self.dungeon, Dungeon::Bondling) && find("i_accept_jy").is_some() {
                    return Ok(Action::Wait);
                }
                if let Some(point) = orochi.accept_invite(frame, room.templates(), now) {
                    return Ok(self.click(point, Duration::from_secs(1)));
                }
            }
            return Ok(Action::Wait);
        }
        if captain {
            let leader = self.leader.as_mut().unwrap();
            if wild && in_room {
                if self.battle == Battle::Ready {
                    self.battle = Battle::Starting;
                    self.deadline = now
                        + Duration::from_secs(
                            self.orochi
                                .as_ref()
                                .unwrap()
                                .config
                                .invite
                                .wait_seconds
                                .into(),
                        );
                }
                return Ok(find("orochi_wild_fire").map_or(Action::Wait, |point| {
                    self.click(point, Duration::from_secs(1))
                }));
            }
            if (self.battle == Battle::Ready && (in_room || leader.active()))
                || (self.battle == Battle::Starting && in_room)
            {
                let action = if self.battle == Battle::Starting {
                    Ok(leader.retry_challenge(frame))
                } else {
                    leader.step(frame, now, false, &mut read)
                };
                return Ok(match action {
                    Ok(RoomAction::Wait | RoomAction::Left) => Action::Wait,
                    Ok(RoomAction::Click(point)) => self.click(point, Duration::from_secs(1)),
                    Ok(RoomAction::Challenge(point)) => {
                        if self.battle != Battle::Starting {
                            self.battle = Battle::Starting;
                            self.deadline = now + Duration::from_secs(30);
                        }
                        self.click(point, Duration::from_secs(2))
                    }
                    Ok(RoomAction::Progress(message)) => Action::Progress(message),
                    Err(reason) => {
                        self.stop_reason = Some(reason.clone());
                        self.stop_failed = true;
                        Action::Progress(reason)
                    }
                });
            }
            if self.battle == Battle::Ready {
                let room = if wild {
                    leader.create_room_with_privacy(frame, false)
                } else {
                    leader.create_room(frame)
                };
                if let Some(point) = room {
                    return Ok(self.click(point, Duration::from_millis(1200)));
                }
            }
        }

        if self.phase_completed >= self.limit {
            return Ok(self.done("已达到设置的次数"));
        }
        if at_dungeon {
            let point = match self.dungeon {
                Dungeon::Orochi => {
                    let orochi = self.orochi.as_mut().unwrap();
                    if self.battle == Battle::Ready && !orochi.layer_selected {
                        let layer = orochi.config.dungeon.layer;
                        let selected =
                            layer >= 10 && find(&format!("orochi_check_{layer}")).is_some();
                        let action = orochi.select_layer(frame, selected, &mut read)?;
                        return Ok(self.delay_action(action, Duration::from_millis(900)));
                    }
                    let desired = orochi.config.battle.lock_team || (captain && !wild);
                    let toggle = super::common::recognition::lock_toggle(
                        &self.templates,
                        frame,
                        desired,
                        "orochi_lock",
                        "orochi_unlock",
                    );
                    if let Some(point) = toggle {
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                    if captain {
                        return Ok(find("form_team").map_or(Action::Wait, |point| {
                            self.click(point, Duration::from_secs(1))
                        }));
                    }
                    find("orochi_fire")
                }
                Dungeon::Raid => {
                    let raid = self.raid.as_mut().unwrap();
                    match raid.step(frame, &self.templates, &mut read)? {
                        RaidAction::Start(point) if raid.is_retreating() => {
                            if self.battle != Battle::Starting {
                                self.battle = Battle::Starting;
                                self.deadline = now + Duration::from_secs(45);
                            }
                            let attempt = raid.retreat_attempt();
                            let action = Action::ClickWithProgress(
                                point,
                                format!("个人突破 · 开始首个结界第 {attempt}/4 次撤退"),
                            );
                            return Ok(self.delay_action(action, Duration::from_millis(500)));
                        }
                        RaidAction::Start(point) => Some(point),
                        RaidAction::Input(Action::Done(reason)) => {
                            self.cycle_switch = raid.depleted;
                            self.stop_reason = Some(reason);
                            return self.finish_task(frame, courtyard, now, false);
                        }
                        RaidAction::Input(action) => {
                            return Ok(self.delay_action(action, Duration::from_millis(850)))
                        }
                    }
                }
                Dungeon::Exploration => None,
                Dungeon::Evo(_) => {
                    let orochi = self.orochi.as_mut().unwrap();
                    if self.battle == Battle::Ready && !orochi.layer_selected {
                        let action =
                            orochi.select_layer_in(frame, false, [124, 84, 77, 632], &mut read)?;
                        return Ok(self.delay_action(action, Duration::from_millis(900)));
                    }
                    if let Some(point) = super::common::recognition::lock_toggle(
                        &self.templates,
                        frame,
                        orochi.config.battle.lock_team,
                        "evozone_lock",
                        "evozone_unlock",
                    ) {
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                    if captain {
                        return Ok(find("form_team").map_or(Action::Wait, |point| {
                            self.click(point, Duration::from_secs(1))
                        }));
                    }
                    find("evozone_fire")
                }
                Dungeon::Goryou(_) => {
                    if !self.goryou_entry && self.battle == Battle::Ready {
                        return Ok(find("back").map_or(Action::Wait, |point| {
                            self.click(point, Duration::from_secs(1))
                        }));
                    }
                    let locked = self.orochi.as_ref().unwrap().config.battle.lock_team;
                    if let Some(point) = super::common::recognition::lock_toggle(
                        &self.templates,
                        frame,
                        locked,
                        "gr_lock",
                        "gr_unlock",
                    ) {
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                    if self.outstanding_ticket.is_none() {
                        let sample = counter_text(frame, [938, 4, 88, 41], &mut read)?
                            .as_deref()
                            .and_then(parse_ticket);
                        match self.tickets.observe(sample) {
                            Ok(Some(0)) => {
                                self.stop_reason = Some("御灵门票已用完".into());
                                return self.finish_task(frame, courtyard, now, false);
                            }
                            Ok(Some(value)) => self.outstanding_ticket = Some(value),
                            Ok(None) => {
                                self.next_input = now + Duration::from_millis(300);
                                return Ok(Action::Wait);
                            }
                            Err(reason) => {
                                return Ok(self.done(&format!("御灵之境提前结束，{reason}")))
                            }
                        }
                    }
                    find("gr_fire")
                }
                Dungeon::Bondling => {
                    let orochi = self.orochi.as_ref().unwrap();
                    let capture = find("ball_fire").is_some();
                    let (lock, unlock) = if capture {
                        ("ball_lock", "ball_unlock")
                    } else {
                        ("bf_lock", "bf_unlock")
                    };
                    if let Some(point) = super::common::recognition::lock_toggle(
                        &self.templates,
                        frame,
                        orochi.config.battle.lock_team,
                        lock,
                        unlock,
                    ) {
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                    let action = self.bondling.as_mut().unwrap().challenge(
                        frame,
                        &self.templates,
                        capture,
                        &mut read,
                    )?;
                    match action {
                        Action::Click(_) if captain && capture => {
                            let point = self
                                .templates
                                .find(frame, "instance_confirm")
                                .or_else(|| self.bondling_room(frame))
                                .or_else(|| self.templates.find(frame, "ball_help"));
                            return Ok(point.map_or(Action::Wait, |point| {
                                self.click(point, Duration::from_secs(1))
                            }));
                        }
                        Action::Click(point) => Some(point),
                        Action::Done(reason) => {
                            self.stop_reason = Some(reason);
                            return self.finish_task(frame, courtyard, now, captain || member);
                        }
                        other => return Ok(other),
                    }
                }
                Dungeon::Sougenbi(stage) => {
                    let lock_team = self.sougenbi.as_ref().unwrap().lock_team;
                    if let Some(point) = lock_toggle(
                        &self.templates,
                        frame,
                        lock_team,
                        "sougenbi_team_lock",
                        "sougenbi_team_unlock",
                    ) {
                        return Ok(self.click(point, Duration::from_secs(1)));
                    }
                    let (marker, tab, roi) = stage_rules(stage);
                    if find(marker).is_none() {
                        return Ok(self.click(tab, Duration::from_millis(650)));
                    }
                    let [x, y, width, height] = roi;
                    let crop = imageops::crop_imm(frame, x, y, width, height).to_image();
                    let crop = image::DynamicImage::ImageLuma8(crop).into_rgb8();
                    let text = read(&crop, ReadMode::SingleLine)?;
                    match ticket_count(text.first().map(|line| line.text.as_str())) {
                        Some(0) => {
                            self.stop_reason = Some("所选关卡门票已用完".into());
                            self.sougenbi.as_mut().unwrap().bonuses.reset();
                            return self.finish_task(frame, courtyard, now, false);
                        }
                        Some(_) => self.ticket_failures = 0,
                        None => {
                            self.ticket_failures += 1;
                            if self.ticket_failures >= 3 {
                                return Err("未能识别业原火门票数量，请确认游戏画面".into());
                            }
                            self.next_input = now + Duration::from_millis(700);
                            return Ok(Action::Wait);
                        }
                    }
                    find("sougenbi_fire")
                }
            };
            if let Some(point) = point {
                if self.battle != Battle::Starting {
                    self.battle = Battle::Starting;
                    if self.raid.is_some() {
                        self.deadline = now + Duration::from_secs(RAID_ENTRY_SECONDS);
                        if let Some(message) = self
                            .raid
                            .as_ref()
                            .filter(|_| self.phase_completed == 0)
                            .and_then(RaidRun::normal_start_message)
                        {
                            return Ok(self.delay_action(
                                Action::ClickWithProgress(point, message),
                                Duration::from_secs(2),
                            ));
                        }
                    } else if self.orochi.is_some() {
                        self.deadline = now + Duration::from_secs(30);
                    }
                }
                if self.bondling.is_some() {
                    let message = if find("ball_fire").is_some() {
                        "发起结契挑战"
                    } else {
                        "发起契灵探查"
                    };
                    return Ok(self.delay_action(
                        Action::ClickWithProgress(point, message.into()),
                        Duration::from_secs(2),
                    ));
                }
                return Ok(self.click(point, Duration::from_secs(2)));
            }
            return Ok(Action::Wait);
        }
        if matches!(self.dungeon, Dungeon::Bondling) && captain {
            if let Some(point) = find("instance_confirm").or_else(|| self.bondling_room(frame)) {
                return Ok(self.click(point, Duration::from_secs(1)));
            }
        }
        if self.battle == Battle::Starting {
            if matches!(self.dungeon, Dungeon::Bondling) {
                if let Some(point) = find("ui_confirm_samll").or_else(|| find("instance_confirm")) {
                    return Ok(self.click(point, Duration::from_secs(1)));
                }
            }
            return Ok(Action::Wait);
        }

        let other_page = match self.dungeon {
            Dungeon::Orochi => Dungeon::Sougenbi(SougenbiStage::Foolery),
            _ => Dungeon::Orochi,
        };
        let point = if matches!(self.dungeon, Dungeon::Raid) && find("realm_raid").is_some() {
            find("realm_raid")
        } else if find("check_awake").is_some() {
            match self.dungeon {
                Dungeon::Evo(stage) => find(instances::KIRIN_RULES[usize::from(stage)]),
                _ => find("back"),
            }
        } else if find("check_goryou").is_some() {
            match self.dungeon {
                Dungeon::Goryou(point) => {
                    if !self.goryou_entry {
                        self.goryou_entry = true;
                        self.deadline = now + Duration::from_secs(30);
                    }
                    Some(point)
                }
                _ => find("back"),
            }
        } else if other_page.page().iter().any(|key| find(key).is_some()) {
            find("back")
        } else if find("soul_page").is_some() {
            find(match self.dungeon {
                Dungeon::Orochi => "orochi",
                Dungeon::Sougenbi(_) => "sougenbi_sougenbi",
                _ => "back",
            })
        } else if find("explore").is_some() {
            find(match self.dungeon {
                Dungeon::Bondling => "exploration_goto_bondling_fairyland",
                Dungeon::Evo(_) => "exploration_goto_awake_zone",
                Dungeon::Goryou(_) => "exploration_goto_goryou_realm",
                Dungeon::Raid => "exploration_goto_realm_raid",
                Dungeon::Exploration => "back",
                _ => "soul_entry",
            })
        } else if courtyard {
            self.exploration_entry(frame)
        } else {
            None
        };
        Ok(point.map_or(Action::Wait, |point| {
            self.click(point, Duration::from_millis(900))
        }))
    }

    fn exploration_entry(&self, frame: &GrayImage) -> Option<Point> {
        if self.courtyard_skin == "17" {
            [
                "main_explore_17_a",
                "main_explore_17_b",
                "main_explore_17_c",
            ]
            .into_iter()
            .find_map(|key| self.templates.find(frame, key))
        } else {
            self.templates
                .themed(frame, "main_explore", &self.courtyard_skin)
        }
    }

    fn read_reward_button(
        &mut self,
        frame: &GrayImage,
        now: Instant,
        read: &mut super::common::invite::ReadText<'_>,
    ) -> Result<Option<(Point, Option<bool>)>, String> {
        if now < self.next_reward_read {
            return Ok(None);
        }
        self.next_reward_read = now + Duration::from_secs(1);
        let lines = read_area(frame, [180, 80, 920, 620], read)?;
        let matches = |line: &TextLine, expected: &str| {
            line.text
                .chars()
                .filter(|c| !c.is_whitespace())
                .eq(expected.chars())
        };
        Ok(lines
            .iter()
            .find(|line| matches(line, "领取奖励"))
            .map(|button| {
                let completed = lines.iter().any(|line| matches(line, "挑战完成"));
                (button.center, completed.then_some(true))
            }))
    }

    fn enter_battle(&mut self, result: Option<bool>) {
        self.unconfirmed_return_seen = false;
        let raid = self.raid.is_some();
        if raid
            && result.is_some()
            && !matches!(
                self.battle,
                Battle::InProgress {
                    outcome: Some(_),
                    ..
                }
            )
        {
            self.deadline = Instant::now() + Duration::from_secs(20);
        }
        let (counted, outcome) = match self.battle {
            Battle::InProgress { counted, outcome } => (counted, result.or(outcome)),
            previous => {
                if !raid {
                    self.deadline = Instant::now() + Duration::from_secs(600);
                } else if result.is_none()
                    && !self.raid.as_ref().is_some_and(RaidRun::is_retreating)
                {
                    self.deadline = Instant::now() + Duration::from_secs(300);
                }
                (previous == Battle::Starting, result)
            }
        };
        self.battle = Battle::InProgress { counted, outcome };
    }

    fn bondling_room(&self, frame: &GrayImage) -> Option<Point> {
        let find = |key| self.templates.find(frame, key);
        let create = find("create_team")?;
        if find("ensure_private").is_some() || find("ensure_private_2").is_some() {
            Some(create)
        } else {
            find("ensure_private_false").or_else(|| find("ensure_private_false_2"))
        }
    }

    fn click(&mut self, point: Point, delay: Duration) -> Action {
        self.next_input = Instant::now() + delay;
        Action::Click(point)
    }

    fn record_settlement(&mut self, counted: bool, outcome: bool, now: Instant) -> String {
        self.reset_after_battle(now);
        let bondling_progress = self.bondling.as_mut().map(|bondling| {
            let count_label = if bondling.has_handoff() {
                "带队进度"
            } else {
                "挑战进度"
            };
            let progress = if bondling.is_capture() {
                match bondling.capture_result() {
                    Some(true) => "结契成功",
                    Some(false) => "结契未成功",
                    None => "结契流程已结束",
                }
            } else {
                "探查战斗已结算"
            };
            bondling.after_battle();
            (progress, count_label)
        });
        if counted {
            self.completed += 1;
            self.phase_completed += 1;
            self.wins += u32::from(outcome);
            if let Some((progress, count_label)) = bondling_progress {
                if self.limit == u32::MAX {
                    return format!("契灵之境 · {progress}");
                }
                return format!(
                    "契灵之境 · {progress} · {count_label} {}/{} 场",
                    self.phase_completed, self.limit
                );
            }
            if self.limit == u32::MAX {
                format!("已结算 {} 场，胜利 {} 场", self.completed, self.wins)
            } else {
                format!(
                    "已结算 {}/{} 场，胜利 {} 场",
                    self.phase_completed, self.limit, self.wins
                )
            }
        } else {
            "已处理上次战斗的结算".into()
        }
    }

    fn reset_after_battle(&mut self, now: Instant) {
        self.battle = Battle::Ready;
        self.unconfirmed_return_seen = false;
        self.next_reward_read = now;
        self.deadline = now + Duration::from_secs(45);
        if let Some(room) = &mut self.leader {
            room.reset(true);
        }
        if let Some(orochi) = &mut self.orochi {
            orochi.reset_battle();
            orochi.member_wait(now);
        }
    }

    fn finish_task(
        &mut self,
        frame: &GrayImage,
        courtyard: bool,
        now: Instant,
        grouped: bool,
    ) -> Result<Action, String> {
        let deadline = *self
            .cleanup_deadline
            .get_or_insert(now + Duration::from_secs(45));
        if now >= deadline {
            return Err("任务收尾超时，请检查当前游戏画面".into());
        }
        if grouped && !self.exited_room {
            match self.leader.as_mut().unwrap().leave_member(frame, now) {
                Ok(RoomAction::Click(point)) => {
                    return Ok(self.click(point, Duration::from_secs(1)))
                }
                Ok(RoomAction::Wait) => return Ok(Action::Wait),
                Ok(RoomAction::Left) => self.exited_room = true,
                Err(error) => {
                    if !self.stop_failed {
                        return Err(error);
                    }
                    self.exited_room = true;
                }
                Ok(_) => unreachable!(),
            }
        }
        if let Some(orochi) = &mut self.orochi {
            if orochi.buff_needs_cleanup() {
                if let Some(action) =
                    orochi.buff_step(frame, false, courtyard, self.templates.find(frame, "back"))
                {
                    return Ok(self.delay_action(action, Duration::from_secs(1)));
                }
            }
        }
        let found = |key| self.templates.find(frame, key);
        if let Some(sougenbi) = &mut self.sougenbi {
            if !sougenbi.returned_to_exploration && !self.stop_failed {
                sougenbi.returned_to_exploration = found("explore").is_some();
                if !sougenbi.returned_to_exploration {
                    let point = found("back_red").or_else(|| found("back"));
                    return Ok(point.map_or(Action::Wait, |point| {
                        self.click(point, Duration::from_secs(1))
                    }));
                }
            }
            if let Some(action) = sougenbi
                .bonuses
                .step(frame, &self.templates, false, courtyard)
            {
                return Ok(self.delay_action(action, Duration::from_millis(900)));
            }
        }
        if let Some(exploration) = &mut self.exploration {
            let in_chapter = ExplorationRun::in_chapter(frame, &self.templates);
            if in_chapter || found("e_exit_confirm").is_some() {
                let point = found("e_exit_confirm")
                    .or_else(|| found("battle_reward"))
                    .or_else(|| found("back"));
                return Ok(point.map_or(Action::Wait, |point| {
                    self.click(point, Duration::from_secs(1))
                }));
            }
            if let Some(action) = exploration.buff(frame, &self.templates, false, courtyard) {
                return Ok(self.delay_action(action, Duration::from_millis(900)));
            }
        }
        if !self.stop_failed
            || (grouped && matches!(self.dungeon, Dungeon::Orochi | Dungeon::Evo(_)))
        {
            let navigate = match self.dungeon {
                Dungeon::Goryou(_) => found("explore").is_none(),
                Dungeon::Orochi
                | Dungeon::Bondling
                | Dungeon::Evo(_)
                | Dungeon::Raid
                | Dungeon::Exploration => !courtyard,
                _ => false,
            };
            if navigate {
                return Ok(found("back_red")
                    .or_else(|| found("back"))
                    .map_or(Action::Wait, |point| {
                        self.click(point, Duration::from_secs(1))
                    }));
            }
            if let Some(bondling) = self.bondling.as_mut() {
                if bondling.handoff(self.stop_reason.as_deref()) {
                    let orochi = self.orochi.as_mut().unwrap();
                    bondling.configure(&mut orochi.config);
                    orochi.member_wait(now);
                    self.leader.as_mut().unwrap().reset(false);
                    self.phase_completed = 0;
                    self.limit = bondling.phase_limit();
                    self.deadline = now + Duration::from_secs(60);
                    self.stop_reason = None;
                    self.cleanup_deadline = None;
                    self.exited_room = false;
                    return Ok(Action::Progress(format!(
                        "已交接为{}，继续任务",
                        orochi.config.mode.label()
                    )));
                }
            }
        }
        if self.cycle.is_some() && self.cycle_switch && !self.stop_failed && !self.cycle_ends {
            return self.next_scroll_leg(now);
        }
        let reason = self.stop_reason.as_deref().unwrap_or("任务结束");
        if self.stop_failed {
            Err(reason.into())
        } else {
            Ok(self.done(reason))
        }
    }

    fn next_scroll_leg(&mut self, now: Instant) -> Result<Action, String> {
        use std::{collections::hash_map::RandomState, hash::BuildHasher};

        let cycle = self.cycle.as_ref().unwrap();
        let next_raid = !matches!(self.dungeon, Dungeon::Raid);
        let task = if next_raid { "个人突破" } else { "探索" };
        let delay = if cycle.settings.scrolls.random_wait {
            5 + RandomState::new().hash_one(self.completed) % 21
        } else {
            0
        };
        let settings = &cycle.settings;
        let mut control = if next_raid {
            settings.raid.common.clone()
        } else {
            settings.exploration.common.clone()
        };
        control.dungeon.limit_time = false;
        self.limit = if next_raid {
            settings.scrolls.raid_max_battles.unwrap_or(30)
        } else {
            u32::MAX
        };
        self.leader = Some(if next_raid {
            Leader::new(control.invite.clone())?
        } else {
            Leader::exploration(control.invite.clone())?
        });
        self.orochi = Some(BattleControl::new(control)?);
        self.raid = next_raid.then(|| RaidRun::new(settings.raid.clone(), true));
        self.exploration = (!next_raid).then(|| {
            ExplorationRun::new(
                settings.exploration.clone(),
                Some(settings.scrolls.ticket_threshold),
            )
        });
        self.dungeon = if next_raid {
            Dungeon::Raid
        } else {
            Dungeon::Exploration
        };
        self.phase_completed = 0;
        self.entered_team_room = false;
        self.team_room_missing_since = None;
        self.cycle_switch = false;
        self.stop_reason = None;
        self.cleanup_deadline = None;
        self.exited_room = false;
        self.next_input = (now + Duration::from_secs(delay)).min(cycle.until);
        self.deadline = now + Duration::from_secs(delay + 60);
        Ok(Action::Progress(format!("绘卷联动 · 接下来运行{task}")))
    }

    fn delay_action(&mut self, action: Action, delay: Duration) -> Action {
        if matches!(
            action,
            Action::Click(_) | Action::ClickWithProgress(..) | Action::Drag(_, _)
        ) {
            self.next_input = Instant::now() + delay;
        }
        action
    }

    fn done(&self, reason: &str) -> Action {
        if matches!(self.dungeon, Dungeon::Bondling) {
            return Action::Done(format!("契灵之境 · {reason}"));
        }
        Action::Done(format!(
            "{reason}，共结算 {} 场，胜利 {} 场",
            self.completed, self.wins
        ))
    }
}

fn suffix(value: &str, prefix: &str) -> String {
    value.strip_prefix(prefix).unwrap_or_default().to_owned()
}

fn stage_rules(stage: SougenbiStage) -> (&'static str, Point, [u32; 4]) {
    match stage {
        SougenbiStage::Greed => (
            "sougenbi_fire_greed",
            Point { x: 156, y: 124 },
            [585, 7, 63, 42],
        ),
        SougenbiStage::Anger => (
            "sougenbi_fire_anger",
            Point { x: 155, y: 229 },
            [759, 9, 79, 43],
        ),
        SougenbiStage::Foolery => (
            "sougenbi_fire_foolery",
            Point { x: 166, y: 333 },
            [955, 10, 68, 36],
        ),
    }
}

fn ticket_count(text: Option<&str>) -> Option<u32> {
    text?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(run: &SoulRun, rules: &[(&str, u32, u32)]) -> GrayImage {
        let mut frame = GrayImage::new(1280, 720);
        for &(key, x, y) in rules {
            imageops::replace(&mut frame, &run.templates.0[key].image, x.into(), y.into());
        }
        frame
    }

    #[test]
    fn all_new_tasks_load_common_and_task_specific_templates() {
        let config = GlobalConfig::default();
        let common = BattleTaskSettings::default();
        let settings = InstanceSettings::default();
        for (task, expected) in [
            ("bondling", "bf_store"),
            ("evo", "evozone_fire"),
            ("goryou", "gr_fire"),
            ("raid", "lost_slot"),
            ("exploration", "e_exploration_click"),
            ("scrolls", "back_red"),
        ] {
            let run = SoulRun::with_instances(
                task,
                SougenbiStage::default(),
                30,
                &config,
                &common,
                &settings,
            )
            .unwrap()
            .unwrap();
            assert!(run.templates.0.contains_key(expected), "{task}");
            assert!(run.templates.0.contains_key("main_explore"), "{task}");
        }
    }

    #[test]
    fn raid_retreats_from_first_slot_four_times_before_fighting_normally() {
        use crate::ocr::TextLine;

        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut run = SoulRun::with_instances(
            "raid",
            SougenbiStage::default(),
            30,
            &config,
            &BattleTaskSettings::default(),
            &InstanceSettings::default(),
        )
        .unwrap()
        .unwrap();
        let list = draw(
            &run,
            &[
                ("rr_person", 1203, 236),
                ("medal_5", 240, 198),
                ("medal_1", 570, 190),
            ],
        );
        let selected = draw(&run, &[("rr_person", 1203, 236), ("fire", 380, 220)]);
        let battle = draw(
            &run,
            &[("raid_battle_info_11", 295, 16), ("raid_exit_11", 20, 18)],
        );
        let confirm = draw(&run, &[("ui_confirm_samll", 570, 400)]);
        let defeat = draw(&run, &[("false", 413, 124)]);
        let higher_medal_elsewhere = draw(
            &run,
            &[
                ("rr_person", 1203, 236),
                ("medal_1", 240, 198),
                ("medal_5", 570, 190),
            ],
        );
        let mut tickets = |_: &RgbImage, _: ReadMode| {
            Ok(vec![TextLine {
                text: "10/30".into(),
                center: Point { x: 40, y: 20 },
            }])
        };
        assert!(matches!(
            run.step(&higher_medal_elsewhere, &costumes, &mut tickets),
            Ok(Action::Click(Point { x: 684, y: 205 }))
        ));
        run.raid.as_mut().unwrap().reset_round();
        let mut step = |frame| {
            run.next_input = Instant::now();
            run.step(frame, &costumes, &mut tickets).unwrap()
        };
        for attempt in 1..=4 {
            assert!(matches!(
                step(&list),
                Action::Click(Point { x: 347, y: 207 })
            ));
            assert!(
                matches!(step(&selected), Action::ClickWithProgress(_, message)
                if message.contains(&format!("第 {attempt}/4 次撤退")))
            );
            assert!(matches!(step(&selected), Action::Wait));
            assert!(matches!(step(&battle), Action::Click(point) if point.x < 60));
            assert!(
                matches!(step(&confirm), Action::ClickWithProgress(_, message)
                if message.contains("已点击撤退确认"))
            );
            if attempt % 2 == 0 {
                assert!(matches!(step(&defeat), Action::Click(_)));
            }
            assert!(matches!(step(&list), Action::Progress(message)
                if message.contains(&format!("已撤退 {attempt}/4 次"))));
        }
        assert!(matches!(
            step(&list),
            Action::Click(Point { x: 347, y: 207 })
        ));
        assert!(matches!(step(&selected), Action::Click(_)));
        assert!(
            matches!(step(&battle), Action::Progress(message) if message.contains("已识别开战"))
        );
        assert_eq!(run.completed, 0);
    }

    #[test]
    fn raid_win_during_retreat_ends_retreat_without_counting_a_normal_attack() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut run = SoulRun::new(
            "raid",
            SougenbiStage::default(),
            1,
            &config,
            &BattleTaskSettings::default(),
        )
        .unwrap()
        .unwrap();
        let list = draw(&run, &[("rr_person", 1203, 236), ("medal_5", 240, 198)]);
        let selected = draw(&run, &[("rr_person", 1203, 236), ("fire", 380, 220)]);
        let battle = draw(
            &run,
            &[("raid_battle_info_11", 295, 16), ("raid_exit_11", 20, 18)],
        );
        let confirm = draw(&run, &[("ui_confirm_samll", 570, 400)]);
        let victory = draw(&run, &[("win", 413, 124)]);
        let mut tickets = |_: &RgbImage, _: ReadMode| {
            Ok(vec![TextLine {
                text: "10/30".into(),
                center: Point { x: 40, y: 20 },
            }])
        };
        let mut step = |frame| {
            run.next_input = Instant::now();
            run.step(frame, &costumes, &mut tickets).unwrap()
        };

        assert!(matches!(step(&list), Action::Click(_)));
        assert!(
            matches!(step(&selected), Action::ClickWithProgress(_, message)
            if message.contains("第 1/4 次撤退"))
        );
        assert!(matches!(step(&selected), Action::Wait));
        assert!(matches!(step(&battle), Action::Click(_)));
        assert!(
            matches!(step(&confirm), Action::ClickWithProgress(_, message)
            if message.contains("撤退确认"))
        );
        assert!(matches!(step(&victory), Action::Click(_)));
        assert!(matches!(step(&list), Action::Progress(message)
            if message.contains("撤退期间战斗已获胜")
                && message.contains("不计入正常挑战次数")));

        assert_eq!(run.completed, 0);
        assert_eq!(run.phase_completed, 0);
        assert_eq!(run.wins, 0);
    }

    #[test]
    fn raid_unlocks_a_detected_frog_slot_before_challenging_it() {
        let config = GlobalConfig::default();
        let mut settings = InstanceSettings::default();
        settings.raid.common.battle.lock_team = true;
        let mut run = SoulRun::with_instances(
            "raid",
            SougenbiStage::default(),
            1,
            &config,
            &BattleTaskSettings::default(),
            &settings,
        )
        .unwrap()
        .unwrap();
        let list = draw(
            &run,
            &[
                ("rr_person", 1203, 236),
                ("frog_medal", 912, 12),
                ("medal_4", 240, 430),
            ],
        );
        let selected = draw(
            &run,
            &[
                ("rr_person", 1203, 236),
                ("fire", 380, 220),
                ("lock", 818, 579),
            ],
        );
        let unlocked = draw(
            &run,
            &[
                ("rr_person", 1203, 236),
                ("fire", 380, 220),
                ("unlock", 818, 579),
            ],
        );
        let mut read = |crop: &RgbImage, _: ReadMode| {
            let text = if crop.width() < 50 { "20" } else { "10/30" };
            Ok(vec![TextLine {
                text: text.into(),
                center: Point { x: 20, y: 20 },
            }])
        };
        let templates = &run.templates;
        let raid = run.raid.as_mut().unwrap();
        assert!(matches!(
            raid.step(&list, templates, &mut read),
            Ok(RaidAction::Input(Action::Click(_)))
        ));
        let expected_lock = templates.find(&selected, "lock").unwrap();
        assert!(matches!(
            raid.step(&selected, templates, &mut read),
            Ok(RaidAction::Input(Action::Click(point)))
                if (point.x, point.y) == (expected_lock.x, expected_lock.y)
        ));
        assert!(matches!(
            raid.step(&unlocked, templates, &mut read),
            Ok(RaidAction::Start(_))
        ));
        assert_eq!(run.completed, 0);
    }

    #[test]
    fn raid_recognizes_combat_without_the_top_battle_info_icon() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut run = SoulRun::new(
            "raid",
            SougenbiStage::default(),
            1,
            &config,
            &BattleTaskSettings::default(),
        )
        .unwrap()
        .unwrap();
        let read = |_: &RgbImage, _: ReadMode| Ok(Vec::new());
        run.battle = Battle::Starting;
        let exit_only = draw(&run, &[("exit", 10, 8)]);
        assert!(matches!(
            run.step(&exit_only, &costumes, read),
            Ok(Action::Wait)
        ));
        assert!(run.battle == Battle::Starting);
        run.deadline = Instant::now();
        let battle = draw(&run, &[("raid_exit", 14, 12), ("raid_friends", 89, 14)]);
        assert!(matches!(
            run.step(&battle, &costumes, read),
            Ok(Action::Progress(message)) if message.contains("已识别开战")
        ));
        assert!(matches!(
            run.battle,
            Battle::InProgress {
                counted: true,
                outcome: None
            }
        ));
        assert!(run.deadline > Instant::now() + Duration::from_secs(290));
        assert!(matches!(
            run.step(&battle, &costumes, read),
            Ok(Action::Wait)
        ));
    }

    #[test]
    fn replay_local_raid_error_frames() {
        let Ok(directory) = std::env::var("LLS_RAID_REPLAY") else {
            return;
        };
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut run = SoulRun::new(
            "raid",
            SougenbiStage::default(),
            1,
            &config,
            &BattleTaskSettings::default(),
        )
        .unwrap()
        .unwrap();
        for file in [
            "before-01.png",
            "before-02.png",
            "at-error.png",
            "after.png",
        ] {
            let pixels = image::open(std::path::Path::new(&directory).join(file))
                .unwrap()
                .into_rgba8();
            let frame = crate::vision::normalize(&crate::connections::PreviewImage {
                width: pixels.width() as usize,
                height: pixels.height() as usize,
                rgba: pixels.into_raw(),
            })
            .unwrap();
            let exit = RaidRun::battle_exit(&frame, &run.templates);
            assert!(exit.is_some(), "missed combat on {file}");
            assert!(exit.unwrap().x < 60, "wrong exit on {file}");
            run.battle = Battle::Starting;
            run.deadline = Instant::now();
            assert!(
                matches!(
                    run.step(&frame, &costumes, |_, _| Ok(Vec::new())),
                    Ok(Action::Progress(message)) if message.contains("已识别开战")
                ),
                "failed to enter combat on {file}"
            );
        }
    }

    #[test]
    fn orochi_counts_a_settlement_once_after_returning_to_the_dungeon() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut run = SoulRun::new(
            "soul_run",
            SougenbiStage::default(),
            1,
            &config,
            &BattleTaskSettings::default(),
        )
        .unwrap()
        .unwrap();
        let ready = draw(
            &run,
            &[("orochi_check_10", 929, 123), ("orochi_fire", 1133, 584)],
        );
        let reward = draw(&run, &[("reward", 547, 518)]);
        assert!(matches!(
            run.step(&ready, &costumes, |_, _| unreachable!()),
            Ok(Action::Click(_))
        ));
        run.next_input = Instant::now();
        assert!(matches!(
            run.step(&reward, &costumes, |_, _| unreachable!()),
            Ok(Action::Click(_))
        ));
        assert_eq!(run.completed, 0);
        run.next_input = Instant::now();
        assert!(matches!(
            run.step(&ready, &costumes, |_, _| unreachable!()),
            Ok(Action::Progress(_))
        ));
        assert!(matches!(
            run.step(&ready, &costumes, |_, _| unreachable!()),
            Ok(Action::Wait | Action::Click(_))
        ));
        assert!(matches!(
            run.finish_task(&GrayImage::new(1280, 720), true, Instant::now(), false),
            Ok(Action::Done(message)) if message.contains("共结算 1 场，胜利 1 场")
        ));
        assert_eq!((run.completed, run.wins), (1, 1));
    }

    #[test]
    fn sougenbi_does_not_click_challenge_with_zero_or_unreadable_tickets() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut run = SoulRun::new(
            "sougenbi",
            SougenbiStage::Greed,
            1,
            &config,
            &BattleTaskSettings::default(),
        )
        .unwrap()
        .unwrap();
        let ready = draw(
            &run,
            &[
                ("sougenbi_check_sougenbi", 933, 103),
                ("sougenbi_fire_greed", 1071, 641),
            ],
        );
        assert!(matches!(
            run.step(&ready, &costumes, |_, _| Ok(Vec::new())),
            Ok(Action::Wait)
        ));
        run.next_input = Instant::now();
        assert!(matches!(
            run.step(&ready, &costumes, |_, _| Ok(vec![TextLine {
                text: "0".into(),
                center: Point { x: 0, y: 0 }
            }])),
            Ok(Action::Wait)
        ));
        let exploration = draw(&run, &[("explore", 1140, 136)]);
        assert!(matches!(
            run.step(&exploration, &costumes, |_, _| Ok(Vec::new())),
            Ok(Action::Done(message)) if message.contains("门票已用完")
        ));
    }

    #[test]
    fn orochi_leader_challenges_then_counts_the_settlement_and_leaves() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let orochi = BattleTaskSettings {
            mode: TeamMode::Leader,
            invite: crate::tasks::common::invite::InviteSettings {
                friend_1: "队友".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut run = SoulRun::new("soul_run", SougenbiStage::default(), 1, &config, &orochi)
            .unwrap()
            .unwrap();
        let root =
            crate::materials::asset_directory().join("tasks/common/Component/GeneralInvite/gi");
        let mut room = GrayImage::new(1280, 720);
        for (name, x, y) in [
            ("gi_gi_in_room.png", 92, 17),
            ("gi_back_yellow.png", 19, 13),
            ("gi_fire.png", 1179, 602),
            ("gi_add_2.png", 1013, 203),
        ] {
            let template = image::open(root.join(name)).unwrap().into_luma8();
            imageops::replace(&mut room, &template, x, y);
        }
        let reward = draw(&run, &[("reward", 547, 518)]);
        let hud = draw(&run, &[("battle_info", 297, 16)]);
        let dungeon = draw(&run, &[("orochi_check_10", 929, 123)]);
        let mut step = |frame| {
            run.next_input = Instant::now();
            run.step(frame, &costumes, |_, _| Ok(Vec::new())).unwrap()
        };
        assert!(matches!(step(&room), Action::Wait));
        assert!(matches!(
            step(&room),
            Action::Click(Point { x: 1219, y: 639 })
        ));
        assert!(matches!(step(&hud), Action::Wait));
        assert!(matches!(step(&room), Action::Wait));
        assert!(matches!(step(&hud), Action::Wait));
        assert!(matches!(step(&room), Action::Wait));
        assert!(matches!(
            step(&room),
            Action::Progress(message) if message.contains("本场未计数")
        ));
        assert!(matches!(step(&room), Action::Wait));
        assert!(matches!(
            step(&room),
            Action::Click(Point { x: 1219, y: 639 })
        ));
        assert!(matches!(step(&reward), Action::Click(_)));
        assert!(matches!(step(&room), Action::Progress(_)));
        assert!(matches!(step(&room), Action::Click(Point { x: 48, y: 40 })));
        assert!(matches!(step(&dungeon), Action::Wait | Action::Click(_)));
    }

    #[test]
    fn orochi_time_limit_stops_before_starting_another_battle() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut orochi = BattleTaskSettings::default();
        orochi.dungeon.limit_count = false;
        orochi.dungeon.limit_time = true;
        orochi.dungeon.seconds = 1;
        let mut run = SoulRun::new("soul_run", SougenbiStage::default(), 1, &config, &orochi)
            .unwrap()
            .unwrap();
        let ready = draw(
            &run,
            &[("orochi_check_10", 929, 123), ("orochi_fire", 1133, 584)],
        );
        std::thread::sleep(Duration::from_secs(1));
        assert!(matches!(
            run.step(&ready, &costumes, |_, _| unreachable!()),
            Ok(Action::Wait | Action::Click(_))
        ));
        assert_eq!(run.stop_reason.as_deref(), Some("已达到设置的运行时间"));
    }

    #[test]
    fn orochi_claims_the_text_reward_before_counting_the_return() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let settings = BattleTaskSettings {
            mode: TeamMode::Member,
            ..Default::default()
        };
        let mut run = SoulRun::new("soul_run", SougenbiStage::default(), 2, &config, &settings)
            .unwrap()
            .unwrap();
        run.battle = Battle::Starting;
        run.enter_battle(None);
        let dungeon = draw(&run, &[("orochi_check_10", 929, 123)]);
        let action = run.step(&dungeon, &costumes, |_, mode| {
            assert!(matches!(mode, ReadMode::DetectLines));
            Ok(vec![
                TextLine {
                    text: "挑战完成".into(),
                    center: Point { x: 440, y: 40 },
                },
                TextLine {
                    text: "领取 奖励".into(),
                    center: Point { x: 600, y: 500 },
                },
            ])
        });
        assert!(matches!(
            action,
            Ok(Action::Click(Point { x: 780, y: 580 }))
        ));
        assert_eq!((run.completed, run.wins), (0, 0));
        run.next_input = Instant::now();
        assert!(matches!(
            run.step(&dungeon, &costumes, |_, _| Ok(Vec::new())),
            Ok(Action::Progress(message)) if message.contains("已结算 1/2 场，胜利 1 场")
        ));
    }

    #[test]
    fn orochi_member_accepts_the_invite_and_counts_a_fast_fight() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let orochi = BattleTaskSettings {
            mode: TeamMode::Member,
            ..Default::default()
        };
        let mut run = SoulRun::new("soul_run", SougenbiStage::default(), 2, &config, &orochi)
            .unwrap()
            .unwrap();
        let root =
            crate::materials::asset_directory().join("tasks/common/Component/GeneralInvite/gi");
        let mut invite = GrayImage::new(1280, 720);
        let sprite = image::open(root.join("gi_i_accept.png"))
            .unwrap()
            .into_luma8();
        imageops::replace(&mut invite, &sprite, 113, 225);
        let mut room = GrayImage::new(1280, 720);
        let sprite = image::open(root.join("gi_gi_in_room.png"))
            .unwrap()
            .into_luma8();
        imageops::replace(&mut room, &sprite, 92, 17);
        let reward = draw(&run, &[("reward", 547, 518)]);
        let hud = draw(&run, &[("battle_info", 297, 16)]);
        let mut step = |frame| {
            run.next_input = Instant::now();
            run.step(frame, &costumes, |_, _| Ok(Vec::new())).unwrap()
        };
        assert!(matches!(
            step(&invite),
            Action::Click(Point { x: 144, y: 261 })
        ));
        assert!(matches!(step(&room), Action::Wait));
        assert!(matches!(step(&hud), Action::Wait));
        assert!(matches!(step(&invite), Action::Wait));
        assert!(matches!(
            step(&invite),
            Action::Progress(message) if message.contains("本场未计数")
        ));
        assert!(matches!(
            step(&invite),
            Action::Click(Point { x: 144, y: 261 })
        ));
        assert!(matches!(step(&reward), Action::Click(_)));
        assert!(matches!(
            step(&invite),
            Action::Progress(message) if message.contains("1/2")
        ));
        assert!(matches!(
            step(&invite),
            Action::Click(Point { x: 144, y: 261 })
        ));
        assert!(matches!(step(&reward), Action::Click(_)));
        assert!(matches!(step(&room), Action::Progress(message) if message.contains("2/2")));
    }

    #[test]
    fn challenge_limits_are_task_specific_and_bondling_ignores_legacy_limits() {
        let config = GlobalConfig::default();
        let orochi = BattleTaskSettings::default();
        let mut settings = InstanceSettings::default();
        settings.migrate_repeat_count(18);
        settings.sougenbi.max_battles = Some(24);
        settings.evo.max_battles = Some(6);
        settings.goryou.max_battles = Some(12);
        settings.bondling.common.dungeon.limit_count = true;
        settings.bondling.common.dungeon.limit_time = true;
        let open = |task| {
            SoulRun::with_instances(
                task,
                SougenbiStage::default(),
                32,
                &config,
                &orochi,
                &settings,
            )
            .unwrap()
            .unwrap()
        };
        assert_eq!(open("soul_run").limit, 32);
        assert_eq!(open("sougenbi").limit, 24);
        assert_eq!(open("evo").limit, 6);
        assert_eq!(open("goryou").limit, 12);
        let mut bondling = open("bondling");
        assert_eq!(bondling.limit, u32::MAX);
        assert!(!bondling.orochi.as_ref().unwrap().config.dungeon.limit_time);
        assert_eq!(
            bondling.record_settlement(true, true, Instant::now()),
            "契灵之境 · 探查战斗已结算"
        );
    }

    #[test]
    fn bondling_stops_after_the_configured_number_of_settlements() {
        let config = GlobalConfig::default();
        let costumes = CostumeDetector::new(&config).unwrap();
        let mut settings = InstanceSettings::default();
        settings.bondling.max_battles = Some(2);
        let mut run = SoulRun::with_instances(
            "bondling",
            SougenbiStage::default(),
            18,
            &config,
            &BattleTaskSettings::default(),
            &settings,
        )
        .unwrap()
        .unwrap();

        let now = Instant::now();
        run.record_settlement(false, true, now);
        assert_eq!(run.phase_completed, 0);
        assert!(run
            .record_settlement(true, false, now)
            .ends_with("挑战进度 1/2 场"));
        assert!(run
            .record_settlement(true, true, now)
            .ends_with("挑战进度 2/2 场"));
        assert!(matches!(
            run.step(&GrayImage::new(1280, 720), &costumes, |_, _| unreachable!()),
            Ok(Action::Wait | Action::Done(_))
        ));
        assert_eq!(run.stop_reason.as_deref(), Some("已达到设置的次数"));
    }
}
