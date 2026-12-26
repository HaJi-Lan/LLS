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
    recognition::{counter_text, lock_toggle, number},
    templates::Templates,
    Action,
};
use crate::{connections::Point, costume::CostumeDetector, global_config::GlobalConfig};

const CHALLENGE: [u32; 4] = [1123, 570, 106, 100];
const PASS_COUNT: [u32; 4] = [1174, 11, 62, 44];
const AP_COUNT: [u32; 4] = [777, 12, 83, 45];
const BOSS_STAMINA: [u32; 4] = [1155, 12, 82, 44];
const BOSS_PROGRESS: [u32; 4] = [1110, 637, 145, 50];
const BOSS_BATTLE_SECONDS: u64 = 180;
const BOSS_RESULT_GRACE_SECONDS: u64 = 15;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClimbSettings {
    pub enable_pass: bool,
    pub enable_ap: bool,
    pub enable_boss: bool,
    pub pass_limit: u32,
    pub ap_limit: u32,
    pub boss_limit: u32,
    pub time_limit_seconds: Option<u32>,
    pub ap_first: bool,
    pub random_input: bool,
    pub random_pause: bool,
}

impl Default for ClimbSettings {
    fn default() -> Self {
        Self {
            enable_pass: true,
            enable_ap: true,
            enable_boss: false,
            pass_limit: 50,
            ap_limit: 300,
            boss_limit: 50,
            time_limit_seconds: None,
            ap_first: false,
            random_input: false,
            random_pause: false,
        }
    }
}

impl ClimbSettings {
    fn modes(&self) -> impl Iterator<Item = (Mode, u32)> {
        let mut ordered = [
            (self.enable_pass, Mode::Pass, self.pass_limit),
            (self.enable_ap, Mode::Ap, self.ap_limit),
            (self.enable_boss, Mode::Boss, self.boss_limit),
        ];
        if self.ap_first {
            ordered.swap(0, 1);
        }
        ordered
            .into_iter()
            .filter_map(|(enabled, mode, limit)| enabled.then_some((mode, limit)))
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.modes().next().is_none() {
            return Err("请至少开启一种爬塔模式");
        }
        if self.modes().any(|(_, limit)| limit > 9999) {
            return Err("爬塔次数需要介于 0 和 9999 之间");
        }
        if self
            .time_limit_seconds
            .is_some_and(|seconds| !(1..=86_400).contains(&seconds))
        {
            return Err("爬塔总时长需要介于 1 和 86400 秒之间");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Pass,
    Ap,
    Boss,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Pass => "门票爬塔",
            Self::Ap => "体力爬塔",
            Self::Boss => "偿还之夜",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Navigate,
    Starting,
    Fighting,
    Settling,
}

pub struct ClimbRun {
    rules: Templates,
    control: BattleControl,
    battle_skin: String,
    reward_skin: String,
    modes: Vec<(Mode, u32)>,
    completed: Vec<u32>,
    index: usize,
    phase: Phase,
    outcome: Option<bool>,
    boss_grace_reported: bool,
    run_deadline: Option<Instant>,
    deadline: Instant,
    next_input: Instant,
    next_ocr: Instant,
    nodes: u32,
    random_pause: bool,
    pause_checked: bool,
    random: RandomState,
}

impl ClimbRun {
    pub fn new(settings: &ClimbSettings, config: &GlobalConfig) -> Result<Self, String> {
        settings.validate()?;
        let modes: Vec<_> = settings.modes().filter(|&(_, limit)| limit != 0).collect();
        let completed = vec![0; modes.len()];
        let mut rules = Templates::load(include_str!(
            "../../assets/tasks/common/navigation-battle-rules.json"
        ))?;
        rules.extend(include_str!("../../assets/tasks/common/invite-rules.json"))?;
        rules.extend(include_str!(
            "../../assets/tasks/ActivityShikigami/rules.json"
        ))?;
        let control = BattleControl::new(BattleTaskSettings {
            battle: BattleSettings {
                random_input: settings.random_input,
                ..BattleSettings::default()
            },
            ..BattleTaskSettings::default()
        })?;
        let now = Instant::now();
        Ok(Self {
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
            modes,
            completed,
            index: 0,
            phase: Phase::Navigate,
            outcome: None,
            boss_grace_reported: false,
            run_deadline: settings
                .time_limit_seconds
                .map(|seconds| now + Duration::from_secs(seconds.into())),
            deadline: now + Duration::from_secs(90),
            next_input: now,
            next_ocr: now,
            nodes: 0,
            random_pause: settings.random_pause,
            pause_checked: false,
            random: RandomState::new(),
        })
    }

    pub fn recover(&mut self) {
        let now = Instant::now();
        self.enter(Phase::Navigate, now, 90);
        self.next_input = now;
        self.next_ocr = now;
        self.pause_checked = false;
        self.control.reset_battle();
    }

    pub fn pause_for(&mut self, duration: Duration) {
        self.deadline += duration;
        if let Some(deadline) = &mut self.run_deadline {
            *deadline += duration;
        }
        self.next_input += duration;
        self.next_ocr += duration;
    }

    fn enter(&mut self, phase: Phase, now: Instant, seconds: u64) {
        self.phase = phase;
        if matches!(phase, Phase::Navigate | Phase::Starting) {
            self.outcome = None;
            self.boss_grace_reported = false;
        }
        self.deadline = now + Duration::from_secs(seconds);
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
        let action = self.advance(frame, costumes.is_courtyard(frame), read, now)?;
        if matches!(action, Action::Click(_) | Action::Drag(_, _)) {
            let delay = if self.phase == Phase::Fighting {
                400
            } else {
                1050
            };
            self.next_input = now + Duration::from_millis(delay);
        }
        Ok(action)
    }

    fn advance(
        &mut self,
        frame: &GrayImage,
        courtyard: bool,
        read: &mut ReadText<'_>,
        now: Instant,
    ) -> Result<Action, String> {
        let mode = self.modes.get(self.index).map(|&(mode, _)| mode);
        if mode.is_some()
            && self.phase == Phase::Navigate
            && self.run_deadline.is_some_and(|deadline| now >= deadline)
        {
            self.index = self.modes.len();
            self.enter(Phase::Navigate, now, 90);
            return Ok(Action::Progress(
                "当期爬塔 · 已达到总时长上限，返回庭院".into(),
            ));
        }
        if now >= self.deadline {
            if mode == Some(Mode::Boss) && matches!(self.phase, Phase::Starting | Phase::Fighting) {
                return Err("偿还之夜 · 战斗已达 180 秒，额外等待 15 秒仍未检测到结算".into());
            }
            let label = mode.map_or("返回庭院", Mode::label);
            return Err(format!("当期爬塔 · {label} · 等待页面或战斗超时"));
        }

        let found = |key| self.rules.find(frame, key);
        let boss_result = (mode == Some(Mode::Boss) && found("boss_climb_result").is_some())
            .then_some((Point { x: 768, y: 647 }, Some(true)));
        if let Some((point, outcome)) = boss_result.or_else(|| {
            settlement(
                &self.rules,
                frame,
                &self.battle_skin,
                &self.reward_skin,
                Some(&self.control),
            )
        }) {
            if self.phase != Phase::Navigate && outcome.is_some() {
                self.outcome = outcome;
            }
            if self.phase == Phase::Fighting || (self.phase == Phase::Starting && outcome.is_some())
            {
                self.enter(Phase::Settling, now, 45);
            }
            return Ok(Action::Click(point));
        }
        if mode == Some(Mode::Boss)
            && matches!(self.phase, Phase::Starting | Phase::Fighting)
            && now + Duration::from_secs(BOSS_RESULT_GRACE_SECONDS) >= self.deadline
            && !self.boss_grace_reported
        {
            self.boss_grace_reported = true;
            return Ok(Action::Progress(
                "偿还之夜 · 战斗已达 180 秒，等待结算".into(),
            ));
        }

        let hud = self.control.battle_hud(frame)
            || self
                .rules
                .themed(frame, "battle_info", &self.battle_skin)
                .is_some();
        if hud {
            if self.phase == Phase::Starting {
                if mode == Some(Mode::Boss) {
                    self.phase = Phase::Fighting;
                } else {
                    self.enter(Phase::Fighting, now, 300);
                }
            }
            return if self.phase == Phase::Fighting {
                self.control.battle_input(frame, now, read)
            } else {
                Ok(Action::Wait)
            };
        }
        if let Some(point) = found("ui_confirm_small")
            .or_else(|| found("ui_confirm"))
            .or_else(|| found("ui_ignore"))
        {
            return Ok(Action::Click(point));
        }
        if self.phase == Phase::Starting {
            if let Some(point) = self.control.prepare(frame) {
                return Ok(Action::Click(point));
            }
        }

        let Some(mode) = mode else {
            return Ok(if courtyard {
                let summary = self
                    .modes
                    .iter()
                    .zip(&self.completed)
                    .map(|(&(mode, _), count)| format!("{} {count} 次", mode.label()))
                    .collect::<Vec<_>>()
                    .join("，");
                Action::Done(format!("当期爬塔完成 · {summary}"))
            } else {
                self.back(frame)
            });
        };
        let ap_entry = found("to_battle_main");
        let boss_entry = found("boss_climb_entry");
        let hub = ap_entry.is_some() || boss_entry.is_some();
        let map = found("pass_map").is_some();
        let boss_page = found("boss_climb_title").is_some();
        let pass_icon = found("score_ticket").is_some();
        let ap_icon = found("stamina_ticket").is_some();
        let lock_visible = found("lock").is_some() || found("unlock").is_some();
        let challenge = if boss_page && now >= self.next_ocr {
            self.next_ocr = now + Duration::from_secs(1);
            found("boss_climb_challenge")
        } else if !hub
            && !map
            && !courtyard
            && (pass_icon || ap_icon || lock_visible)
            && now >= self.next_ocr
        {
            self.next_ocr = now + Duration::from_secs(1);
            counter_text(frame, CHALLENGE, read)?
                .filter(|text| text.contains("挑战"))
                .map(|_| Point { x: 1176, y: 622 })
        } else {
            None
        };
        let page_mode = if boss_page {
            Some(Mode::Boss)
        } else if pass_icon && (lock_visible || challenge.is_some()) {
            Some(Mode::Pass)
        } else if (ap_icon && lock_visible) || (challenge.is_some() && !pass_icon) {
            Some(Mode::Ap)
        } else {
            None
        };
        if matches!(self.phase, Phase::Fighting | Phase::Settling) {
            if page_mode.is_some() || map || hub {
                let outcome = self.outcome;
                if outcome == Some(true) {
                    self.completed[self.index] += 1;
                }
                self.enter(Phase::Navigate, now, 75);
                self.pause_checked = false;
                if outcome != Some(true) {
                    let reason = if outcome == Some(false) {
                        "战斗失败"
                    } else {
                        "未确认战斗结果"
                    };
                    return Ok(Action::Progress(format!(
                        "{} · {reason}，本场未计数",
                        mode.label()
                    )));
                }
                let count = self.completed[self.index];
                let limit = self.modes[self.index].1;
                if count >= limit {
                    return Ok(self.finish_mode(now, "已达到次数上限"));
                }
                return Ok(Action::Progress(format!(
                    "{} · {count}/{limit} 次",
                    mode.label()
                )));
            }
            return Ok(Action::Wait);
        }
        if let Some(page_mode) = page_mode {
            if page_mode != mode {
                return Ok(self.back(frame));
            }
            let Some(challenge) = challenge else {
                return Ok(Action::Wait);
            };
            let (roi, required) = match mode {
                Mode::Pass => (PASS_COUNT, 1),
                Mode::Ap => (AP_COUNT, 1),
                Mode::Boss => (BOSS_STAMINA, 12),
            };
            if mode == Mode::Boss
                && counter_text(frame, BOSS_PROGRESS, read)?
                    .as_deref()
                    .is_some_and(boss_daily_limit)
            {
                return Ok(self.finish_mode(now, "已达到每日 200 次上限"));
            }
            let Some(balance) = number(frame, roi, false, read)? else {
                self.next_ocr = now + Duration::from_secs(1);
                return Ok(Action::Wait);
            };
            if balance < required {
                return Ok(self.finish_mode(now, "剩余门票或体力不足"));
            }
            if let Some(point) = lock_toggle(&self.rules, frame, true, "lock", "unlock") {
                return Ok(Action::Click(point));
            }
            if self.phase == Phase::Navigate {
                if self.random_pause && !self.pause_checked {
                    self.pause_checked = true;
                    let sample = self
                        .random
                        .hash_one((self.index, self.completed[self.index]));
                    if sample.is_multiple_of(5) {
                        self.next_input = now + Duration::from_secs(2 + (sample >> 8) % 4);
                        return Ok(Action::Wait);
                    }
                }
                self.control.reset_battle();
                let seconds = if mode == Mode::Boss {
                    BOSS_BATTLE_SECONDS + BOSS_RESULT_GRACE_SECONDS
                } else {
                    30
                };
                self.enter(Phase::Starting, now, seconds);
            }
            return Ok(Action::Click(challenge));
        }
        if self.phase == Phase::Starting {
            return Ok(Action::Wait);
        }
        if courtyard {
            return Ok(found("shi").map_or(Action::Wait, Action::Click));
        }
        if map && mode == Mode::Pass {
            if pass_icon && number(frame, PASS_COUNT, false, read)? == Some(0) {
                return Ok(self.finish_mode(now, "剩余门票不足"));
            }
            let node = self.nodes % 6;
            self.nodes = self.nodes.wrapping_add(1);
            return Ok(Action::Click(Point {
                x: 240 + 400 * (node % 3),
                y: 330 + 170 * (node / 3),
            }));
        }
        if map {
            return Ok(ap_entry.map_or_else(|| self.back(frame), Action::Click));
        }
        if hub {
            return Ok(match mode {
                Mode::Pass => self.back(frame),
                Mode::Ap => ap_entry.map_or(Action::Wait, Action::Click),
                Mode::Boss => boss_entry.map_or(Action::Wait, Action::Click),
            });
        }
        Ok(self.back(frame))
    }

    fn back(&self, frame: &GrayImage) -> Action {
        ["back", "back_circle", "global_back_red"]
            .iter()
            .find_map(|key| self.rules.find(frame, key))
            .map_or(Action::Wait, Action::Click)
    }

    fn finish_mode(&mut self, now: Instant, reason: &str) -> Action {
        let (mode, limit) = self.modes[self.index];
        let count = self.completed[self.index];
        self.index += 1;
        self.pause_checked = false;
        self.enter(Phase::Navigate, now, 90);
        Action::Progress(format!("{} · {count}/{limit} 次 · {reason}", mode.label()))
    }
}

fn boss_daily_limit(text: &str) -> bool {
    text.split_once(['/', '／'])
        .is_some_and(|(current, total)| {
            let digits = |value: &str| {
                value
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect::<String>()
            };
            digits(current) == "200" && digits(total) == "200"
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::TextLine;
    use image::{imageops, RgbImage};

    fn draw(run: &ClimbRun, sprites: &[(&str, i64, i64)]) -> GrayImage {
        let mut frame = GrayImage::new(1280, 720);
        for &(key, x, y) in sprites {
            imageops::replace(&mut frame, &run.rules.0[key].image, x, y);
        }
        frame
    }

    fn text(value: &str) -> Vec<TextLine> {
        vec![TextLine {
            text: value.into(),
            center: Point { x: 0, y: 0 },
        }]
    }

    #[test]
    fn mode_order_and_disabled_limits_follow_config() {
        let settings = ClimbSettings {
            ap_first: true,
            enable_boss: true,
            boss_limit: 20,
            ..Default::default()
        };
        assert_eq!(
            settings.modes().collect::<Vec<_>>(),
            [(Mode::Ap, 300), (Mode::Pass, 50), (Mode::Boss, 20)]
        );
        assert!(ClimbSettings {
            enable_ap: false,
            enable_pass: false,
            ..Default::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn courtyard_and_activity_hub_use_their_own_entry_templates() {
        let settings = ClimbSettings {
            ap_first: true,
            ..Default::default()
        };
        let mut run = ClimbRun::new(&settings, &GlobalConfig::default()).unwrap();
        let now = Instant::now();
        let courtyard = draw(&run, &[("shi", 444, 207)]);
        let hub = draw(&run, &[("to_battle_main", 183, 393)]);
        let mut read = |_: &RgbImage, _| Ok(Vec::new());
        assert!(matches!(
            run.advance(&courtyard, true, &mut read, now),
            Ok(Action::Click(Point { x: 463, y: 221 }))
        ));
        assert!(matches!(
            run.advance(&hub, false, &mut read, now),
            Ok(Action::Click(Point { x: 230, y: 479 }))
        ));
    }

    #[test]
    fn empty_pass_moves_to_boss_and_daily_limit_finishes_without_clicking() {
        let settings = ClimbSettings {
            enable_ap: false,
            enable_boss: true,
            ..Default::default()
        };
        let mut run = ClimbRun::new(&settings, &GlobalConfig::default()).unwrap();
        let now = Instant::now();
        let map = draw(&run, &[("pass_map", 35, 117), ("score_ticket", 1086, 7)]);
        let mut read = |crop: &RgbImage, _| {
            assert_eq!(crop.width(), PASS_COUNT[2]);
            Ok(text("0"))
        };
        assert!(matches!(
            run.advance(&map, false, &mut read, now).unwrap(),
            Action::Progress(message) if message.contains("门票不足")
        ));
        let boss = draw(
            &run,
            &[
                ("boss_climb_title", 153, 12),
                ("boss_climb_challenge", 1102, 553),
            ],
        );
        let mut read = |crop: &RgbImage, _| {
            assert_eq!(crop.width(), BOSS_PROGRESS[2]);
            Ok(text("200／200"))
        };
        assert!(matches!(
            run.advance(&boss, false, &mut read, now).unwrap(),
            Action::Progress(message) if message.contains("每日 200 次")
        ));
        assert!(matches!(
            run.advance(&GrayImage::new(1280, 720), true, &mut read, now)
                .unwrap(),
            Action::Done(_)
        ));
    }

    #[test]
    fn settlement_is_counted_once_after_returning_to_the_challenge_page() {
        let settings = ClimbSettings {
            enable_pass: false,
            enable_ap: false,
            enable_boss: true,
            boss_limit: 1,
            ..Default::default()
        };
        let mut run = ClimbRun::new(&settings, &GlobalConfig::default()).unwrap();
        let now = Instant::now();
        let boss = draw(
            &run,
            &[
                ("boss_climb_title", 153, 12),
                ("boss_climb_challenge", 1102, 553),
            ],
        );
        let result = draw(&run, &[("boss_climb_result", 218, 105)]);
        let failed = draw(&run, &[("false", 413, 124)]);
        let mut read = |crop: &RgbImage, _| {
            Ok(text(if crop.width() == BOSS_PROGRESS[2] {
                "1/200"
            } else {
                "12"
            }))
        };
        assert!(matches!(
            run.advance(&boss, false, &mut read, now),
            Ok(Action::Click(_))
        ));
        assert!(matches!(
            run.advance(&failed, false, &mut read, now),
            Ok(Action::Click(_))
        ));
        assert!(matches!(
            run.advance(&boss, false, &mut read, now),
            Ok(Action::Progress(message)) if message.contains("本场未计数")
        ));
        assert_eq!(run.completed, [0]);
        assert!(matches!(
            run.advance(&boss, false, &mut read, now + Duration::from_secs(1)),
            Ok(Action::Click(_))
        ));
        let now = now + Duration::from_secs(1);
        for _ in 0..2 {
            assert!(matches!(
                run.advance(&result, false, &mut read, now),
                Ok(Action::Click(_))
            ));
        }
        assert_eq!(run.completed, [0]);
        assert!(matches!(
            run.advance(&boss, false, &mut read, now),
            Ok(Action::Progress(message)) if message.contains("1/1")
        ));
        assert!(!matches!(
            run.advance(&boss, false, &mut read, now),
            Ok(Action::Click(_))
        ));
        assert_eq!(run.completed, [1]);
    }
}
