use image::GrayImage;

use super::{templates::Templates, Action};
use crate::connections::Point;

pub(in crate::tasks) enum BuffSwitch {
    Set,
    Toggle(Point),
    Hidden,
}

pub(in crate::tasks) fn locate_switch(
    rules: &Templates,
    frame: &GrayImage,
    row: Point,
    enabled: bool,
) -> BuffSwitch {
    let roi = [row.x + 364, row.y.saturating_sub(20), 80, 40];
    let (on, off) = if enabled {
        ("open_yellow", "close_red")
    } else {
        ("close_red", "open_yellow")
    };
    let desired = rules.score_in(frame, on, roi);
    let other = rules.score_in(frame, off, roi);
    if desired.is_some_and(|(score, _)| score > other.map_or(0.0, |(score, _)| score)) {
        BuffSwitch::Set
    } else if let Some((_, point)) = other {
        BuffSwitch::Toggle(point)
    } else {
        BuffSwitch::Hidden
    }
}

pub(in crate::tasks) struct ExperienceGoldBonuses {
    selected: [bool; 4],
    active: [bool; 4],
    index: usize,
    closing: bool,
}

impl ExperienceGoldBonuses {
    pub(in crate::tasks) fn new(selected: [bool; 4]) -> Self {
        Self {
            selected,
            active: [false; 4],
            index: 0,
            closing: false,
        }
    }

    pub(in crate::tasks) fn reset(&mut self) {
        self.index = 0;
        self.closing = false;
    }

    pub(in crate::tasks) fn needs_cleanup(&self) -> bool {
        self.active.into_iter().any(|value| value)
    }

    pub(in crate::tasks) fn step(
        &mut self,
        frame: &GrayImage,
        rules: &Templates,
        enable: bool,
        can_open: bool,
    ) -> Option<Action> {
        let find = |key| rules.find(frame, key);
        if self.closing {
            if find("cloud").is_none() {
                self.closing = false;
                return None;
            }
            return Some(
                find("buff_1")
                    .or_else(|| find("buff_exploration"))
                    .map_or(Action::Wait, Action::Click),
            );
        }
        let enabled = if enable { self.selected } else { self.active };
        let Some(index) = (self.index..4).find(|&index| enabled[index]) else {
            if find("cloud").is_some() && self.index > 0 {
                self.closing = true;
                return self.step(frame, rules, enable, can_open);
            }
            return None;
        };
        let Some(_) = find("cloud") else {
            return Some(if can_open {
                find("buff_1")
                    .or_else(|| find("buff_exploration"))
                    .map_or(Action::Wait, Action::Click)
            } else {
                find("back").map_or(Action::Wait, Action::Click)
            });
        };
        let key = ["gold_50", "gold_100", "exp_50", "exp_100"][index];
        let Some(row) = find(key) else {
            return Some(Action::Drag(
                Point { x: 580, y: 470 },
                Point { x: 580, y: 150 },
            ));
        };
        Some(match locate_switch(rules, frame, row, enable) {
            BuffSwitch::Set => {
                self.index = index + 1;
                self.active[index] = enable;
                Action::Wait
            }
            BuffSwitch::Toggle(point) => {
                self.active[index] |= enable;
                Action::Click(point)
            }
            BuffSwitch::Hidden => Action::Wait,
        })
    }
}
