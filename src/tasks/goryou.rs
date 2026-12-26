use std::{collections::hash_map::RandomState, hash::BuildHasher};

use crate::connections::Point;

pub const GORYOU: [&str; 5] = ["随机", "暗神龙", "暗白藏主", "暗黑豹", "暗孔雀"];

pub(super) fn parse_ticket(text: &str) -> Option<u32> {
    let text = text.trim();
    if (text.len() > 1 && text.starts_with('0')) || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}
pub(super) fn goryou_stage(stage: u8) -> Point {
    let index = if stage == 0 {
        (RandomState::new().hash_one("goryou") % 4) as usize
    } else {
        usize::from(stage - 1)
    };
    [
        Point { x: 213, y: 302 },
        Point { x: 519, y: 260 },
        Point { x: 824, y: 301 },
        Point { x: 1128, y: 270 },
    ][index]
}

#[derive(Default)]
pub(super) struct TicketCheck {
    pub previous: Option<u32>,
    sample: Option<u32>,
    repetitions: u8,
    attempts: u8,
}

impl TicketCheck {
    pub(super) fn observe(&mut self, observed: Option<u32>) -> Result<Option<u32>, String> {
        self.attempts += 1;
        let valid = observed.filter(|value| {
            self.previous
                .is_none_or(|previous| previous.checked_sub(1) == Some(*value))
        });
        self.repetitions = match valid {
            None => 0,
            Some(_) if valid == self.sample => self.repetitions + 1,
            Some(_) => 1,
        };
        self.sample = valid;
        if valid.is_some_and(|value| self.repetitions >= if value == 0 { 3 } else { 2 }) {
            let previous = self.previous;
            *self = Self {
                previous,
                ..Self::default()
            };
            Ok(valid)
        } else if self.attempts >= 5 {
            Err("五次识别内未能确认御灵门票数量".into())
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tickets_require_consecutive_samples_and_the_expected_decrement() {
        assert_eq!(parse_ticket(" 0 "), Some(0));
        assert_eq!(parse_ticket("03"), None);
        assert_eq!(parse_ticket("+3"), None);
        let mut check = TicketCheck::default();
        assert_eq!(check.observe(Some(2)).unwrap(), None);
        assert_eq!(check.observe(Some(2)).unwrap(), Some(2));
        check.previous = Some(2);
        assert_eq!(check.observe(Some(1)).unwrap(), None);
        assert_eq!(check.observe(Some(2)).unwrap(), None);
        assert_eq!(check.observe(Some(1)).unwrap(), None);
        assert_eq!(check.observe(Some(1)).unwrap(), Some(1));
        check.previous = Some(1);
        assert_eq!(check.observe(Some(0)).unwrap(), None);
        assert_eq!(check.observe(Some(0)).unwrap(), None);
        assert_eq!(check.observe(Some(0)).unwrap(), Some(0));
    }
}
