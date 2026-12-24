use image::GrayImage;

use super::templates::Templates;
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
