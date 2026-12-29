use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    time::{Duration, Instant},
};

use image::GrayImage;
use serde::{Deserialize, Serialize};

use super::common::{
    battle::{settlement, BattleControl, BattleSettings},
    invite::{BattleTaskSettings, ReadText},
    templates::Templates,
    Action,
};
use crate::{connections::Point, costume::CostumeDetector, global_config::GlobalConfig};

pub const AREAS: [&str; 5] = ["黑豹", "白藏主", "孔雀", "神龙", "随机"];
pub const ORDERS: [&str; 7] = [
    "精英 → 副将 → 首领",
    "精英 → 首领 → 副将",
    "副将 → 精英 → 首领",
    "副将 → 首领 → 精英",
    "首领 → 精英 → 副将",
    "首领 → 副将 → 精英",
    "随机",
];

const AREA_TITLES: [&str; 4] = ["leopard_area", "fox_area", "peacock_area", "dragon_area"];
const AREA_CARDS: [Point; 4] = [
    Point { x: 1165, y: 271 },
    Point { x: 846, y: 256 },
    Point { x: 550, y: 271 },
    Point { x: 260, y: 271 },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Enemy {
    Boss,
    General,
    Elite,
}

impl Enemy {
    fn label(self) -> &'static str {
        match self {
            Self::Boss => "首领",
            Self::General => "副将",
            Self::Elite => "精英",
        }
    }

    fn positions(self) -> &'static [Point] {
        match self {
            Self::Boss => &[Point { x: 720, y: 191 }],
            Self::General => &[Point { x: 571, y: 334 }, Point { x: 885, y: 318 }],
            Self::Elite => &[
                Point { x: 480, y: 440 },
                Point { x: 723, y: 442 },
                Point { x: 968, y: 435 },
            ],
        }
    }
}

use Enemy::{Boss, Elite, General};

const ENEMY_ORDERS: [[Enemy; 3]; 6] = [
    [Elite, General, Boss],
    [Elite, Boss, General],
    [General, Elite, Boss],
    [General, Boss, Elite],
    [Boss, Elite, General],
    [Boss, General, Elite],
];
const QUOTAS: [u8; 3] = [2, 4, 6];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AbyssSettings {
    pub area: u8,
    pub order: u8,
    pub timed_combat: bool,
    pub combat_seconds: [u32; 3],
    pub battle: BattleSettings,
}

impl Default for AbyssSettings {
    fn default() -> Self {
        Self {
            area: 0,
            order: 0,
            timed_combat: false,
            combat_seconds: [60; 3],
            battle: BattleSettings::default(),
        }
    }
}

impl AbyssSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if usize::from(self.area) >= AREAS.len() || usize::from(self.order) >= ORDERS.len() {
            return Err("狭间暗域的起始领域或挑战顺序无效");
        }
        if self.timed_combat
            && self
                .combat_seconds
                .iter()
                .any(|&s| !(1..86_400).contains(&s))
        {
            return Err("战斗时长需要介于 1 秒和 23 小时 59 分 59 秒之间");
        }
        self.battle.validate()
    }

    fn route(&self, random: &RandomState) -> (usize, [Enemy; 3]) {
        let area = match self.area {
            4 => random.hash_one("area") as usize % 4,
            area => usize::from(area),
        };
        let order = match self.order {
            6 => random.hash_one("order") as usize % ENEMY_ORDERS.len(),
            order => usize::from(order),
        };
        (area, ENEMY_ORDERS[order])
    }

    pub fn day_notice() -> Option<String> {
        let weekday = local_weekday()?;
        (!matches!(weekday, 0 | 5 | 6)).then(|| "狭间暗域在周五至周日开放。".into())
    }
}

#[cfg(windows)]
fn local_weekday() -> Option<u16> {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    let mut local = std::mem::MaybeUninit::<SYSTEMTIME>::uninit();
    // GetLocalTime initializes the supplied SYSTEMTIME.
    Some(unsafe {
        GetLocalTime(local.as_mut_ptr());
        local.assume_init().wDayOfWeek
    })
}

#[cfg(not(windows))]
fn local_weekday() -> Option<u16> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Navigate,
    Assemble,
    Report,
    StartTravel,
    Travel,
    Prepare,
    Fight,
    Retreat,
    Settle,
    ReturnHome,
}

pub struct AbyssRun {
    settings: AbyssSettings,
    rules: Templates,
    control: BattleControl,
    battle_skin: String,
    reward_skin: String,
    area: usize,
    visited: u8,
    targets: Vec<(Enemy, Point)>,
    cursor: usize,
    counts: [u8; 3],
    phase: Phase,
    deadline: Instant,
    next_input: Instant,
    attempts: u8,
    prepare_clicked_at: Option<Instant>,
    retreat_at: Instant,
    reported_assembly: bool,
    entry_failure: Option<String>,
}

impl AbyssRun {
    pub fn new(settings: AbyssSettings, config: &GlobalConfig) -> Result<Self, String> {
        settings.validate()?;
        let (area, order) = settings.route(&RandomState::new());
        let targets = order
            .into_iter()
            .flat_map(|enemy| enemy.positions().iter().map(move |&point| (enemy, point)))
            .collect();
        let mut rules = Templates::load(include_str!(
            "../../assets/tasks/common/navigation-battle-rules.json"
        ))?;
        rules.extend(include_str!("../../assets/tasks/AbyssShadows/rules.json"))?;
        rules.extend(include_str!("../../assets/tasks/common/invite-rules.json"))?;
        let control = BattleControl::new(BattleTaskSettings {
            battle: settings.battle.clone(),
            ..Default::default()
        })?;
        let now = Instant::now();
        Ok(Self {
            settings,
            rules,
            control,
            battle_skin: config
                .costume_battle
                .trim_start_matches("costume_battle_")
                .into(),
            reward_skin: config
                .costume_battle_scene
                .trim_start_matches("costume_battle_scene_")
                .into(),
            area,
            visited: 1,
            targets,
            cursor: 0,
            counts: [0; 3],
            phase: Phase::Navigate,
            deadline: now + Duration::from_secs(90),
            next_input: now,
            attempts: 0,
            prepare_clicked_at: None,
            retreat_at: now,
            reported_assembly: false,
            entry_failure: None,
        })
    }

    pub fn recover(&mut self) {
        let now = Instant::now();
        if matches!(self.phase, Phase::Fight | Phase::Retreat | Phase::Settle) {
            self.record_battle();
        }
        self.next_input = now;
        if self.phase == Phase::ReturnHome || self.counts == QUOTAS {
            self.enter(Phase::ReturnHome, now, 60);
        } else {
            self.enter(Phase::Navigate, now, 90);
        }
    }

    pub fn pause_for(&mut self, delay: Duration) {
        self.deadline += delay;
        self.retreat_at += delay;
        if let Some(clicked_at) = &mut self.prepare_clicked_at {
            *clicked_at += delay;
        }
    }

    pub fn step(
        &mut self,
        frame: &GrayImage,
        costumes: &CostumeDetector,
        read: &mut ReadText<'_>,
    ) -> Result<Action, String> {
        let now = Instant::now();
        if now < self.next_input {
            return Ok(Action::Wait);
        }
        let action = self.advance(frame, costumes, read, now)?;
        if matches!(
            action,
            Action::Click(_) | Action::ClickWithProgress(..) | Action::Drag(_, _)
        ) {
            let delay = match self.phase {
                Phase::Report => 1500,
                Phase::StartTravel => 3000,
                Phase::Navigate => 2100,
                Phase::Fight => 650,
                _ => 1200,
            };
            self.next_input = now + Duration::from_millis(delay);
        }
        Ok(action)
    }

    fn advance(
        &mut self,
        frame: &GrayImage,
        costumes: &CostumeDetector,
        read: &mut ReadText<'_>,
        now: Instant,
    ) -> Result<Action, String> {
        let find = |key| self.rules.find(frame, key);
        let report = find("abyss_map").is_some();
        let navigation = find("abyss_navigation");
        let back = find("back");

        if now >= self.deadline && self.phase != Phase::Travel {
            let area = AREAS[self.area];
            let screen = match self.phase {
                Phase::Navigate => "进入领域",
                Phase::Assemble => "等待集结",
                Phase::Report => "打开战报",
                Phase::StartTravel => "确认前往目标",
                Phase::Prepare if self.prepare_clicked_at.is_some() => "确认开战",
                Phase::Prepare => "等待准备界面",
                Phase::Fight if self.settings.timed_combat => "计时结束后识别退出按钮",
                Phase::Fight => "识别战斗退出按钮",
                Phase::Retreat => "撤退后尚未返回暗域",
                Phase::Settle => "战斗结算后尚未返回暗域",
                Phase::ReturnHome => "返回庭院",
                Phase::Travel => unreachable!(),
            };
            return Err(format!("狭间暗域 · {area} · {screen}超时"));
        }

        match self.phase {
            Phase::Navigate => {
                let courtyard = costumes.is_courtyard(frame);
                if report {
                    return Ok(click(find("abyss_map_exit")));
                }
                if navigation.is_some() {
                    if find(AREA_TITLES[self.area]).is_some() {
                        self.enter(Phase::Assemble, now, 1800);
                        return Ok(Action::Progress(format!("进入{}暗域", AREAS[self.area])));
                    }
                    return Ok(click(find("change_area")));
                }
                if [
                    "abyss_dragon",
                    "abyss_peacock",
                    "abyss_fox",
                    "abyss_leopard",
                ]
                .iter()
                .any(|key| find(key).is_some())
                {
                    if self.attempts == 3 {
                        let reason = format!("未能进入{}暗域", AREAS[self.area]);
                        self.entry_failure = Some(reason.clone());
                        self.enter(Phase::ReturnHome, now, 60);
                        return Ok(Action::Progress(reason));
                    }
                    self.attempts += 1;
                    return Ok(Action::Click(AREA_CARDS[self.area]));
                }
                if let Some(point) = find("abyss_shadows").or_else(|| find("plant_tree_close")) {
                    return Ok(Action::Click(point));
                }
                if let Some(point) = find("ryou_shenshe")
                    .or_else(|| find("check_guild").and_then(|_| find("guild_to_shrin")))
                {
                    return Ok(Action::Click(point));
                }
                if find("check_shrin").is_some() {
                    return Ok(Action::Drag(
                        Point { x: 783, y: 428 },
                        Point { x: 789, y: 217 },
                    ));
                }
                if courtyard {
                    return Ok(click(find("main_goto_guild").or_else(|| {
                        self.rules
                            .find_in(frame, "main_goto_guild", [300, 525, 700, 195])
                    })));
                }
                Ok(click(back))
            }
            Phase::Assemble => {
                if find("wait_to_start").is_some() {
                    if !self.reported_assembly {
                        self.reported_assembly = true;
                        return Ok(Action::Progress(format!(
                            "{}暗域 · 集结中，等待开放挑战",
                            AREAS[self.area]
                        )));
                    }
                } else if report || navigation.is_some() {
                    self.enter(Phase::Report, now, 45);
                    return Ok(Action::Progress(format!(
                        "{}暗域 · 开始从战报寻找目标",
                        AREAS[self.area]
                    )));
                }
                Ok(Action::Wait)
            }
            Phase::Report => {
                while self.cursor < self.targets.len()
                    && self.counts[self.targets[self.cursor].0 as usize]
                        >= QUOTAS[self.targets[self.cursor].0 as usize]
                {
                    self.cursor += 1;
                }
                if self.counts == QUOTAS || self.cursor == self.targets.len() {
                    if self.counts == QUOTAS || self.visited == 4 {
                        self.enter(Phase::ReturnHome, now, 60);
                    } else {
                        self.visited += 1;
                        self.area = (self.area + 1) % 4;
                        self.cursor = 0;
                        self.enter(Phase::Navigate, now, 90);
                    }
                    return Ok(Action::Wait);
                }
                if self.attempts > 0 {
                    if let Some(point) = find("ensure_button") {
                        return Ok(Action::Click(point));
                    }
                    if let Some(point) = find("abyss_goto_enemy") {
                        self.enter(Phase::StartTravel, now, 45);
                        return Ok(Action::Click(point));
                    }
                }
                if !report {
                    return Ok(click(navigation));
                }
                if self.attempts == 3 {
                    self.skip_target(now);
                    return Ok(Action::Progress("战报中未找到可挑战的目标，跳过".into()));
                }
                self.attempts += 1;
                Ok(Action::Click(self.targets[self.cursor].1))
            }
            Phase::StartTravel | Phase::Travel => {
                let starting = self.phase == Phase::StartTravel;
                let expired = now >= self.deadline;
                let confirm = find("ensure_button");
                if let Some(point) = confirm.filter(|_| !expired) {
                    if !starting {
                        self.enter(Phase::StartTravel, now, 45);
                    }
                    return Ok(Action::Click(point));
                }
                if starting {
                    if let Some(point) = find("abyss_goto_enemy") {
                        return Ok(Action::Click(point));
                    }
                }
                if let Some(point) = find("abyss_fire").filter(|_| confirm.is_none()) {
                    self.control.reset_battle();
                    self.enter(Phase::Prepare, now, 45);
                    return Ok(Action::Click(point));
                }
                if starting {
                    self.enter(Phase::Travel, now, 20);
                } else if expired {
                    self.enter(Phase::Report, now, 45);
                    let Point { x, y } = self.targets[self.cursor].1;
                    return Ok(Action::Progress(format!(
                        "狭间暗域 · 等待挑战按钮超时（20 秒），返回战报重试目标 ({x}, {y})"
                    )));
                }
                Ok(Action::Wait)
            }
            Phase::Prepare | Phase::Fight | Phase::Retreat | Phase::Settle => {
                self.battle_step(frame, read, now, navigation.is_some() || report)
            }
            Phase::ReturnHome => {
                if costumes.is_courtyard(frame) {
                    if let Some(reason) = &self.entry_failure {
                        return Err(reason.clone());
                    }
                    return Ok(Action::Done(self.summary()));
                }
                Ok(click(find("abyss_map_exit").or(back)))
            }
        }
    }

    fn battle_step(
        &mut self,
        frame: &GrayImage,
        read: &mut ReadText<'_>,
        now: Instant,
        in_area: bool,
    ) -> Result<Action, String> {
        let find = |key| self.rules.find(frame, key);
        let themed = |key| self.rules.themed(frame, key, &self.battle_skin);
        if let Some((point, _)) = settlement(
            &self.rules,
            frame,
            &self.battle_skin,
            &self.reward_skin,
            Some(&self.control),
        ) {
            if self.phase != Phase::Settle {
                self.enter(Phase::Settle, now, 45);
            }
            return Ok(Action::Click(point));
        }
        if in_area && matches!(self.phase, Phase::Fight | Phase::Retreat | Phase::Settle) {
            let target = self.targets[self.cursor].0.label();
            self.record_battle();
            self.enter(Phase::Report, now, 45);
            return Ok(Action::Progress(format!(
                "{} · {target}战斗结束，已返回暗域",
                self.summary()
            )));
        }
        let exit = (!in_area)
            .then(|| themed("exit").or_else(|| self.rules.find_in(frame, "exit", [0, 0, 92, 86])))
            .flatten();
        let hud = themed("battle_info").is_some() || self.control.battle_hud(frame);
        if self.phase == Phase::Prepare {
            if let Some(point) = find("ensure_button") {
                self.prepare_clicked_at = None;
                return Ok(Action::Click(point));
            }
            if !hud && exit.is_none() {
                let ready = find("equipping");
                if let Some(point) = self.control.prepare_with(frame, ready) {
                    // Only an actual ready click can confirm entry when the button disappears.
                    self.prepare_clicked_at = self
                        .control
                        .prepare_button(frame)
                        .or(ready)
                        .filter(|ready| (ready.x, ready.y) == (point.x, point.y))
                        .map(|_| now);
                    return Ok(Action::Click(point));
                }
                let challenge = find("abyss_fire");
                if in_area || challenge.is_some() {
                    self.prepare_clicked_at = None;
                    return Ok(click(challenge));
                }
                if !self
                    .prepare_clicked_at
                    .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(4))
                {
                    return Ok(Action::Wait);
                }
            }
            let kind = self.targets[self.cursor].0;
            let seconds = if self.settings.timed_combat {
                self.settings.combat_seconds[kind as usize]
            } else {
                0
            };
            self.retreat_at = now + Duration::from_secs(seconds.into());
            self.enter(Phase::Fight, now, u64::from(seconds) + 45);
            let evidence = if hud || exit.is_some() {
                "识别到战斗界面"
            } else {
                "准备按钮已消失"
            };
            let target = kind.label();
            let timing = if self.settings.timed_combat {
                format!("开始计时 {seconds} 秒")
            } else {
                "准备撤退".into()
            };
            return Ok(Action::Progress(format!(
                "狭间暗域 · {target} · {evidence}，{timing}"
            )));
        }
        if self.phase == Phase::Fight && now < self.retreat_at {
            return if hud || exit.is_some() {
                self.control.battle_input(frame, now, read)
            } else {
                Ok(Action::Wait)
            };
        }
        if self.phase == Phase::Fight {
            if let Some(point) = exit {
                self.enter(Phase::Retreat, now, 45);
                let kind = self.targets[self.cursor].0;
                let target = kind.label();
                let message = if self.settings.timed_combat {
                    let seconds = self.settings.combat_seconds[kind as usize];
                    format!("狭间暗域 · {target}战斗已达 {seconds} 秒，点击退出")
                } else {
                    format!("狭间暗域 · {target} · 点击退出")
                };
                return Ok(Action::ClickWithProgress(point, message));
            }
        } else if self.phase == Phase::Retreat {
            let confirm = find("ui_confirm")
                .or_else(|| find("ui_confirm_small"))
                .or_else(|| find("ensure_button"));
            if let Some(point) = confirm {
                return Ok(Action::ClickWithProgress(
                    point,
                    "狭间暗域 · 确认撤退".into(),
                ));
            }
            return Ok(click(exit));
        } else if self.phase == Phase::Settle {
            return Ok(click(
                find("ui_confirm")
                    .or_else(|| find("ensure_button"))
                    .or(exit),
            ));
        }
        Ok(Action::Wait)
    }

    fn record_battle(&mut self) {
        let kind = self.targets[self.cursor].0;
        self.counts[kind as usize] += 1;
        self.cursor += 1;
    }

    fn skip_target(&mut self, now: Instant) {
        self.cursor += 1;
        self.enter(Phase::Report, now, 45);
    }

    fn enter(&mut self, phase: Phase, now: Instant, seconds: u64) {
        self.phase = phase;
        self.deadline = now + Duration::from_secs(seconds);
        self.attempts = 0;
        self.prepare_clicked_at = None;
        self.reported_assembly = false;
    }

    fn summary(&self) -> String {
        let [boss, general, elite] = self.counts;
        format!("狭间暗域 · 首领 {boss}/2 · 副将 {general}/4 · 精英 {elite}/6")
    }
}

fn click(point: Option<Point>) -> Action {
    point.map_or(Action::Wait, Action::Click)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{imageops, RgbImage};

    fn run() -> (AbyssRun, CostumeDetector) {
        let config = GlobalConfig::default();
        (
            AbyssRun::new(AbyssSettings::default(), &config).unwrap(),
            CostumeDetector::new(&config).unwrap(),
        )
    }

    fn draw(run: &AbyssRun, sprites: &[(&str, i64, i64)]) -> GrayImage {
        let mut frame = GrayImage::new(1280, 720);
        for &(key, x, y) in sprites {
            imageops::replace(&mut frame, &run.rules.0[key].image, x, y);
        }
        frame
    }

    #[test]
    fn loads_assets_and_waits_for_assembly_before_opening_the_report() {
        let (mut run, costumes) = run();
        let now = Instant::now();
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        let shrine = draw(&run, &[("abyss_shadows", 711, 489)]);
        assert!(matches!(
            run.advance(&shrine, &costumes, &mut read, now),
            Ok(Action::Click(Point { x: 764, y: 508 }))
        ));
        let picker = draw(&run, &[("abyss_dragon", 227, 211)]);
        assert!(matches!(
            run.advance(&picker, &costumes, &mut read, now),
            Ok(Action::Click(Point { x: 1165, y: 271 }))
        ));
        let area = [("abyss_navigation", 1200, 372), ("leopard_area", 589, 13)];
        let ready = draw(&run, &area);
        let assembling = draw(&run, &[&area[..], &[("wait_to_start", 588, 64)]].concat());
        run.advance(&assembling, &costumes, &mut read, now).unwrap();
        assert_eq!(run.phase, Phase::Assemble);
        assert!(matches!(
            run.advance(&assembling, &costumes, &mut read, now),
            Ok(Action::Progress(message)) if message.contains("集结中")
        ));
        assert_eq!(run.phase, Phase::Assemble);
        run.advance(&ready, &costumes, &mut read, now).unwrap();
        assert_eq!(run.phase, Phase::Report);
        assert!(matches!(
            run.advance(&ready, &costumes, &mut read, now),
            Ok(Action::Click(Point { x: 1225, y: 394 }))
        ));
    }

    #[test]
    fn continues_from_a_report_without_the_navigation_button() {
        let (mut run, costumes) = run();
        let now = Instant::now();
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        let report = draw(&run, &[("abyss_map", 306, 147)]);
        let goto = draw(&run, &[("abyss_goto_enemy", 1120, 610)]);
        let fire = draw(&run, &[("abyss_fire", 1121, 605)]);
        run.enter(Phase::Assemble, now, 1800);
        assert!(matches!(
            run.advance(&report, &costumes, &mut read, now),
            Ok(Action::Progress(_))
        ));
        assert!(matches!(
            run.advance(&report, &costumes, &mut read, now),
            Ok(Action::Click(Point { x: 480, y: 440 }))
        ));
        assert!(matches!(
            run.advance(&goto, &costumes, &mut read, now),
            Ok(Action::Click(_))
        ));
        assert_eq!(run.phase, Phase::StartTravel);
        assert!(matches!(
            run.advance(&goto, &costumes, &mut read, now),
            Ok(Action::Click(_))
        ));
        assert!(matches!(
            run.advance(&fire, &costumes, &mut read, now),
            Ok(Action::Click(_))
        ));
        assert_eq!(run.phase, Phase::Prepare);
    }

    #[test]
    fn waits_for_cross_region_confirmation_before_starting_the_travel_timeout() {
        let (mut run, costumes) = run();
        let now = Instant::now();
        let confirm = draw(
            &run,
            &[("ensure_button", 672, 405), ("abyss_goto_enemy", 1120, 610)],
        );
        let blank = GrayImage::new(1280, 720);
        let fire = draw(&run, &[("abyss_fire", 1121, 605)]);
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        run.enter(Phase::StartTravel, now, 45);
        let confirmation_time = now + Duration::from_secs(21);
        let expected = run.rules.find(&confirm, "ensure_button").unwrap();
        assert!(matches!(
            run.advance(&confirm, &costumes, &mut read, confirmation_time),
            Ok(Action::Click(point)) if (point.x, point.y) == (expected.x, expected.y)
        ));
        assert_eq!(run.phase, Phase::StartTravel);
        let travel_start = confirmation_time + Duration::from_secs(3);
        assert!(matches!(
            run.advance(&blank, &costumes, &mut read, travel_start),
            Ok(Action::Wait)
        ));
        assert_eq!(run.phase, Phase::Travel);
        assert_eq!(run.deadline, travel_start + Duration::from_secs(20));
        assert!(matches!(
            run.advance(
                &blank,
                &costumes,
                &mut read,
                run.deadline - Duration::from_millis(1)
            ),
            Ok(Action::Wait)
        ));
        assert!(matches!(
            run.advance(&fire, &costumes, &mut read, run.deadline),
            Ok(Action::Click(_))
        ));
        assert_eq!(run.phase, Phase::Prepare);
    }

    #[test]
    fn repeatedly_reopens_the_report_for_the_same_target_after_travel_times_out() {
        let (mut run, costumes) = run();
        let start = Instant::now();
        let blank = GrayImage::new(1280, 720);
        let navigation = draw(&run, &[("abyss_navigation", 1200, 372)]);
        let report = draw(&run, &[("abyss_map", 306, 147)]);
        let goto = draw(&run, &[("abyss_goto_enemy", 1120, 610)]);
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        run.enter(Phase::Travel, start, 20);
        let target = run.targets[0].1;
        for _ in 0..4 {
            let now = run.deadline;
            assert!(matches!(
                run.advance(&blank, &costumes, &mut read, now),
                Ok(Action::Progress(message)) if message.contains("返回战报重试")
            ));
            assert_eq!(run.cursor, 0);
            assert_eq!(run.phase, Phase::Report);
            assert!(matches!(
                run.advance(&navigation, &costumes, &mut read, now),
                Ok(Action::Click(Point { x: 1225, y: 394 }))
            ));
            for _ in 0..3 {
                assert!(matches!(
                    run.advance(&report, &costumes, &mut read, now),
                    Ok(Action::Click(point)) if (point.x, point.y) == (target.x, target.y)
                ));
            }
            assert!(matches!(
                run.advance(&goto, &costumes, &mut read, now),
                Ok(Action::Click(_))
            ));
            assert_eq!(run.phase, Phase::StartTravel);
            run.advance(&blank, &costumes, &mut read, now + Duration::from_secs(3))
                .unwrap();
            assert_eq!(run.phase, Phase::Travel);
        }
    }

    #[test]
    fn skips_a_missing_enemy_and_stops_after_four_regions() {
        let (mut run, costumes) = run();
        let now = Instant::now();
        let report = draw(&run, &[("abyss_map", 306, 147)]);
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        run.enter(Phase::Report, now, 45);
        for _ in 0..3 {
            assert!(matches!(
                run.advance(&report, &costumes, &mut read, now),
                Ok(Action::Click(Point { x: 480, y: 440 }))
            ));
        }
        assert!(matches!(
            run.advance(&report, &costumes, &mut read, now),
            Ok(Action::Progress(_))
        ));
        assert_eq!(run.cursor, 1);
        assert_eq!(run.counts, [0; 3]);

        for expected in [1, 2, 3] {
            run.cursor = run.targets.len();
            run.enter(Phase::Report, now, 45);
            run.advance(&report, &costumes, &mut read, now).unwrap();
            assert_eq!(run.area, expected);
            assert_eq!(run.phase, Phase::Navigate);
        }
        run.cursor = run.targets.len();
        run.enter(Phase::Report, now, 45);
        run.advance(&report, &costumes, &mut read, now).unwrap();
        assert_eq!(run.phase, Phase::ReturnHome);
    }

    #[test]
    fn starts_combat_after_ready_disappears_even_without_a_detected_hud() {
        let (mut run, costumes) = run();
        let now = Instant::now();
        let blank = GrayImage::new(1280, 720);
        let ready = draw(&run, &[("equipping", 1126, 545)]);
        let exit = draw(&run, &[("exit", 35, 31)]);
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        run.enter(Phase::Prepare, now, 45);
        let later = now + Duration::from_secs(5);
        assert!(matches!(
            run.advance(&blank, &costumes, &mut read, later),
            Ok(Action::Wait)
        ));
        assert!(matches!(
            run.advance(&ready, &costumes, &mut read, later),
            Ok(Action::Click(_))
        ));
        assert!(matches!(
            run.advance(&blank, &costumes, &mut read, later + Duration::from_secs(3)),
            Ok(Action::Wait)
        ));
        assert!(matches!(
            run.advance(&blank, &costumes, &mut read, later + Duration::from_secs(4)),
            Ok(Action::Progress(message)) if message.contains("准备按钮已消失")
        ));
        assert_eq!(run.phase, Phase::Fight);
        assert!(matches!(
            run.advance(&exit, &costumes, &mut read, later + Duration::from_secs(5)),
            Ok(Action::ClickWithProgress(..))
        ));
        assert_eq!(run.phase, Phase::Retreat);
    }

    #[test]
    fn holds_timed_combat_then_retreats_and_counts_each_battle_once() {
        let (mut run, costumes) = run();
        run.settings.timed_combat = true;
        run.settings.combat_seconds = [60, 40, 25];
        run.battle_skin = "11".into();
        let now = Instant::now();
        let battle = draw(&run, &[("exit_11", 20, 18)]);
        let confirm = draw(&run, &[("ui_confirm_small", 624, 403)]);
        let report = draw(&run, &[("abyss_map", 306, 147)]);
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        run.enter(Phase::Prepare, now, 45);
        assert!(matches!(
            run.advance(&battle, &costumes, &mut read, now),
            Ok(Action::Progress(message)) if message.contains("精英") && message.contains("25 秒")
        ));
        assert_eq!(run.phase, Phase::Fight);
        assert!(matches!(
            run.advance(
                &battle,
                &costumes,
                &mut read,
                now + Duration::from_millis(24_999)
            ),
            Ok(Action::Wait)
        ));
        let due = now + Duration::from_secs(25);
        let exit_point = run.rules.find(&battle, "exit_11").unwrap();
        assert!(matches!(
            run.advance(&battle, &costumes, &mut read, due),
            Ok(Action::ClickWithProgress(point, message))
                if (point.x, point.y) == (exit_point.x, exit_point.y) && message.contains("点击退出")
        ));
        assert_eq!(run.phase, Phase::Retreat);
        assert_eq!(run.counts, [0; 3]);
        let confirm_point = run.rules.find(&confirm, "ui_confirm_small").unwrap();
        assert!(matches!(
            run.advance(&confirm, &costumes, &mut read, due + Duration::from_secs(1)),
            Ok(Action::ClickWithProgress(point, message))
                if (point.x, point.y) == (confirm_point.x, confirm_point.y) && message.contains("确认撤退")
        ));
        assert!(matches!(
            run.advance(&report, &costumes, &mut read, due + Duration::from_secs(2)),
            Ok(Action::Progress(message)) if message.contains("已返回暗域")
        ));
        assert_eq!(run.counts, [0, 0, 1]);
        run.recover();
        assert_eq!(run.counts, [0, 0, 1]);

        run.enter(Phase::Prepare, now, 45);
        run.battle_step(&battle, &mut read, now, false).unwrap();
        run.recover();
        run.recover();
        assert_eq!(run.counts, [0, 0, 2]);
    }
}
