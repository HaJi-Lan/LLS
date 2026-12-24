use image::{imageops, GrayImage, RgbImage};

use super::{invite::ReadText, templates::Templates, Action};
use crate::{
    connections::Point,
    ocr::{ReadMode, TextLine},
};

pub(in crate::tasks) fn read_area(
    frame: &GrayImage,
    [x, y, w, h]: [u32; 4],
    read: &mut ReadText<'_>,
) -> Result<Vec<TextLine>, String> {
    let crop = imageops::crop_imm(frame, x, y, w, h).to_image();
    let crop: RgbImage = image::DynamicImage::ImageLuma8(crop).into_rgb8();
    let mut lines = read(&crop, ReadMode::DetectLines)?;
    for line in &mut lines {
        line.center.x += x;
        line.center.y += y;
    }
    Ok(lines)
}

pub(in crate::tasks) fn vertical_drag(x: u32, top: u32, bottom: u32, forward: bool) -> Action {
    let start = Point {
        x,
        y: if forward { bottom } else { top },
    };
    let end = Point {
        x,
        y: if forward { top } else { bottom },
    };
    Action::Drag(start, end)
}

pub(in crate::tasks) fn number(
    frame: &GrayImage,
    roi: [u32; 4],
    counter: bool,
    read: &mut ReadText<'_>,
) -> Result<Option<u32>, String> {
    Ok(counter_text(frame, roi, read)?.and_then(|line| {
        let text = line.trim();
        let text = if counter {
            text.split_once(['/', '／'])
                .map_or(text, |(current, _)| current)
        } else {
            text
        };
        text.trim().parse().ok()
    }))
}

pub(in crate::tasks) fn counter_text(
    frame: &GrayImage,
    [x, y, width, height]: [u32; 4],
    read: &mut ReadText<'_>,
) -> Result<Option<String>, String> {
    let cropped = image::imageops::crop_imm(frame, x, y, width, height).to_image();
    let cropped = image::DynamicImage::ImageLuma8(cropped).into_rgb8();
    Ok(read(&cropped, crate::ocr::ReadMode::ReliableLine)?
        .into_iter()
        .next()
        .map(|line| line.text))
}

pub(in crate::tasks) fn lock_toggle(
    rules: &Templates,
    frame: &GrayImage,
    desired: bool,
    lock: &str,
    unlock: &str,
) -> Option<Point> {
    let (current, requested) = if desired {
        (unlock, lock)
    } else {
        (lock, unlock)
    };
    let (score, point) = rules.score(frame, current)?;
    (score
        > rules
            .score(frame, requested)
            .map_or(0.0, |(score, _)| score))
    .then_some(point)
}
