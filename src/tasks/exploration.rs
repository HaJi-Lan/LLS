use std::time::{Duration, Instant};

use image::GrayImage;
use serde::{Deserialize, Serialize};

use super::{
    common::buff::ExperienceGoldBonuses,
    common::invite::{BattleTaskSettings, ReadText, TeamMode},
    common::recognition::read_area,
    common::recognition::{counter_text, number},
    common::templates::Templates,
    common::Action,
    raid::ticket,
};
use crate::connections::Point;

pub const CHAPTERS: [&str; 28] = [
    "第一章",
    "第二章",
    "第三章",
    "第四章",
    "第五章",
    "第六章",
    "第七章",
    "第八章",
    "第九章",
    "第十章",
    "第十一章",
    "第十二章",
    "第十三章",
    "第十四章",
    "第十五章",
    "第十六章",
    "第十七章",
    "第十八章",
    "第十九章",
    "第二十章",
    "第二十一章",
    "第二十二章",
    "第二十三章",
    "第二十四章",
    "第二十五章",
    "第二十六章",
    "第二十七章",
    "第二十八章",
];
pub const BONUSES: [&str; 4] = [
    "金币加成 50%",
    "金币加成 100%",
    "经验加成 50%",
    "经验加成 100%",
];
pub const TARGETS: [&str; 4] = ["全部", "经验", "金币", "达摩"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExplorationSettings {
    pub common: BattleTaskSettings,
    pub chapter: u8,
    pub target: u8,
    pub auto_fill: bool,
    pub material: bool,
    pub bonuses: [bool; 4],
    pub max_battles: u32,
}

impl Default for ExplorationSettings {
    fn default() -> Self {
        let mut common = BattleTaskSettings::default();
        common.dungeon.limit_time = true;
        Self {
            common,
            chapter: 27,
            target: 0,
            auto_fill: false,
            material: false,
            bonuses: [false; 4],
            max_battles: 30,
        }
    }
}

impl ExplorationSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.common.validate()?;
        if self.chapter >= 28 || self.target >= 4 || self.max_battles > 999 {
            return Err("探索章节、怪物加成或挑战次数无效");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollSettings {
    pub raid_max_battles: Option<u32>,
    pub enabled: bool,
    pub minutes: u32,
    pub ticket_threshold: u8,
    pub random_wait: bool,
}

impl Default for ScrollSettings {
    fn default() -> Self {
        Self {
            raid_max_battles: None,
            enabled: true,
            minutes: 270,
            ticket_threshold: 25,
            random_wait: false,
        }
    }
}

impl ScrollSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.enabled {
            return Err("请先启用探索与突破联动");
        }
        if !(1..=10080).contains(&self.minutes)
            || self.ticket_threshold > 30
            || !(1..=30).contains(&self.raid_max_battles.unwrap_or(30))
        {
            return Err("绘卷总时长、突破次数或突破券切换门槛无效");
        }
        Ok(())
    }
}

pub(super) enum ExploreAction {
    Input(Action),
    Start(Point, &'static str),
    Raid,
    TicketPending,
}

#[derive(PartialEq, Eq)]
enum Fill {
    Open,
    Standby,
    Rarity,
    SkipAssigned,
    Add,
    Select,
    Done,
}

pub(super) struct ExplorationRun {
    settings: ExplorationSettings,
    scroll_threshold: Option<u8>,
    swipes: u8,
    chapter_swipes: u8,
    before_swipe: Option<Vec<u8>>,
    unchanged: u8,
    leaving_chapter: bool,
    fill: Fill,
    fill_attempts: u8,
    pending: Option<(Point, &'static str)>,
    map_entered: Option<Instant>,
    mate_missing_since: Option<Instant>,
    reinvite_deadline: Option<Instant>,
    unknown_since: Option<Instant>,
    bonuses: ExperienceGoldBonuses,
}

impl ExplorationRun {
    pub(super) fn new(settings: ExplorationSettings, scroll_threshold: Option<u8>) -> Self {
        Self {
            bonuses: ExperienceGoldBonuses::new(settings.bonuses),
            settings,
            scroll_threshold,
            swipes: 0,
            chapter_swipes: 0,
            before_swipe: None,
            unchanged: 0,
            leaving_chapter: false,
            fill: Fill::Open,
            fill_attempts: 0,
            pending: None,
            map_entered: None,
            mate_missing_since: None,
            reinvite_deadline: None,
            unknown_since: None,
        }
    }

    pub(super) fn in_chapter(frame: &GrayImage, rules: &Templates) -> bool {
        [
            "e_settings_button",
            "e_auto_rotate_on",
            "e_auto_rotate_off",
            "e_open_settings",
            "team_emoji_fight",
        ]
        .into_iter()
        .any(|key| rules.find(frame, key).is_some())
    }

    pub(super) fn world(frame: &GrayImage, rules: &Templates) -> bool {
        rules.find(frame, "explore").is_some()
            && ["exp_arrow_right", "exp_arrow_left", "e_open_folder"]
                .into_iter()
                .any(|key| rules.find(frame, key).is_some())
    }

    pub(super) fn clear_chapter(&mut self) {
        self.swipes = 0;
        self.before_swipe = None;
        self.unchanged = 0;
        self.leaving_chapter = false;
        self.fill = Fill::Open;
        self.fill_attempts = 0;
        self.pending = None;
        self.map_entered = None;
        self.mate_missing_since = None;
    }

    pub(super) fn pause_for(&mut self, duration: Duration) {
        if let Some(entered) = &mut self.map_entered {
            *entered += duration;
        }
        if let Some(since) = &mut self.mate_missing_since {
            *since += duration;
        }
        if let Some(deadline) = &mut self.reinvite_deadline {
            *deadline += duration;
        }
        if let Some(since) = &mut self.unknown_since {
            *since += duration;
        }
    }

    pub(super) fn recovery_due(&mut self, known: bool, now: Instant) -> bool {
        if known || self.settings.common.mode != TeamMode::Solo {
            self.unknown_since = None;
            return false;
        }
        now.duration_since(*self.unknown_since.get_or_insert(now)) >= Duration::from_secs(5)
    }

    pub(super) fn reset_buff_cursor(&mut self) {
        self.bonuses.reset();
    }

    pub(super) fn accepted_invite(&mut self) {
        self.reinvite_deadline = None;
    }

    pub(super) fn reinvite_expired(&self, now: Instant) -> bool {
        self.reinvite_deadline
            .is_some_and(|deadline| now >= deadline)
    }

    pub(super) fn buffs_changed(&self) -> bool {
        self.bonuses.needs_cleanup()
    }

    pub(super) fn buff(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        enable: bool,
        courtyard: bool,
    ) -> Option<Action> {
        self.bonuses
            .step(frame, rules, enable, courtyard || Self::world(frame, rules))
    }

    pub(super) fn step(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        read: &mut ReadText<'_>,
    ) -> Result<Option<ExploreAction>, String> {
        let find = |key| rules.find(frame, key);
        let input = |action| Ok(Some(ExploreAction::Input(action)));
        let click = |point| input(Action::Click(point));
        if let Some(confirm) = find("e_exit_confirm") {
            return if self.leaving_chapter {
                click(confirm)
            } else {
                input(find("ui_cancel").map_or(Action::Wait, Action::Click))
            };
        }
        let inside = Self::in_chapter(frame, rules);
        if inside || Self::world(frame, rules) || find("e_exploration_click").is_some() {
            self.unknown_since = None;
        }
        if !inside && Self::world(frame, rules) && find("e_exploration_click").is_none() {
            self.clear_chapter();
            if self.settings.common.mode == TeamMode::Member {
                return Ok(None);
            }
            if let Some(point) = find("exp_arrow_left").or_else(|| find("e_open_folder")) {
                if find("exp_arrow_right").is_none() {
                    return click(point);
                }
            }
            if find("check_main_title").is_none() && find("check_play_title").is_some() {
                return click(Point { x: 1108, y: 188 });
            }
            let lines = read_area(frame, [1064, 206, 121, 337], read)?;
            let target = CHAPTERS[usize::from(self.settings.chapter)];
            if let Some(line) = lines
                .iter()
                .find(|line| line.text.trim().replace(['名', '书'], "第") == target)
            {
                self.chapter_swipes = 0;
                return click(line.center);
            }
            if self.chapter_swipes >= 15 {
                return Err(format!("探索列表未找到{target}"));
            }
            self.chapter_swipes += 1;
            let lower = lines
                .iter()
                .find_map(|line| {
                    CHAPTERS
                        .iter()
                        .position(|chapter| *chapter == line.text.trim())
                })
                .is_some_and(|index| index > usize::from(self.settings.chapter));
            let (start, end) = if lower { (338, 454) } else { (496, 378) };
            return input(Action::Drag(
                Point { x: 1153, y: start },
                Point { x: 1153, y: end },
            ));
        }
        if !inside {
            if let Some(point) = find("exp_create_ensure") {
                return click(
                    find("ensure_private_false")
                        .or_else(|| find("ensure_private_false_2"))
                        .unwrap_or(point),
                );
            }
            if let Some(enter) = find("e_exploration_click") {
                if let Some(threshold) = self.scroll_threshold {
                    let mut count = None;
                    for area in [[929, 18, 74, 29], [927, 18, 76, 29]] {
                        count = counter_text(frame, area, read)?.as_deref().and_then(ticket);
                        if count.is_some() {
                            break;
                        }
                    }
                    match count {
                        Some(count) if count > 0 && count >= u32::from(threshold) => {
                            return Ok(Some(ExploreAction::Raid))
                        }
                        Some(_) => {}
                        None => return Ok(Some(ExploreAction::TicketPending)),
                    }
                }
                return match self.settings.common.mode {
                    TeamMode::Solo => {
                        let started = *self.map_entered.get_or_insert_with(Instant::now);
                        if started.elapsed() >= Duration::from_secs(12) {
                            return Err("探索章节入口加载超时".into());
                        }
                        click(enter)
                    }
                    TeamMode::Leader | TeamMode::Wild => {
                        input(find("exp_create_team").map_or(Action::Wait, Action::Click))
                    }
                    TeamMode::Member => input(find("back").map_or(Action::Wait, Action::Click)),
                };
            }
            return Ok(None);
        }
        self.map_entered = None;
        if let Some(point) = find("treasure_box_click").or_else(|| find("battle_reward")) {
            return click(point);
        }
        if let Some(point) = find("ui_confirm").or_else(|| find("ui_confirm_samll")) {
            return click(point);
        }
        if self.leaving_chapter {
            return input(find("back").map_or(Action::Wait, Action::Click));
        }
        if self.fill == Fill::Done && find("e_open_settings").is_some() {
            return input(find("e_sure_button").map_or(Action::Wait, Action::Click));
        }
        if self.settings.auto_fill && self.fill != Fill::Done {
            return input(self.fill(frame, rules, read)?);
        }
        if let Some(point) = find("e_auto_rotate_off") {
            return click(point);
        }
        if self.settings.common.mode != TeamMode::Solo {
            if find("team_emoji").is_some() || find("team_emoji_fight").is_some() {
                self.mate_missing_since = None;
            } else if self
                .mate_missing_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= Duration::from_secs(3)
            {
                self.leaving_chapter = true;
                if self.settings.common.mode == TeamMode::Member {
                    self.reinvite_deadline = Some(Instant::now() + Duration::from_secs(50));
                }
                return input(find("back").map_or(Action::Wait, Action::Click));
            }
        }
        if self.settings.common.mode == TeamMode::Member {
            return Ok(None);
        }
        if let Some((point, key)) = self.pending.take() {
            let x = point.x.saturating_sub(48);
            let y = point.y.saturating_sub(48);
            if let Some(point) = rules.find_in(frame, key, [x, y, 96, 96]) {
                self.swipes = 0;
                self.unchanged = 0;
                self.before_swipe = None;
                return Ok(Some(ExploreAction::Start(point, key)));
            }
        }
        let fight = find("boss_battle_button")
            .map(|point| (point, "boss_battle_button"))
            .or_else(|| {
                let key = "normal_battle_button";
                let point = if self.settings.target == 0 {
                    find(key)
                } else {
                    let icon = find(
                        ["up_exp", "up_coin", "up_daruma"][usize::from(self.settings.target - 1)],
                    )?;
                    let y = icon.y.saturating_sub(300);
                    rules.find_in(
                        frame,
                        key,
                        [
                            icon.x.saturating_sub(95),
                            y,
                            190,
                            icon.y.saturating_sub(y + 20),
                        ],
                    )
                };
                point.map(|point| (point, key))
            });
        if let Some(target) = fight {
            self.pending = Some(target);
            return input(Action::Wait);
        }
        let samples: Vec<u8> = (160..440)
            .step_by(28)
            .flat_map(|y| {
                (170..1110)
                    .step_by(52)
                    .map(move |x| frame.get_pixel(x, y)[0])
            })
            .collect();
        if self.before_swipe.as_ref().is_some_and(|before| {
            let sum: usize = before
                .iter()
                .zip(&samples)
                .map(|(&a, &b)| usize::from(a.abs_diff(b)))
                .sum();
            sum < samples.len() * 12
        }) {
            self.unchanged += 1;
        } else {
            self.unchanged = 0;
        }
        if self.unchanged >= 2 || self.swipes >= 14 {
            self.leaving_chapter = true;
            return input(find("back").map_or(Action::Wait, Action::Click));
        }
        self.before_swipe = Some(samples);
        self.swipes += 1;
        input(Action::Drag(
            Point { x: 1103, y: 158 },
            Point { x: 407, y: 150 },
        ))
    }

    fn fill(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        read: &mut ReadText<'_>,
    ) -> Result<Action, String> {
        let find = |key| rules.find(frame, key);
        if self.fill == Fill::Open && find("e_open_settings").is_none() {
            return Ok(Action::Click(Point { x: 65, y: 672 }));
        }
        if find("e_open_settings").is_none() {
            return Ok(Action::Wait);
        }
        let quantity = number(frame, [1092, 122, 69, 32], true, read)?;
        if quantity.is_some_and(|value| value >= 40) {
            self.fill = Fill::Done;
            return Ok(find("e_sure_button").map_or(Action::Wait, Action::Click));
        }
        self.fill_attempts += 1;
        if self.fill_attempts > 90 {
            return Err("探索候补式神补充超时".into());
        }
        Ok(match self.fill {
            Fill::Open => {
                self.fill = Fill::Standby;
                Action::Click(Point { x: 798, y: 272 })
            }
            Fill::Standby => {
                self.fill = Fill::Rarity;
                Action::Click(Point { x: 63, y: 652 })
            }
            Fill::Rarity => {
                let rule = if self.settings.material {
                    "rs_material"
                } else {
                    "rs_n"
                };
                find(rule).map_or(Action::Wait, |point| {
                    self.fill = Fill::SkipAssigned;
                    Action::Click(point)
                })
            }
            Fill::SkipAssigned if find("e_ratate_exsit").is_some() => {
                Action::Drag(Point { x: 900, y: 597 }, Point { x: 361, y: 594 })
            }
            Fill::SkipAssigned | Fill::Add => {
                self.fill = Fill::Select;
                Action::Drag(Point { x: 987, y: 592 }, Point { x: 899, y: 594 })
            }
            Fill::Select => {
                self.fill = Fill::Add;
                Action::Click(Point { x: 527, y: 592 })
            }
            Fill::Done => Action::Wait,
        })
    }
}
