use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    time::{Duration, Instant},
};

use image::GrayImage;
use serde::{Deserialize, Serialize};

use super::{
    buff::{locate_switch, BuffSwitch},
    invite::{BattleTaskSettings, ReadText},
    recognition::{read_area, vertical_drag},
    templates::Templates,
    Action,
};
use crate::connections::Point;

pub const LAYERS: [&str; 14] = [
    "当前层数",
    "壹层",
    "贰层",
    "叁层",
    "肆层",
    "伍层",
    "陆层",
    "柒层",
    "捌层",
    "玖层",
    "拾层",
    "悲鸣",
    "神罚",
    "虚无",
];
const LAYER_LIST: [u32; 4] = [126, 107, 79, 593];
const TITLES: [&str; 14] = [
    "", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖", "拾", "悲", "神", "虚",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DungeonSettings {
    pub layer: u8,
    pub limit_count: bool,
    pub limit_time: bool,
    pub seconds: u32,
    pub soul_buff: bool,
}

impl Default for DungeonSettings {
    fn default() -> Self {
        Self {
            layer: 0,
            limit_count: true,
            limit_time: false,
            seconds: 1800,
            soul_buff: false,
        }
    }
}

impl DungeonSettings {
    pub(in crate::tasks) fn validate(&self) -> Result<(), &'static str> {
        if usize::from(self.layer) >= LAYERS.len() {
            return Err("八岐大蛇挑战层数无效");
        }
        if self.limit_time && !(1..86_400).contains(&self.seconds) {
            return Err("运行时间需要介于 00:00:01 和 23:59:59 之间");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BattleSettings {
    pub lock_team: bool,
    pub random_input: bool,
    pub green: bool,
    pub green_slot: u8,
    pub green_name: String,
}

impl Default for BattleSettings {
    fn default() -> Self {
        Self {
            lock_team: false,
            random_input: false,
            green: false,
            green_slot: 1,
            green_name: String::new(),
        }
    }
}

impl BattleSettings {
    pub(in crate::tasks) fn validate(&self) -> Result<(), &'static str> {
        if self.green && self.green_slot > 6 {
            return Err("绿标位置无效");
        }
        if self.green && self.green_slot == 0 && self.green_name.trim().is_empty() {
            return Err("按名称设定绿标需要填写式神全名");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BuffPhase {
    LocateSwitch,
    ClosePanel,
}

pub(in crate::tasks) struct BattleControl {
    pub awake_buff: bool,
    rules: Templates,
    pub config: BattleTaskSettings,
    started: Instant,
    pub layer_selected: bool,
    layer_scrolls: u8,
    buff_phase: BuffPhase,
    pub buff_used: bool,
    pub buff_opened: bool,
    buff_scrolls: u8,
    green_applied: bool,
    last_green_ocr: Option<Instant>,
    random: RandomState,
    random_checks: u64,
    next_random: Instant,
    pub member_deadline: Instant,
    member_confirm_until: Option<Instant>,
    member_in_room: bool,
}

impl BattleControl {
    pub(in crate::tasks) fn new(config: BattleTaskSettings) -> Result<Self, String> {
        config.validate()?;
        let started = Instant::now();
        Ok(Self {
            awake_buff: false,
            rules: Templates::load(include_str!(
                "../../../assets/tasks/common/battle-control-rules.json"
            ))?,
            layer_selected: config.dungeon.layer == 0,
            layer_scrolls: 0,
            buff_phase: BuffPhase::LocateSwitch,
            buff_used: false,
            buff_opened: !config.dungeon.soul_buff,
            buff_scrolls: 0,
            green_applied: false,
            last_green_ocr: None,
            random: RandomState::new(),
            random_checks: 0,
            next_random: started,
            member_deadline: started + Duration::from_secs(config.invite.wait_seconds.into()),
            member_confirm_until: None,
            member_in_room: false,
            config,
            started,
        })
    }

    pub(in crate::tasks) fn time_limit(&self, now: Instant) -> bool {
        self.config.dungeon.limit_time
            && now.duration_since(self.started)
                >= Duration::from_secs(self.config.dungeon.seconds.into())
    }

    pub(in crate::tasks) fn select_layer(
        &mut self,
        frame: &GrayImage,
        selected_header: bool,
        read: &mut ReadText<'_>,
    ) -> Result<Action, String> {
        self.select_layer_in(frame, selected_header, LAYER_LIST, read)
    }

    pub(in crate::tasks) fn select_layer_in(
        &mut self,
        frame: &GrayImage,
        selected_header: bool,
        area: [u32; 4],
        read: &mut ReadText<'_>,
    ) -> Result<Action, String> {
        if selected_header {
            self.layer_selected = true;
            return Ok(Action::Wait);
        }
        let target = usize::from(self.config.dungeon.layer);
        let lines = read_area(frame, area, read)?;
        if let Some(line) = lines.iter().find(|line| {
            let text: String = line
                .text
                .chars()
                .filter(|character| !character.is_whitespace())
                .collect();
            text == TITLES[target] || text == LAYERS[target]
        }) {
            self.layer_selected = target < 10 || area != LAYER_LIST;
            if !self.layer_selected {
                self.layer_scrolls += 1;
                if self.layer_scrolls >= 8 {
                    return Err(format!("未能确认已切换到御魂「{}」", LAYERS[target]));
                }
            }
            return Ok(Action::Click(line.center));
        }
        if self.layer_scrolls >= 8 {
            return Err(format!("御魂层数列表未找到「{}」", LAYERS[target]));
        }
        let forward = (target >= 7) == (self.layer_scrolls < 4);
        self.layer_scrolls += 1;
        Ok(vertical_drag(164, 220, 580, forward))
    }

    pub(in crate::tasks) fn member_wait(&mut self, now: Instant) {
        self.member_deadline = now + Duration::from_secs(self.config.invite.wait_seconds.into());
        self.member_confirm_until = None;
        self.member_in_room = false;
    }

    pub(in crate::tasks) fn observe_member_room(&mut self, in_room: bool, now: Instant) {
        if in_room && !self.member_in_room {
            self.member_wait(now);
        }
        self.member_in_room = in_room;
    }

    pub(in crate::tasks) fn accept_invite(
        &mut self,
        frame: &GrayImage,
        shared: &Templates,
        now: Instant,
    ) -> Option<Point> {
        if self
            .member_confirm_until
            .is_some_and(|deadline| now < deadline)
        {
            if let Some(point) = shared.find(frame, "ui_confirm") {
                return Some(point);
            }
        }
        let point = self.invite_button(frame)?;
        self.track_invite_confirmation(now);
        Some(point)
    }

    pub(in crate::tasks) fn invite_button(&self, frame: &GrayImage) -> Option<Point> {
        self.rules
            .find(frame, "i_accept")
            .or_else(|| self.rules.find(frame, "i_accept_default"))
    }

    fn track_invite_confirmation(&mut self, now: Instant) {
        self.member_confirm_until = Some(now + Duration::from_secs(8));
    }

    pub(in crate::tasks) fn buff_step(
        &mut self,
        frame: &GrayImage,
        enable: bool,
        in_courtyard: bool,
        can_back: Option<Point>,
    ) -> Option<Action> {
        let find = |key| self.rules.find(frame, key);
        let entry = find("buff_1").or_else(|| find("buff_exploration"));
        if self.buff_phase == BuffPhase::ClosePanel && !enable && self.buff_used {
            self.buff_phase = BuffPhase::LocateSwitch;
        }
        if find("cloud").is_none() {
            if self.buff_phase == BuffPhase::ClosePanel {
                self.buff_phase = BuffPhase::LocateSwitch;
                self.buff_scrolls = 0;
                self.buff_opened = true;
                return None;
            }
            if in_courtyard || find("buff_exploration").is_some() {
                return Some(entry.map_or(Action::Wait, Action::Click));
            }
            return Some(can_back.map_or(Action::Wait, Action::Click));
        }
        if self.buff_phase == BuffPhase::ClosePanel {
            return Some(entry.map_or(Action::Wait, Action::Click));
        }
        if let Some(row) = find(if self.awake_buff { "awake" } else { "soul" }) {
            return Some(match locate_switch(&self.rules, frame, row, enable) {
                BuffSwitch::Set => {
                    self.buff_used = enable;
                    self.buff_phase = BuffPhase::ClosePanel;
                    entry.map_or(Action::Wait, Action::Click)
                }
                BuffSwitch::Toggle(point) => {
                    self.buff_used |= enable;
                    Action::Click(point)
                }
                BuffSwitch::Hidden => Action::Wait,
            });
        }
        if self.buff_scrolls < 4 {
            self.buff_scrolls += 1;
            return Some(vertical_drag(580, 150, 480, false));
        }
        Some(Action::Wait)
    }

    pub(in crate::tasks) fn reset_battle(&mut self) {
        self.green_applied = false;
        self.last_green_ocr = None;
    }

    pub(in crate::tasks) fn buff_needs_cleanup(&self) -> bool {
        self.buff_used || self.buff_phase == BuffPhase::ClosePanel
    }

    pub(in crate::tasks) fn prepare(&mut self, frame: &GrayImage) -> Option<Point> {
        self.prepare_with(frame, None)
    }

    pub(in crate::tasks) fn prepare_with(
        &mut self,
        frame: &GrayImage,
        fallback: Option<Point>,
    ) -> Option<Point> {
        let find = |key| self.rules.find(frame, key);
        find("disable_7days_diff_soul")
            .or_else(|| find("confirm_close_diff_soul"))
            .or_else(|| self.prepare_button(frame))
            .or(fallback)
    }

    pub(in crate::tasks) fn prepare_button(&self, frame: &GrayImage) -> Option<Point> {
        self.rules.find(frame, "prepare_highlight")
    }

    pub(in crate::tasks) fn battle_hud(&self, frame: &GrayImage) -> bool {
        self.rules.find(frame, "battle_state_info").is_some()
    }

    pub(in crate::tasks) fn reward_ghost(&self, frame: &GrayImage) -> Option<Point> {
        self.rules
            .find(frame, "greed_ghost")
            .map(|_| Point { x: 768, y: 647 })
    }

    pub(in crate::tasks) fn battle_input(
        &mut self,
        frame: &GrayImage,
        now: Instant,
        read: &mut ReadText<'_>,
    ) -> Result<Action, String> {
        if self.config.battle.green && !self.green_applied {
            let slot = self.config.battle.green_slot;
            let point = if slot == 0 {
                if self
                    .last_green_ocr
                    .is_some_and(|last| now.duration_since(last) < Duration::from_secs(3))
                {
                    return Ok(Action::Wait);
                }
                self.last_green_ocr = Some(now);
                read_area(frame, [84, 256, 1116, 308], read)?
                    .into_iter()
                    .find(|line| line.text.trim() == self.config.battle.green_name.trim())
                    .map(|line| line.center)
            } else {
                let [x, y] = [
                    [245, 560],
                    [457, 524],
                    [640, 468],
                    [809, 524],
                    [998, 527],
                    [617, 595],
                ][usize::from(slot - 1)];
                Some(Point { x, y })
            };
            if let Some(point) = point {
                self.green_applied = true;
                return Ok(Action::Click(point));
            }
        }
        if !self.config.battle.random_input || now < self.next_random {
            return Ok(Action::Wait);
        }
        self.random_checks = self.random_checks.wrapping_add(1);
        let sample = self.random.hash_one(self.random_checks);
        self.next_random = now + Duration::from_millis(400);
        if sample % 501 >= 4 {
            return Ok(Action::Wait);
        }
        self.next_random = now + Duration::from_secs(20);
        let y = 155 + ((sample >> 16) % 350) as u32;
        Ok(match (sample >> 8) % 3 {
            0 => Action::Click(Point {
                x: 104 + ((sample >> 32) % 1050) as u32,
                y,
            }),
            1 => Action::Drag(Point { x: 360, y }, Point { x: 870, y }),
            _ => Action::Drag(Point { x: 870, y }, Point { x: 360, y }),
        })
    }
}

pub(in crate::tasks) fn settlement(
    rules: &Templates,
    frame: &GrayImage,
    battle_skin: &str,
    reward_skin: &str,
    control: Option<&BattleControl>,
) -> Option<(Point, Option<bool>)> {
    rules
        .find(frame, "over_ghost")
        .map(|point| (point, None))
        .or_else(|| {
            rules
                .themed(frame, "reward", reward_skin)
                .or_else(|| rules.find(frame, "reward_gold"))
                .map(|_| (Point { x: 768, y: 647 }, Some(true)))
        })
        .or_else(|| {
            control?
                .reward_ghost(frame)
                .map(|point| (point, Some(true)))
        })
        .or_else(|| {
            rules
                .themed(frame, "de_win", battle_skin)
                .map(|point| (point, Some(true)))
        })
        .or_else(|| {
            rules
                .themed(frame, "win", battle_skin)
                .map(|_| (Point { x: 701, y: 151 }, Some(true)))
        })
        .or_else(|| {
            rules
                .themed(frame, "false", battle_skin)
                .map(|point| (point, Some(false)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::{ReadMode, TextLine};
    use image::{imageops, RgbImage};

    fn draw(control: &BattleControl, sprites: &[(&str, i64, i64)]) -> GrayImage {
        let mut frame = GrayImage::new(1280, 720);
        for &(name, x, y) in sprites {
            imageops::replace(&mut frame, &control.rules.0[name].image, x, y);
        }
        frame
    }

    #[test]
    fn selected_layer_waits_for_the_matching_header_for_high_layers() {
        let mut settings = BattleTaskSettings::default();
        settings.dungeon.layer = 11;
        let mut control = BattleControl::new(settings).unwrap();
        let frame = GrayImage::new(1280, 720);
        let mut read = |_: &RgbImage, _: ReadMode| {
            Ok(vec![TextLine {
                text: "悲 鸣".into(),
                center: Point { x: 38, y: 282 },
            }])
        };
        assert!(matches!(
            control.select_layer(&frame, false, &mut read),
            Ok(Action::Click(Point { x: 164, y: 389 }))
        ));
        assert!(!control.layer_selected);
        assert!(matches!(
            control.select_layer(&frame, true, &mut read),
            Ok(Action::Wait)
        ));
        assert!(control.layer_selected);
    }

    #[test]
    fn buff_only_clicks_the_switch_on_the_soul_row_and_closes_after_confirmation() {
        let mut settings = BattleTaskSettings::default();
        settings.dungeon.soul_buff = true;
        let mut control = BattleControl::new(settings).unwrap();
        let base = [("cloud", 357, 505), ("soul", 377, 203), ("buff_1", 363, 32)];
        let closed = draw(&control, &[&base[..], &[("close_red", 774, 217)]].concat());
        let open = draw(
            &control,
            &[&base[..], &[("open_yellow", 774, 217)]].concat(),
        );
        let courtyard = draw(&control, &[("buff_1", 363, 32)]);
        assert!(matches!(
            control.buff_step(&closed, true, true, None),
            Some(Action::Click(Point { x: 780, .. }))
        ));
        assert!(matches!(
            control.buff_step(&open, true, true, None),
            Some(Action::Click(Point { x: 379, .. }))
        ));
        assert!(control.buff_step(&courtyard, true, true, None).is_none());
        assert!(control.buff_needs_cleanup());
        assert!(matches!(
            control.buff_step(&open, false, true, None),
            Some(Action::Click(Point { x: 780, .. }))
        ));
        assert!(matches!(
            control.buff_step(&closed, false, true, None),
            Some(Action::Click(Point { x: 379, .. }))
        ));
        assert!(control.buff_step(&courtyard, false, true, None).is_none());
        assert!(!control.buff_needs_cleanup());
    }

    #[test]
    fn member_uses_room_timeout_from_the_first_room_frame() {
        let mut settings = BattleTaskSettings::default();
        settings.invite.wait_seconds = 60;
        let mut control = BattleControl::new(settings).unwrap();
        let now = Instant::now() + Duration::from_secs(10);
        control.observe_member_room(true, now);
        assert_eq!(control.member_deadline, now + Duration::from_secs(60));
        control.observe_member_room(true, now + Duration::from_secs(4));
        assert_eq!(control.member_deadline, now + Duration::from_secs(60));
    }
}
