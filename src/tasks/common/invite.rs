use std::time::{Duration, Instant};

use image::{imageops, GrayImage, RgbImage};
use serde::{Deserialize, Serialize};

use super::battle::{BattleSettings, DungeonSettings};
use super::templates::Templates;
use crate::{
    connections::Point,
    ocr::{ReadMode, TextLine},
};

const RETRY_INTERVAL: Duration = Duration::from_secs(20);
const TABS: [[u32; 4]; 4] = [
    [346, 94, 98, 41],
    [463, 94, 97, 43],
    [580, 87, 91, 51],
    [688, 91, 74, 45],
];
const COLUMNS: [[u32; 4]; 2] = [[434, 185, 189, 345], [729, 184, 196, 346]];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamMode {
    #[default]
    Solo,
    Leader,
    Member,
    Wild,
}

impl TeamMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Solo => "单独刷",
            Self::Leader => "队长",
            Self::Member => "队员",
            Self::Wild => "公开野队",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InviteCount {
    #[default]
    One,
    Two,
}

impl InviteCount {
    pub fn label(self) -> &'static str {
        match self {
            Self::One => "1 人",
            Self::Two => "2 人",
        }
    }

    fn number(self) -> usize {
        match self {
            Self::One => 1,
            Self::Two => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindMode {
    #[default]
    AutoFind,
    RecentFriend,
}

impl FindMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::AutoFind => "自动查找",
            Self::RecentFriend => "最近好友",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BattleTaskSettings {
    pub mode: TeamMode,
    pub invite: InviteSettings,
    pub dungeon: DungeonSettings,
    pub battle: BattleSettings,
}

impl BattleTaskSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        let first = self.invite.friend_1.trim();
        let second = self.invite.friend_2.trim();
        if self.mode == TeamMode::Leader {
            if first.is_empty() || (self.invite.count == InviteCount::Two && second.is_empty()) {
                return Err("队长模式需要填写要邀请的队友全名");
            }
            if self.invite.count == InviteCount::Two && first == second {
                return Err("两名队友的全名需要不同");
            }
        }
        if self.mode != TeamMode::Solo && !(1..86_400).contains(&self.invite.wait_seconds) {
            return Err("等待时间需要介于 00:00:01 和 23:59:59 之间");
        }
        self.dungeon.validate()?;
        self.battle.validate()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InviteSettings {
    pub count: InviteCount,
    pub friend_1: String,
    pub friend_2: String,
    pub find_mode: FindMode,
    pub wait_seconds: u32,
    pub default_invite: bool,
}

impl Default for InviteSettings {
    fn default() -> Self {
        Self {
            count: InviteCount::One,
            friend_1: String::new(),
            friend_2: String::new(),
            find_mode: FindMode::AutoFind,
            wait_seconds: 120,
            default_invite: true,
        }
    }
}

pub(in crate::tasks) type ReadText<'a> =
    dyn FnMut(&RgbImage, ReadMode) -> Result<Vec<TextLine>, String> + 'a;

pub(in crate::tasks) enum RoomAction {
    Wait,
    Click(Point),
    Challenge(Point),
    Progress(String),
    Left,
}

enum Dialog {
    Closed,
    Opening,
    Searching {
        tabs: Vec<Point>,
        index: usize,
        misses: u8,
    },
    Selecting {
        point: Point,
        tries: u8,
    },
    Closing,
}

pub(in crate::tasks) struct Leader {
    config: InviteSettings,
    layout: RoomLayout,
    templates: Templates,
    room_deadline: Option<Instant>,
    next_round: Instant,
    next_friend: Instant,
    friend_index: usize,
    dialog: Dialog,
    ready_frames: u8,
    leave_deadline: Option<Instant>,
    leave_clicked: bool,
    timed_out: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoomLayout {
    Standard,
    Bondling,
    Exploration,
}

impl Leader {
    pub(in crate::tasks) fn templates(&self) -> &Templates {
        &self.templates
    }

    pub(in crate::tasks) fn new(config: InviteSettings) -> Result<Self, String> {
        let mut leader = Self {
            config,
            layout: RoomLayout::Standard,
            templates: Templates::load(include_str!(
                "../../../assets/tasks/common/invite-rules.json"
            ))?,
            room_deadline: None,
            next_round: Instant::now(),
            next_friend: Instant::now(),
            friend_index: 0,
            dialog: Dialog::Closed,
            ready_frames: 0,
            leave_deadline: None,
            leave_clicked: false,
            timed_out: false,
        };
        leader.reset(false);
        Ok(leader)
    }

    pub(in crate::tasks) fn two_player(config: InviteSettings) -> Result<Self, String> {
        let mut leader = Self::new(config)?;
        leader.layout = RoomLayout::Bondling;
        Ok(leader)
    }

    pub(in crate::tasks) fn exploration(mut config: InviteSettings) -> Result<Self, String> {
        config.count = InviteCount::One;
        let mut leader = Self::new(config)?;
        leader.layout = RoomLayout::Exploration;
        Ok(leader)
    }

    pub(in crate::tasks) fn reset(&mut self, after_battle: bool) {
        let now = Instant::now();
        self.room_deadline = None;
        self.next_round = if after_battle {
            now + RETRY_INTERVAL
        } else {
            now
        };
        self.next_friend = now;
        self.friend_index = self.config.count.number();
        self.dialog = Dialog::Closed;
        self.ready_frames = 0;
        self.leave_deadline = None;
        self.leave_clicked = false;
        self.timed_out = false;
    }

    pub(in crate::tasks) fn pause_for(&mut self, delay: Duration) {
        if let Some(deadline) = &mut self.room_deadline {
            *deadline += delay;
        }
        if let Some(deadline) = &mut self.leave_deadline {
            *deadline += delay;
        }
        self.next_round += delay;
        self.next_friend += delay;
    }

    pub(in crate::tasks) fn in_room(&self, frame: &GrayImage) -> bool {
        ["gi_in_room", "gi_emoji_1", "gi_emoji_2", "gi_speak"]
            .into_iter()
            .any(|key| self.templates.find(frame, key).is_some())
    }

    pub(in crate::tasks) fn on_team_page(&self, frame: &GrayImage) -> bool {
        self.templates.find(frame, "check_team").is_some()
    }

    pub(in crate::tasks) fn create_room(&self, frame: &GrayImage) -> Option<Point> {
        self.create_room_with_privacy(frame, true)
    }

    pub(in crate::tasks) fn create_room_with_privacy(
        &self,
        frame: &GrayImage,
        private_room: bool,
    ) -> Option<Point> {
        let find = |key| self.templates.find(frame, key);
        let score = |key| {
            self.templates
                .score(frame, key)
                .map_or(0.0, |(score, _)| score)
        };
        for (create, private, public) in [
            ("create_ensure", "ensure_private", "ensure_private_false"),
            (
                "create_ensure_2",
                "ensure_private_2",
                "ensure_private_false_2",
            ),
        ] {
            if let Some(confirm) = find(create) {
                let checked = score(private);
                let unchecked = score(public);
                let (desired, other, toggle) = if private_room {
                    (checked, unchecked, public)
                } else {
                    (unchecked, checked, private)
                };
                return if desired > other {
                    Some(confirm)
                } else if other > desired {
                    find(toggle)
                } else {
                    None
                };
            }
        }
        if self.on_team_page(frame) {
            return find("create_room");
        }
        None
    }

    pub(in crate::tasks) fn rematch(&self, frame: &GrayImage, finished: bool) -> Option<Point> {
        let find = |key| self.templates.find(frame, key);
        let confirm = find("ui_confirm")?;
        if finished {
            return find("ui_cancel").or(Some(confirm));
        }
        let checked = self.templates.score(frame, "ui_check");
        let unchecked = self.templates.score(frame, "ui_uncheck");
        match (checked, unchecked, self.config.default_invite) {
            (Some((score, point)), other, false) if score > other.map_or(0.0, |pair| pair.0) => {
                Some(point)
            }
            (other, Some((score, point)), true) if score > other.map_or(0.0, |pair| pair.0) => {
                Some(point)
            }
            _ => Some(confirm),
        }
    }

    pub(in crate::tasks) fn has_rematch_options(&self, frame: &GrayImage) -> bool {
        self.templates.find(frame, "ui_check").is_some()
            || self.templates.find(frame, "ui_uncheck").is_some()
    }

    pub(in crate::tasks) fn active(&self) -> bool {
        self.room_deadline.is_some() || self.leave_deadline.is_some()
    }

    pub(in crate::tasks) fn leave_member(
        &mut self,
        frame: &GrayImage,
        now: Instant,
    ) -> Result<RoomAction, String> {
        let in_room = self.in_room(frame);
        self.leave(frame, now, in_room)
    }

    pub(in crate::tasks) fn retry_challenge(&self, frame: &GrayImage) -> RoomAction {
        self.challenge(
            frame,
            [
                self.templates.find(frame, "add_1"),
                self.templates.find(frame, "add_2"),
            ],
        )
        .map_or(RoomAction::Wait, RoomAction::Challenge)
    }

    fn challenge(&self, frame: &GrayImage, empty: [Option<Point>; 2]) -> Option<Point> {
        let slots = match self.layout {
            RoomLayout::Standard => &empty[..],
            RoomLayout::Bondling => &empty[..1],
            RoomLayout::Exploration => &empty[1..],
        };
        let occupied = slots.iter().filter(|slot| slot.is_none()).count();
        if occupied < self.config.count.number() {
            return None;
        }
        let (score, point) = self.templates.score(frame, "fire")?;
        let disabled = self.templates.score(frame, "fire_fail");
        disabled
            .is_none_or(|(disabled, _)| score > disabled + 0.05)
            .then_some(point)
    }

    pub(in crate::tasks) fn step(
        &mut self,
        frame: &GrayImage,
        now: Instant,
        finished: bool,
        read: &mut ReadText<'_>,
    ) -> Result<RoomAction, String> {
        let in_room = self.in_room(frame);
        if self.room_deadline.is_none() && in_room {
            self.room_deadline = Some(now + Duration::from_secs(self.config.wait_seconds.into()));
        }
        self.timed_out |= self.room_deadline.is_some_and(|deadline| now >= deadline) && !finished;
        if finished || self.timed_out {
            return self.leave(frame, now, in_room);
        }

        if let Some(confirm) = self.templates.find(frame, "invite_ensure") {
            self.ready_frames = 0;
            return self.invite_dialog(frame, confirm, read);
        }
        if self.templates.find(frame, "load_friend").is_some() {
            return Ok(RoomAction::Wait);
        }
        if !in_room {
            self.ready_frames = 0;
            if self.templates.find(frame, "matching").is_some() || self.on_team_page(frame) {
                return Err("八岐大蛇队伍房间已关闭".into());
            }
            return Ok(RoomAction::Wait);
        }

        if !matches!(self.dialog, Dialog::Closed | Dialog::Opening) {
            self.dialog = Dialog::Closed;
            self.friend_index += 1;
            self.next_friend = now + Duration::from_secs(3);
        }
        let left = self.templates.find(frame, "add_1");
        let right = (self.layout != RoomLayout::Bondling)
            .then(|| self.templates.find(frame, "add_2"))
            .flatten();
        if let Some(point) = self.challenge(frame, [left, right]) {
            self.ready_frames += 1;
            if self.ready_frames >= 2 {
                self.ready_frames = 0;
                return Ok(RoomAction::Challenge(point));
            }
            return Ok(RoomAction::Wait);
        }
        self.ready_frames = 0;

        if self.friend_index >= self.config.count.number() && now >= self.next_round {
            self.friend_index = 0;
            self.next_round = now + RETRY_INTERVAL;
            return Ok(RoomAction::Progress("队长正在邀请队友".into()));
        }
        if self.friend_index < self.config.count.number() && now >= self.next_friend {
            let slot = if self.layout == RoomLayout::Exploration {
                right
            } else {
                right.or(left)
            };
            if let Some(point) = slot {
                self.dialog = Dialog::Opening;
                return Ok(RoomAction::Click(point));
            }
        }
        Ok(RoomAction::Wait)
    }

    fn invite_dialog(
        &mut self,
        frame: &GrayImage,
        confirm: Point,
        read: &mut ReadText<'_>,
    ) -> Result<RoomAction, String> {
        let dialog = std::mem::replace(&mut self.dialog, Dialog::Closing);
        let action = match dialog {
            Dialog::Opening => {
                let has_recent = self.config.find_mode == FindMode::RecentFriend;
                let mut tabs = Vec::new();
                let areas: &[[u32; 4]] = if self.layout == RoomLayout::Bondling {
                    &[[357, 89, 100, 54], [472, 88, 100, 54]]
                } else {
                    &TABS
                };
                let mut recent = None;
                for &area in areas {
                    let lines = read(&crop(frame, area), ReadMode::SingleLine)?;
                    if lines.iter().any(|line| {
                        let label = line.text.trim().replace([' ', '、'], "");
                        if has_recent && self.layout == RoomLayout::Standard {
                            label == "最近"
                        } else {
                            matches!(
                                label.as_str(),
                                "最近" | "好友" | "寮友" | "跨区" | "蔡友" | "察友" | "路区" | "区"
                            )
                        }
                    }) {
                        let point = Point {
                            x: area[0] + area[2] / 2,
                            y: area[1] + area[3] / 2,
                        };
                        if has_recent && lines.iter().any(|line| line.text.trim() == "最近") {
                            recent = Some(point);
                        } else {
                            tabs.push(point);
                        }
                    }
                }
                if let Some(point) = recent {
                    tabs.insert(0, point);
                }
                if let Some(&point) = tabs.first() {
                    self.dialog = Dialog::Searching {
                        tabs,
                        index: 0,
                        misses: 0,
                    };
                    RoomAction::Click(point)
                } else {
                    RoomAction::Progress("未识别到可用的好友分类，稍后重试".into())
                }
            }
            Dialog::Searching {
                tabs,
                index,
                misses,
            } => {
                let name = if self.friend_index == 0 {
                    self.config.friend_1.trim()
                } else {
                    self.config.friend_2.trim()
                };
                if let Some(point) = find_name(frame, name, read)? {
                    self.dialog = Dialog::Selecting { point, tries: 1 };
                    RoomAction::Click(point)
                } else if misses == 0 {
                    self.dialog = Dialog::Searching {
                        tabs,
                        index,
                        misses: 1,
                    };
                    RoomAction::Wait
                } else if let Some(&point) = tabs.get(index + 1) {
                    self.dialog = Dialog::Searching {
                        tabs,
                        index: index + 1,
                        misses: 0,
                    };
                    RoomAction::Click(point)
                } else {
                    RoomAction::Progress(format!("当前好友列表未找到队友「{name}」，稍后重试"))
                }
            }
            Dialog::Selecting { point, tries } => {
                let column = if point.x < 650 { 585 } else { 880 };
                let y = point.y.saturating_sub(45);
                if self
                    .templates
                    .find_in(frame, "selected", [column, y, 65, 90])
                    .is_some()
                {
                    RoomAction::Click(confirm)
                } else if tries < 2 {
                    self.dialog = Dialog::Selecting {
                        point,
                        tries: tries + 1,
                    };
                    RoomAction::Click(point)
                } else {
                    RoomAction::Progress("无法确认已选中队友，稍后重试".into())
                }
            }
            Dialog::Closed | Dialog::Closing => RoomAction::Click(confirm),
        };
        Ok(action)
    }

    fn leave(
        &mut self,
        frame: &GrayImage,
        now: Instant,
        in_room: bool,
    ) -> Result<RoomAction, String> {
        let deadline = *self
            .leave_deadline
            .get_or_insert(now + Duration::from_secs(15));
        let find = |key| self.templates.find(frame, key);
        if now >= deadline {
            return Err(if self.timed_out {
                "等待队友加入超时，未能确认已退出房间"
            } else {
                "已达到运行次数，未能确认已退出队伍"
            }
            .into());
        }
        if let Some(point) = find("invite_ensure") {
            return Ok(RoomAction::Click(point));
        }
        if find("load_friend").is_some() {
            return Ok(RoomAction::Wait);
        }
        if self.leave_clicked {
            if let Some(point) = find("ui_confirm") {
                return Ok(RoomAction::Click(point));
            }
        }
        if in_room || self.on_team_page(frame) {
            let back = if in_room {
                "back_yellow"
            } else {
                "gr_back_yellow"
            };
            if let Some(point) = find(back) {
                self.leave_clicked = true;
                return Ok(RoomAction::Click(point));
            }
            return Ok(RoomAction::Wait);
        }
        if !self.leave_clicked && self.room_deadline.is_some() {
            return Ok(RoomAction::Wait);
        }
        if self.timed_out {
            Err("等待队友加入超时".into())
        } else {
            Ok(RoomAction::Left)
        }
    }
}

fn crop(frame: &GrayImage, [x, y, width, height]: [u32; 4]) -> RgbImage {
    image::DynamicImage::ImageLuma8(imageops::crop_imm(frame, x, y, width, height).to_image())
        .into_rgb8()
}

fn find_name(
    frame: &GrayImage,
    name: &str,
    read: &mut ReadText<'_>,
) -> Result<Option<Point>, String> {
    for area in COLUMNS {
        let lines = read(&crop(frame, area), ReadMode::DetectLines)?;
        if let Some(line) = lines.iter().find(|line| line.text.trim() == name) {
            return Ok(Some(Point {
                x: area[0] + line.center.x,
                y: area[1] + line.center.y,
            }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(leader: &Leader, rules: &[(&str, i64, i64)]) -> GrayImage {
        let mut frame = GrayImage::new(1280, 720);
        for &(key, x, y) in rules {
            imageops::replace(&mut frame, &leader.templates.0[key].image, x, y);
        }
        frame
    }

    fn line(text: &str, x: u32, y: u32) -> TextLine {
        TextLine {
            text: text.into(),
            center: Point { x, y },
        }
    }

    #[test]
    fn recent_friend_search_uses_exact_names_and_confirms_both_invitations() {
        let mut leader = Leader::new(InviteSettings {
            count: InviteCount::Two,
            friend_1: "队友甲".into(),
            friend_2: "队友乙".into(),
            find_mode: FindMode::RecentFriend,
            ..Default::default()
        })
        .unwrap();
        let room = frame(
            &leader,
            &[
                ("gi_in_room", 92, 17),
                ("add_1", 596, 241),
                ("add_2", 1013, 203),
                ("fire_fail", 1177, 604),
            ],
        );
        let dialog = frame(&leader, &[("invite_ensure", 517, 553)]);
        let selected_left = frame(
            &leader,
            &[("invite_ensure", 517, 553), ("selected", 600, 373)],
        );
        let selected_right = frame(
            &leader,
            &[("invite_ensure", 517, 553), ("selected", 895, 373)],
        );
        let mut now = Instant::now();
        let mut no_read = |_: &RgbImage, _: ReadMode| unreachable!();
        assert!(matches!(
            leader.step(&room, now, false, &mut no_read),
            Ok(RoomAction::Progress(_))
        ));
        for (index, selected) in [&selected_left, &selected_right].into_iter().enumerate() {
            assert!(matches!(
                leader.step(&room, now, false, &mut no_read),
                Ok(RoomAction::Click(Point { x: 1063, y: 253 }))
            ));
            let mut tab = 0;
            let mut read_tab = |_: &RgbImage, _: ReadMode| {
                let label = ["好友", "最近", "寮友", "跨区"][tab];
                tab += 1;
                Ok(vec![line(label, 10, 10)])
            };
            assert!(matches!(
                leader.step(&dialog, now, false, &mut read_tab),
                Ok(RoomAction::Click(Point { x: 511, .. }))
            ));
            let mut column = 0;
            let mut read_name = |_: &RgbImage, _: ReadMode| {
                column += 1;
                Ok(vec![line(
                    match (index, column) {
                        (0, _) => "队友甲",
                        (_, 1) => "队友乙的小号",
                        _ => "队友乙",
                    },
                    60,
                    194,
                )])
            };
            let expected_x = if index == 0 { 494 } else { 789 };
            assert!(matches!(leader.step(&dialog, now, false, &mut read_name),
                Ok(RoomAction::Click(Point { x, .. })) if x == expected_x));
            assert!(matches!(
                leader.step(selected, now, false, &mut no_read),
                Ok(RoomAction::Click(Point { x: 583, y: 583 }))
            ));
            assert!(matches!(
                leader.step(&room, now, false, &mut no_read),
                Ok(RoomAction::Wait)
            ));
            now += Duration::from_secs(3);
        }
        let one_joined = frame(
            &leader,
            &[
                ("gi_in_room", 92, 17),
                ("add_1", 596, 241),
                ("fire", 1179, 602),
            ],
        );
        assert!(matches!(
            leader.step(&one_joined, now, false, &mut no_read),
            Ok(RoomAction::Wait)
        ));
        let full = frame(&leader, &[("gi_in_room", 92, 17), ("fire", 1179, 602)]);
        assert!(matches!(
            leader.step(&full, now, false, &mut no_read),
            Ok(RoomAction::Wait)
        ));
        assert!(matches!(
            leader.step(&full, now, false, &mut no_read),
            Ok(RoomAction::Challenge(_))
        ));
    }

    #[test]
    fn invitation_retries_and_timeout_exits_the_room() {
        let mut leader = Leader::new(InviteSettings {
            friend_1: "队友".into(),
            wait_seconds: 30,
            ..Default::default()
        })
        .unwrap();
        let room = frame(
            &leader,
            &[
                ("gi_in_room", 92, 17),
                ("back_yellow", 19, 13),
                ("add_1", 596, 241),
                ("add_2", 1013, 203),
                ("fire_fail", 1177, 604),
            ],
        );
        let now = Instant::now();
        let mut no_read = |_: &RgbImage, _: ReadMode| unreachable!();
        assert!(matches!(
            leader.step(&room, now, false, &mut no_read),
            Ok(RoomAction::Progress(_))
        ));
        leader.friend_index = 1;
        assert!(matches!(
            leader.step(&room, now + Duration::from_secs(19), false, &mut no_read),
            Ok(RoomAction::Wait)
        ));
        assert!(matches!(
            leader.step(&room, now + RETRY_INTERVAL, false, &mut no_read),
            Ok(RoomAction::Progress(_))
        ));
        let deadline = now + Duration::from_secs(30);
        assert!(matches!(
            leader.step(&room, deadline, false, &mut no_read),
            Ok(RoomAction::Click(Point { x: 48, y: 40 }))
        ));
        let confirm = frame(&leader, &[("ui_confirm", 664, 407)]);
        assert!(matches!(
            leader.step(&confirm, deadline, false, &mut no_read),
            Ok(RoomAction::Click(_))
        ));
        let outside = GrayImage::new(1280, 720);
        assert_eq!(
            leader
                .step(&outside, deadline, false, &mut no_read)
                .err()
                .as_deref(),
            Some("等待队友加入超时")
        );
    }

    #[test]
    fn room_creation_checks_the_private_option_and_rematch_toggles_the_checkbox() {
        let mut leader = Leader::new(InviteSettings::default()).unwrap();
        let public = frame(
            &leader,
            &[
                ("create_ensure", 813, 560),
                ("ensure_private_false", 747, 489),
            ],
        );
        let private = frame(
            &leader,
            &[("create_ensure", 813, 560), ("ensure_private", 748, 489)],
        );
        assert!(matches!(
            leader.create_room(&public),
            Some(Point { x: 765, y: 509 })
        ));
        assert!(matches!(
            leader.create_room(&private),
            Some(Point { x: 877, y: 591 })
        ));
        let unchecked = frame(
            &leader,
            &[("ui_confirm", 664, 407), ("ui_uncheck", 545, 343)],
        );
        let checked = frame(&leader, &[("ui_confirm", 664, 407), ("ui_check", 564, 341)]);
        assert!(matches!(
            leader.rematch(&unchecked, false),
            Some(Point { x: 563, y: 360 })
        ));
        assert!(matches!(
            leader.rematch(&checked, false),
            Some(Point { x: 753, y: 440 })
        ));
        leader.config.default_invite = false;
        assert!(matches!(
            leader.rematch(&checked, false),
            Some(Point { x: 584, y: 360 })
        ));
        assert!(matches!(
            leader.rematch(&unchecked, false),
            Some(Point { x: 753, y: 440 })
        ));
    }
}
