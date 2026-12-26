use crate::connections::Point;

pub mod battle;
pub(super) mod buff;
pub mod invite;
pub(super) mod recognition;
pub(super) mod templates;

pub enum Action {
    Wait,
    Click(Point),
    ClickWithProgress(Point, String),
    Drag(Point, Point),
    Progress(String),
    Done(String),
}
