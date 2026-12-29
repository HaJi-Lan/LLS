use std::{collections::hash_map::RandomState, hash::BuildHasher};

use image::GrayImage;
use serde::{Deserialize, Serialize};

use super::common::{
    invite::{BattleTaskSettings, InviteCount, ReadText, TeamMode},
    recognition::number,
    templates::Templates,
    Action,
};
use crate::connections::Point;

pub const BONDLINGS: [&str; 8] = [
    "镇墓兽",
    "火灵",
    "茨球",
    "小黑",
    "针女",
    "薙魂",
    "月魔兔",
    "狐火",
];
pub const PLATES: [&str; 4] = ["只刷探查", "低级式盘", "中级式盘", "高级式盘"];
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BondlingSettings {
    pub common: BattleTaskSettings,
    pub target: u8,
    pub plate: u8,
    pub handoff: u8,
    pub handoff_battles: Option<u32>,
    pub max_battles: Option<u32>,
    pub buy: bool,
    pub search: bool,
    pub check_memory: bool,
    pub memory_limit: u32,
}

impl Default for BondlingSettings {
    fn default() -> Self {
        let mut common = BattleTaskSettings::default();
        common.dungeon.limit_count = false;
        common.invite.count = InviteCount::One;
        Self {
            common,
            target: 0,
            plate: 0,
            handoff: 0,
            handoff_battles: None,
            max_battles: None,
            buy: false,
            search: false,
            check_memory: true,
            memory_limit: 2000,
        }
    }
}

pub(super) struct BondlingRun {
    settings: BondlingSettings,
    swapped: bool,
    checked_memory: bool,
    selected_area: bool,
    setting_ready: bool,
    ball_clicks: u8,
    search_clicks: u8,
    repeats: u8,
    captured: Option<bool>,
    fallback: u8,
    buying: u8,
    invalid_counts: u8,
}

impl BondlingRun {
    pub(super) fn new(settings: BondlingSettings) -> Self {
        let checked_memory = !settings.check_memory;
        Self {
            settings,
            checked_memory,
            swapped: false,
            selected_area: false,
            setting_ready: false,
            ball_clicks: 0,
            search_clicks: 0,
            repeats: 0,
            captured: None,
            fallback: 0,
            buying: 0,
            invalid_counts: 0,
        }
    }

    pub(super) fn configure(&self, control: &mut BattleTaskSettings) {
        control.invite.count = InviteCount::One;
        control.mode = match (self.settings.handoff, self.swapped) {
            (1, false) | (2, true) => TeamMode::Leader,
            (2, false) | (1, true) => TeamMode::Member,
            _ => self.settings.common.mode,
        };
        control.dungeon.layer = 0;
        control.dungeon.limit_time = false;
        control.dungeon.limit_count = false;
    }

    pub(super) fn phase_limit(&self) -> u32 {
        if self.settings.handoff == 0 {
            return self.settings.max_battles.unwrap_or(u32::MAX);
        }
        let handoff_member = matches!(
            (self.settings.handoff, self.swapped),
            (1, true) | (2, false)
        );
        if handoff_member {
            u32::MAX
        } else {
            self.settings.handoff_battles.unwrap_or(5)
        }
    }

    pub(super) fn has_handoff(&self) -> bool {
        self.settings.handoff != 0
    }

    pub(super) fn handoff(&mut self, reason: Option<&str>) -> bool {
        let should_swap = match self.settings.handoff {
            1 => reason == Some("已达到设置的次数"),
            2 => reason == Some("等待队长邀请或开战超时"),
            _ => false,
        };
        if self.swapped || !should_swap {
            return false;
        }
        self.swapped = true;
        self.recover();
        true
    }

    pub(super) fn is_capture(&self) -> bool {
        self.settings.plate != 0 && self.fallback == 0
    }

    pub(super) fn recover(&mut self) {
        self.selected_area = false;
        self.setting_ready = false;
        self.ball_clicks = 0;
        self.search_clicks = 0;
        self.repeats = 0;
        self.captured = None;
        self.buying = 0;
        self.invalid_counts = 0;
    }

    pub(super) fn after_battle(&mut self) {
        self.repeats = 0;
        self.captured = None;
        self.ball_clicks = 0;
        self.search_clicks = 0;
        self.buying = 0;
        self.fallback = self.fallback.saturating_sub(1);
    }

    pub(super) fn settlement(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
    ) -> Option<(Point, Option<bool>)> {
        let find = |key| rules.find(frame, key);
        let dismiss = Point { x: 506, y: 281 };
        if find("cap_success").is_some() {
            self.captured = Some(true);
            return Some((dismiss, Some(true)));
        }
        if find("cap_failure").is_some() {
            self.captured.get_or_insert(false);
            return Some((dismiss, Some(false)));
        }
        if self.settings.plate >= 2 && self.repeats < 10 {
            if let Some(point) = find("cap_again") {
                self.repeats += 1;
                self.captured.get_or_insert(false);
                return Some((point, Some(false)));
            }
        }
        if let Some(point) = find("battle_fail_abandon").or_else(|| find("battle_fail")) {
            self.captured.get_or_insert(false);
            return Some((point, Some(false)));
        }
        find("battle_success").map(|point| (point, None))
    }

    pub(super) fn capture_result(&self) -> Option<bool> {
        self.captured
    }

    pub(super) fn prepare(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        courtyard: bool,
        member: bool,
        read: &mut ReadText<'_>,
    ) -> Result<Option<Action>, String> {
        let find = |key| rules.find(frame, key);
        let click = |point: Option<Point>, message: &str| {
            Some(point.map_or(Action::Wait, |point| {
                Action::ClickWithProgress(point, message.into())
            }))
        };
        if !self.checked_memory {
            if find("mall_bondlings_on").is_some() {
                if let Some(value) = number(frame, [1137, 12, 125, 33], true, read)? {
                    self.checked_memory = true;
                    self.invalid_counts = 0;
                    if value >= self.settings.memory_limit {
                        return Ok(Some(Action::Done(format!(
                            "契忆已达到 {} 上限",
                            self.settings.memory_limit
                        ))));
                    }
                    return Ok(click(find("back"), &format!("查到契忆 {value}，返回")));
                }
                self.count_unreadable()?;
                return Ok(Some(Action::Wait));
            }
            if find("mall_sccales_check").is_some() {
                return Ok(click(find("mall_bondlings_sure"), "打开契灵商店"));
            }
            if find("check_mall").is_some() || find("check_mall_recommend").is_some() {
                return Ok(click(find("mall_sccales"), "进入商店兑换页"));
            }
            if courtyard {
                return Ok(click(find("main_goto_mall"), "从庭院进入商店，检查契忆"));
            }
            return Ok(click(find("back"), "返回，准备检查契忆"));
        }
        if find("check_mall").is_some()
            || find("mall_sccales_check").is_some()
            || find("mall_bondlings_on").is_some()
        {
            return Ok(click(find("back"), "退出商店"));
        }
        if member {
            return Ok(None);
        }
        if find("check_area").is_some() {
            self.selected_area = true;
            return Ok(click(
                Some(if self.settings.target < 4 {
                    Point { x: 682, y: 382 }
                } else {
                    Point { x: 749, y: 156 }
                }),
                "选择契灵地域",
            ));
        }
        if let Some(confirm) = find("caption_ensure") {
            let (selected, unselected) = match self.settings.plate {
                1 => ("c_low_true", "c_low_false"),
                2 => ("c_midum_true", "c_midum_false"),
                _ => ("c_high_true", "c_high_false"),
            };
            let mut toggle = find("c_auto_false").or_else(|| find("c_minimal_mode_disable"));
            if find(selected).is_none() {
                toggle = toggle.or_else(|| find(unselected));
                return Ok(click(toggle, "调整结契选项"));
            }
            toggle = toggle.or_else(|| match self.settings.plate {
                1 => find("c_continuous_disable").or_else(|| find("c_first_disable")),
                2 => find("c_continuous_enable").or_else(|| find("c_first_enable")),
                _ => None,
            });
            self.setting_ready = toggle.is_none();
            let message = if self.setting_ready {
                "确认结契设置"
            } else {
                "调整结契选项"
            };
            return Ok(click(toggle.or(Some(confirm)), message));
        }
        if find("ball_fire").is_some() {
            self.ball_clicks = 0;
            if self.is_capture() && !self.setting_ready {
                return Ok(click(find("click_caption"), "打开结契设置"));
            }
            return Ok(None);
        }
        if let Some(confirm) = find("stone_sure") {
            if self.settings.buy && self.buying < 4 {
                match number(frame, [1135, 16, 78, 32], true, read)? {
                    Some(0) => {}
                    Some(_) => {
                        self.buying += 1;
                        self.ball_clicks = 0;
                        if self.buying < 4 {
                            if let Some(plus) = find("buy_plus") {
                                return Ok(click(Some(plus), "增加鸣契石使用数量"));
                            }
                        }
                        return Ok(click(Some(confirm), "确认使用鸣契石"));
                    }
                    None => {
                        self.count_unreadable()?;
                        return Ok(Some(Action::Wait));
                    }
                }
            }
            self.ball_clicks = 3;
            return Ok(click(find("stone_close"), "关闭鸣契石弹窗"));
        }
        if self.buying > 0 {
            if let Some(point) =
                find("ui_confirm_samll").or_else(|| rules.find(frame, "instance_confirm"))
            {
                return Ok(click(Some(point), "确认鸣契石后续提示"));
            }
        }
        if find("bf_store").is_none() {
            return Ok(None);
        }
        if !self.selected_area {
            return Ok(click(find("ball_area"), "打开契灵地域选择"));
        }
        if !self.is_capture() {
            return Ok(None);
        }
        if self.ball_clicks >= 3 {
            if !self.settings.search
                || self.settings.common.mode != TeamMode::Solo
                || self.settings.handoff != 0
            {
                return Ok(Some(Action::Done("目标地域暂无所选契灵".into())));
            }
            self.fallback = 5 + (RandomState::new().hash_one("bondling") % 16) as u8;
            self.ball_clicks = 0;
            return Ok(Some(Action::Progress("暂无所选契灵，开始探查".into())));
        }
        let point = [
            Point { x: 241, y: 531 },
            Point { x: 451, y: 559 },
            Point { x: 700, y: 533 },
            Point { x: 955, y: 522 },
        ][usize::from(self.settings.target) % 4];
        self.ball_clicks += 1;
        Ok(click(Some(point), "选择目标契灵"))
    }

    fn count_unreadable(&mut self) -> Result<(), String> {
        self.invalid_counts += 1;
        if self.invalid_counts >= 5 {
            Err("未能识别契灵之境的资源数量".into())
        } else {
            Ok(())
        }
    }

    pub(super) fn challenge(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        capture: bool,
        read: &mut ReadText<'_>,
    ) -> Result<Action, String> {
        let find = |key| rules.find(frame, key);
        if !capture {
            if self.search_clicks >= 3 {
                self.search_clicks = 0;
                if self.fallback != 0 {
                    self.fallback = 0;
                    return Ok(Action::Progress("探查结束，重新查找契灵".into()));
                }
                return Ok(Action::Done("探查已达到地域上限".into()));
            }
            self.search_clicks += 1;
            return Ok(find("bf_searsh").map_or(Action::Wait, Action::Click));
        }
        let area = [[543, 14, 96, 33], [734, 19, 99, 25], [928, 17, 94, 30]]
            [usize::from(self.settings.plate.saturating_sub(1))];
        match number(frame, area, true, read)? {
            Some(0) => return Ok(Action::Done("所选式盘已用完".into())),
            Some(_) => {}
            None => {
                self.count_unreadable()?;
                return Ok(Action::Wait);
            }
        }
        match number(frame, [1186, 666, 65, 26], true, read)? {
            Some(0) => return Ok(Action::Done("所选契灵数量已用完".into())),
            Some(_) => {}
            None => {
                self.count_unreadable()?;
                return Ok(Action::Wait);
            }
        }
        self.invalid_counts = 0;
        Ok(find("ball_fire").map_or(Action::Wait, Action::Click))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_handoff_waits_for_the_first_leader_before_starting_its_own_turn() {
        let settings = BondlingSettings {
            handoff: 2,
            ..BondlingSettings::default()
        };
        let mut control = settings.common.clone();
        let mut run = BondlingRun::new(settings);
        run.configure(&mut control);
        assert_eq!(control.mode, TeamMode::Member);
        assert_eq!(run.phase_limit(), u32::MAX);

        assert!(run.handoff(Some("等待队长邀请或开战超时")));
        run.configure(&mut control);
        assert_eq!(control.mode, TeamMode::Leader);
        assert_eq!(run.phase_limit(), 5);
        assert!(!run.handoff(Some("已达到设置的次数")));
    }
}
