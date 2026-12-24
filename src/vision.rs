use image::{imageops, GrayImage};

use crate::connections::{Point, PreviewImage};

pub fn normalize(frame: &PreviewImage) -> Option<GrayImage> {
    if frame.width == 0 || frame.height == 0 {
        return None;
    }
    let ratio = frame.width as f64 / frame.height as f64;
    if (ratio - 1280.0 / 720.0).abs() > 0.05 {
        return None;
    }
    let gray = frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| {
            ((u32::from(pixel[0]) * 77 + u32::from(pixel[1]) * 150 + u32::from(pixel[2]) * 29)
                / 256) as u8
        })
        .collect();
    let image = GrayImage::from_raw(frame.width as u32, frame.height as u32, gray)?;
    Some(if image.dimensions() == (1280, 720) {
        image
    } else {
        imageops::resize(&image, 1280, 720, imageops::FilterType::Triangle)
    })
}

pub fn same_dialog(before: &GrayImage, after: &GrayImage) -> bool {
    let offset = |image: &GrayImage, x, y| i32::from(image.get_pixel(x, y)[0]);
    let columns = (350..930).step_by(8);
    let max_difference = 8 * columns.len() as u32;
    (220..500).step_by(8).all(|y| {
        let difference: u32 = columns
            .clone()
            .map(|x| (offset(before, x, y) - offset(after, x, y)).unsigned_abs())
            .sum();
        difference <= max_difference
    })
}

pub fn frame_point(point: Point, frame: &PreviewImage) -> Point {
    Point {
        x: (point.x as usize * frame.width / 1280) as u32,
        y: (point.y as usize * frame.height / 720) as u32,
    }
}

pub fn locate(
    image: &GrayImage,
    template: &GrayImage,
    search: [u32; 4],
    threshold: f64,
) -> Option<Point> {
    locate_masked(image, template, search, threshold, None)
}

pub fn locate_masked(
    image: &GrayImage,
    template: &GrayImage,
    search: [u32; 4],
    threshold: f64,
    mask: Option<&GrayImage>,
) -> Option<Point> {
    locate_scored(image, template, search, threshold, mask).map(|(_, point)| point)
}

pub fn locate_scored(
    image: &GrayImage,
    template: &GrayImage,
    search: [u32; 4],
    threshold: f64,
    mask: Option<&GrayImage>,
) -> Option<(f64, Point)> {
    let [left, top, width, height] = search;
    let width = width.min(image.width().checked_sub(left)?);
    let height = height.min(image.height().checked_sub(top)?);
    let (w, h) = template.dimensions();
    let last_x = left + width.checked_sub(w)?;
    let last_y = top + height.checked_sub(h)?;
    let stride = image.width() as usize;
    let pixels = image.as_raw();
    let columns: Vec<_> = (0..w).step_by(3).collect();
    let rows: Vec<_> = (0..h).step_by(3).collect();
    let samples: Vec<_> = rows
        .iter()
        .flat_map(|&y| columns.iter().map(move |&x| (x, y)))
        .filter(|&(x, y)| mask.is_none_or(|mask| mask.get_pixel(x, y)[0] >= 128))
        .map(|(x, y)| {
            (
                y as usize * stride + x as usize,
                f64::from(template.get_pixel(x, y)[0]),
            )
        })
        .collect();
    let count = samples.len() as f64;
    if samples.len() < 2 {
        return None;
    }
    let template_sum: f64 = samples.iter().map(|sample| sample.1).sum();
    let template_var = samples
        .iter()
        .map(|sample| sample.1 * sample.1)
        .sum::<f64>()
        - template_sum * template_sum / count;
    if template_var <= 0.0 {
        return None;
    }
    let mut best = (threshold, None);
    for y in top..=last_y {
        for x in left..=last_x {
            let start = y as usize * stride + x as usize;
            let (mut sum, mut squares, mut cross) = (0.0, 0.0, 0.0);
            for &(offset, expected) in &samples {
                let value = f64::from(pixels[start + offset]);
                sum += value;
                squares += value * value;
                cross += value * expected;
            }
            let variance = squares - sum * sum / count;
            if variance > 0.0 {
                let score = (cross - sum * template_sum / count) / (variance * template_var).sqrt();
                if score >= best.0 {
                    best = (
                        score,
                        Some(Point {
                            x: x + w / 2,
                            y: y + h / 2,
                        }),
                    );
                }
            }
        }
    }
    best.1.map(|point| (best.0, point))
}
