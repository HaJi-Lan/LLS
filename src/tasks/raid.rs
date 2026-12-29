use std::time::{Duration, Instant};

use image::GrayImage;
use serde::{Deserialize, Serialize};

use super::{
    common::invite::{BattleTaskSettings, ReadText},
    common::recognition::{counter_text, lock_toggle, number},
    common::templates::Templates,
    common::Action,
};
use crate::connections::Point;

const SLOTS: [[u32; 4]; 9] = [
    [233, 147, 229, 120],
    [566, 148, 237, 115],
    [900, 147, 222, 116],
    [236, 283, 229, 124],
    [564, 280, 237, 120],
    [900, 282, 222, 120],
    [233, 416, 236, 121],
    [567, 413, 230, 124],
    [900, 418, 222, 116],
];
const RETREAT_LIMIT: u8 = 4;
const MEDALS: [&str; 6] = [
    "medal_0", "medal_1", "medal_2", "medal_3", "medal_4", "medal_5",
];
const FROG_NUMBERS: [[u32; 4]; 9] = [
    [158, 168, 42, 33],
    [491, 170, 34, 32],
    [824, 170, 34, 32],
    [158, 303, 38, 35],
    [489, 304, 35, 35],
    [824, 305, 35, 33],
    [160, 439, 31, 33],
    [494, 441, 31, 31],
    [825, 440, 33, 33],
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnFailure {
    Continue,
    #[default]
    Refresh,
    Exit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RaidSettings {
    pub common: BattleTaskSettings,
    pub minimum_tickets: u8,
    pub retreat_four: bool,
    pub order: String,
    pub refresh_three: bool,
    pub on_failure: OnFailure,
    pub max_battles: u32,
}

impl Default for RaidSettings {
    fn default() -> Self {
        Self {
            common: BattleTaskSettings::default(),
            minimum_tickets: 0,
            retreat_four: true,
            order: "5 > 4 > 3 > 2 > 1 > 0".into(),
            refresh_three: false,
            on_failure: OnFailure::Refresh,
            max_battles: 30,
        }
    }
}

impl RaidSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.common.validate()?;
        self.medals()
            .ok_or("优先顺序格式为 5 > 4 > 3 > 2 > 1 > 0，每个数字只填一次")?;
        if self.minimum_tickets > 20 || !(1..=30).contains(&self.max_battles) {
            return Err("个人突破次数或门票门槛超出范围");
        }
        Ok(())
    }

    fn medals(&self) -> Option<Vec<u8>> {
        let mut visited = [false; 6];
        self.order
            .split(['>', '＞'])
            .map(|part| {
                let value: u8 = part.trim().parse().ok()?;
                let seen = visited.get_mut(usize::from(value))?;
                (!std::mem::replace(seen, true)).then_some(value)
            })
            .collect()
    }
}

pub(super) struct RaidRun {
    settings: RaidSettings,
    order: Vec<u8>,
    slot: Option<usize>,
    frog_slot: Option<usize>,
    retreats: u8,
    retreating: bool,
    requested_exit: bool,
    confirmed_exit: u8,
    last_confirm: Option<Instant>,
    last_result: Option<bool>,
    refresh_requested: bool,
    samples: u8,
    zero_seen: bool,
    progress_sample: Option<(Instant, GrayImage)>,
    pub(super) depleted: bool,
}

pub(super) enum RaidAction {
    Input(Action),
    Start(Point),
}

impl RaidRun {
    pub(super) fn new(mut settings: RaidSettings, cycle: bool) -> Self {
        if cycle {
            settings.minimum_tickets = 0;
        }
        let order = settings.medals().unwrap_or_default();
        Self {
            settings,
            order,
            slot: None,
            frog_slot: None,
            retreats: 0,
            retreating: false,
            requested_exit: false,
            confirmed_exit: 0,
            last_confirm: None,
            last_result: None,
            refresh_requested: false,
            samples: 0,
            zero_seen: false,
            progress_sample: None,
            depleted: false,
        }
    }

    pub(super) fn reset_round(&mut self) {
        self.slot = None;
        self.frog_slot = None;
        self.retreating = false;
        self.requested_exit = false;
        self.confirmed_exit = 0;
        self.last_confirm = None;
        self.samples = 0;
        self.zero_seen = false;
        self.progress_sample = None;
    }

    pub(super) fn is_retreating(&self) -> bool {
        self.retreating
    }

    pub(super) fn confirmed_retreat(&self) -> bool {
        self.retreating && self.requested_exit && self.confirmed_exit > 0
    }

    pub(super) fn retreat_attempt(&self) -> u8 {
        self.retreats + 1
    }

    pub(super) fn normal_start_message(&self) -> Option<String> {
        let slot = self.slot?;
        if !self.settings.retreat_four {
            Some("个人突破 · 退四已关闭".into())
        } else if slot != 0 && self.retreats == 0 {
            Some(format!(
                "个人突破 · 按勋章顺序挑战第 {} 格，选到首格时执行退四",
                slot + 1
            ))
        } else {
            None
        }
    }

    pub(super) fn returned_from_retreat(&self, frame: &GrayImage, rules: &Templates) -> bool {
        self.confirmed_retreat()
            && rules.find(frame, "rr_person").is_some()
            && rules.find(frame, "fire").is_none()
            && rules.find(frame, "ui_confirm").is_none()
            && rules.find(frame, "ui_confirm_samll").is_none()
    }

    pub(super) fn record(&mut self, won: bool) -> Option<u8> {
        let retreat = if self.confirmed_retreat() && !won {
            self.retreats += 1;
            Some(self.retreats)
        } else {
            if self.slot == Some(0) && (won || !self.retreating) {
                self.retreats = RETREAT_LIMIT + 1;
            }
            self.last_result = Some(won);
            None
        };
        self.reset_round();
        retreat
    }

    pub(super) fn battle_exit(frame: &GrayImage, rules: &Templates) -> Option<Point> {
        if rules.find(frame, "prepare_highlight").is_some() {
            return None;
        }
        if rules.find(frame, "raid_friends").is_some() || rules.find(frame, "raid_auto").is_some() {
            if let Some(point) = rules.find(frame, "raid_exit") {
                return Some(point);
            }
        }
        rules.find(frame, "raid_battle_info_11")?;
        rules.find(frame, "raid_exit_11")
    }

    pub(super) fn battle_progress(&mut self, frame: &GrayImage, now: Instant) -> bool {
        if self
            .progress_sample
            .as_ref()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) < Duration::from_secs(15))
        {
            return false;
        }
        let battlefield = image::imageops::crop_imm(frame, 0, 72, 1200, 488);
        let sample =
            image::imageops::resize(&*battlefield, 64, 32, image::imageops::FilterType::Triangle);
        let previous = self.progress_sample.replace((now, sample));
        let Some((_, previous)) = previous else {
            return false;
        };
        let (_, current) = self.progress_sample.as_ref().unwrap();
        previous
            .as_raw()
            .iter()
            .zip(current.as_raw())
            .map(|(&before, &after)| u32::from(before.abs_diff(after)))
            .sum::<u32>()
            > 2 * 64 * 32
    }

    pub(super) fn retreat(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        now: Instant,
        allow_ready: bool,
        battle_exit: Option<Point>,
    ) -> Action {
        let find = |key| rules.find(frame, key);
        if self.requested_exit {
            if self.confirmed_exit < 2
                && self
                    .last_confirm
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(3))
            {
                if let Some(point) = find("ui_confirm").or_else(|| find("ui_confirm_samll")) {
                    self.confirmed_exit += 1;
                    self.last_confirm = Some(now);
                    let attempt = self.retreat_attempt();
                    return Action::ClickWithProgress(
                        point,
                        format!("个人突破 · 第 {attempt}/4 次已点击撤退确认，等待返回列表"),
                    );
                }
            }
        } else if find("rr_person").is_none()
            && find("ui_confirm")
                .or_else(|| find("ui_confirm_samll"))
                .is_none()
        {
            if let Some(point) = find("exit").or(battle_exit) {
                self.requested_exit = true;
                return Action::Click(point);
            }
            if let Some(point) = self.prepare(frame, rules, allow_ready) {
                return Action::Click(point);
            }
        }
        Action::Wait
    }

    pub(super) fn prepare(
        &self,
        frame: &GrayImage,
        rules: &Templates,
        allow_ready: bool,
    ) -> Option<Point> {
        let find = |key| rules.find(frame, key);
        find("disable_7days_diff_soul")
            .or_else(|| find("confirm_close_diff_soul"))
            .or_else(|| {
                (!self.settings.common.battle.lock_team || allow_ready)
                    .then(|| find("prepare_highlight"))
                    .flatten()
            })
    }

    pub(super) fn step(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        read: &mut ReadText<'_>,
    ) -> Result<RaidAction, String> {
        let find = |key| rules.find(frame, key);
        let input = |action| Ok(RaidAction::Input(action));
        if let Some(point) = find("frog_raid").or_else(|| find("soul_raid")) {
            return input(Action::Click(point));
        }
        if let Some(point) = find("ui_confirm").or_else(|| find("ui_confirm_samll")) {
            return input(Action::Click(if self.refresh_requested {
                point
            } else {
                Point { x: 530, y: 460 }
            }));
        }
        if self.refresh_requested {
            self.refresh_requested = false;
            self.retreats = 0;
        }
        if let Some(point) = lock_toggle(
            rules,
            frame,
            self.settings.common.battle.lock_team && self.frog_slot.is_none(),
            "lock",
            "unlock",
        )
        .or_else(|| {
            lock_toggle(
                rules,
                frame,
                self.settings.common.battle.lock_team,
                "lock_2",
                "unlock_2",
            )
        }) {
            return input(Action::Click(point));
        }
        if let Some(slot) = self.slot {
            if let Some(point) = find("fire") {
                self.retreating =
                    slot == 0 && self.settings.retreat_four && self.retreats < RETREAT_LIMIT;
                return Ok(RaidAction::Start(point));
            }
            return input(Action::Click(center(SLOTS[slot])));
        }

        let count = counter_text(frame, [1143, 13, 80, 39], read)?
            .as_deref()
            .and_then(ticket);
        self.samples += 1;
        match count {
            Some(0) if self.zero_seen => {
                self.depleted = true;
                return input(Action::Done("个人突破券已用完".into()));
            }
            Some(0) => {
                self.zero_seen = true;
                return input(Action::Wait);
            }
            Some(value) if value < u32::from(self.settings.minimum_tickets) => {
                self.depleted = true;
                return input(Action::Done("个人突破券低于设定门槛".into()));
            }
            Some(_) => {
                self.samples = 0;
                self.zero_seen = false;
            }
            None => {
                self.zero_seen = false;
                return match self.samples {
                    2 => input(Action::Click(Point { x: 640, y: 50 })),
                    6.. => Err("未能确认个人突破券数量".into()),
                    _ => input(Action::Wait),
                };
            }
        }

        let lost = self.last_result.take() == Some(false);
        if lost && self.settings.on_failure == OnFailure::Exit {
            return input(Action::Done("战败后退出个人突破".into()));
        }
        if lost && self.settings.on_failure == OnFailure::Refresh {
            return self.refresh(find("fresh"));
        }
        if self.settings.retreat_four && (1..=RETREAT_LIMIT).contains(&self.retreats) {
            self.slot = Some(0);
            return input(Action::Click(center(SLOTS[0])));
        }
        if self.settings.refresh_three && find("rr_three").is_some() {
            return self.refresh(find("fresh"));
        }
        let frog = find("frog_medal").is_some();
        for &medal in &self.order {
            let key = MEDALS[usize::from(medal)];
            for (slot, area) in SLOTS.into_iter().enumerate() {
                if self.settings.on_failure == OnFailure::Continue
                    && !(slot == 0 && self.retreats > 0)
                    && rules
                        .find_in(
                            frame,
                            "lost_slot",
                            [
                                [386, 714, 1047][slot % 3],
                                [143, 277, 414][slot / 3],
                                86,
                                64,
                            ],
                        )
                        .is_some()
                {
                    continue;
                }
                if rules.find_in(frame, key, area).is_some() {
                    if frog
                        && medal >= 4
                        && slot >= 6
                        && number(frame, FROG_NUMBERS[slot], false, read)? == Some(20)
                    {
                        self.frog_slot = Some(slot);
                    }
                    self.slot = Some(slot);
                    return input(Action::Click(center(area)));
                }
            }
        }
        if self.settings.on_failure == OnFailure::Continue {
            return self.refresh(find("fresh"));
        }
        Err("个人突破列表中未找到符合优先顺序的对手".into())
    }

    fn refresh(&mut self, button: Option<Point>) -> Result<RaidAction, String> {
        let point = button.ok_or("个人突破刷新尚未冷却")?;
        self.refresh_requested = true;
        Ok(RaidAction::Input(Action::Click(point)))
    }
}

fn center([x, y, w, h]: [u32; 4]) -> Point {
    Point {
        x: x + w / 2,
        y: y + h / 2,
    }
}

pub(super) fn ticket(text: &str) -> Option<u32> {
    let (current, total) = text.trim().split_once(['/', '／'])?;
    let current = current.trim().parse::<u32>().ok()?;
    (total.trim() == "30" && current <= 30).then_some(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_requested_retreats_and_reports_each_one() {
        let mut raid = RaidRun::new(RaidSettings::default(), false);
        raid.slot = Some(0);
        raid.retreating = true;
        raid.requested_exit = true;
        assert_eq!(raid.record(false), None);
        assert_eq!(raid.retreats, 0);
        assert_eq!(raid.last_result.take(), Some(false));

        for expected in 1..=4 {
            raid.slot = Some(0);
            raid.retreating = true;
            raid.requested_exit = true;
            raid.confirmed_exit = 1;
            assert_eq!(raid.record(false), Some(expected));
            assert_eq!(raid.last_result, None);
        }
        raid.slot = Some(0);
        assert_eq!(raid.record(true), None);
        assert_eq!(raid.last_result, Some(true));
    }

    #[test]
    fn tickets_require_the_raid_capacity() {
        assert_eq!(ticket(" 10 / 30 "), Some(10));
        assert_eq!(ticket("0／30"), Some(0));
        assert_eq!(ticket("31/30"), None);
        assert_eq!(ticket("3/20"), None);
    }
}
