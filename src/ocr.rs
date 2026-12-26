use std::path::PathBuf;

use image::{imageops, RgbImage};
use ort::{session::Session, value::Tensor};

use crate::connections::{Point, PreviewImage};

type OcrError = Box<dyn std::error::Error>;

pub struct Ocr {
    detector: Option<Session>,
    recognizer: Session,
    dictionary: Vec<&'static str>,
}

pub struct TextLine {
    pub text: String,
    pub center: Point,
}

#[derive(Clone, Copy)]
pub enum ReadMode {
    SingleLine,
    ReliableLine,
    DetectLines,
}

impl Ocr {
    pub fn new() -> Result<Self, OcrError> {
        if cfg!(all(windows, target_arch = "x86_64")) {
            let dll = std::env::var_os("ORT_DYLIB_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| crate::materials::asset_directory().join("ocr/onnxruntime.dll"));
            ort::init_from(dll.canonicalize().map_err(|error| {
                std::io::Error::other(format!(
                    "无法定位 ONNX Runtime：{} ({error})",
                    dll.display()
                ))
            })?)?
            .commit();
        } else if let Some(path) = std::env::var_os("ORT_DYLIB_PATH") {
            ort::init_from(path)?.commit();
        } else {
            return Err("当前平台需要通过 ORT_DYLIB_PATH 提供 ONNX Runtime 1.24".into());
        }
        let recognizer = load_model(include_bytes!("../assets/ocr/PP-OCRv6_rec_small.onnx"))?;
        let dictionary = std::iter::once("")
            .chain(include_str!("../assets/ocr/ppocrv6_dict.txt").lines())
            .chain(std::iter::once(" "))
            .collect();
        Ok(Self {
            detector: None,
            recognizer,
            dictionary,
        })
    }

    pub fn read(&mut self, frame: &PreviewImage) -> Result<Vec<String>, OcrError> {
        let rgb: Vec<_> = frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        let source = RgbImage::from_raw(frame.width as u32, frame.height as u32, rgb)
            .filter(|image| image.width() > 0 && image.height() > 0)
            .ok_or("OCR 截图尺寸无效")?;
        Ok(self
            .read_lines(&source, ReadMode::DetectLines)?
            .into_iter()
            .map(|line| line.text)
            .collect())
    }

    pub fn read_lines(
        &mut self,
        source: &RgbImage,
        mode: ReadMode,
    ) -> Result<Vec<TextLine>, OcrError> {
        let (width, height) = source.dimensions();
        if matches!(mode, ReadMode::SingleLine | ReadMode::ReliableLine) {
            let minimum = if matches!(mode, ReadMode::ReliableLine) {
                0.8
            } else {
                0.5
            };
            return Ok(self
                .recognize(source, minimum)?
                .into_iter()
                .map(|text| TextLine {
                    text,
                    center: Point {
                        x: width / 2,
                        y: height / 2,
                    },
                })
                .collect());
        }
        let scale = (736.0 / f64::from(width.min(height)))
            .max(1.0)
            .min(1600.0 / f64::from(width.max(height)));
        let aligned = |size: u32| ((f64::from(size) * scale / 32.0).round().max(1.0) as u32) * 32;
        let input = imageops::resize(
            source,
            aligned(width),
            aligned(height),
            imageops::FilterType::Triangle,
        );
        let tensor = image_tensor(&input, input.width())?;
        let regions = {
            let detector = match &mut self.detector {
                Some(detector) => detector,
                None => self.detector.insert(load_model(include_bytes!(
                    "../assets/ocr/PP-OCRv6_det_small.onnx"
                ))?),
            };
            let outputs = detector.run(ort::inputs![tensor])?;
            let (shape, map) = outputs[0].try_extract_tensor::<f32>()?;
            let [1, 1, height, width] = shape.as_ref() else {
                return Err(format!("PP-OCRv6 检测输出尺寸无效：{shape:?}").into());
            };
            text_regions(map, *width as usize, *height as usize, source.dimensions())
        };
        let mut result = Vec::new();
        for (x, y, width, height) in regions.into_iter().take(100) {
            let crop = imageops::crop_imm(source, x, y, width, height).to_image();
            if let Some(text) = self.recognize(&crop, 0.5)? {
                result.push(TextLine {
                    text,
                    center: Point {
                        x: x + width / 2,
                        y: y + height / 2,
                    },
                });
            }
        }
        Ok(result)
    }

    fn recognize(&mut self, crop: &RgbImage, minimum: f32) -> Result<Option<String>, OcrError> {
        let width = ((48.0 * f64::from(crop.width()) / f64::from(crop.height())).ceil() as u32)
            .clamp(1, 1024);
        let input = imageops::resize(crop, width, 48, imageops::FilterType::Triangle);
        let tensor = image_tensor(&input, width.max(320))?;
        let outputs = self.recognizer.run(ort::inputs![tensor])?;
        let (shape, scores) = outputs[0].try_extract_tensor::<f32>()?;
        let [1, _, classes] = shape.as_ref() else {
            return Err(format!("PP-OCRv6 识别输出尺寸无效：{shape:?}").into());
        };
        if *classes as usize != self.dictionary.len() {
            return Err(format!(
                "PP-OCRv6 字典不匹配：模型 {classes} 项，字典 {} 项",
                self.dictionary.len()
            )
            .into());
        }
        Ok(decode_ctc(scores, &self.dictionary, minimum))
    }
}

fn load_model(model: &[u8]) -> Result<Session, OcrError> {
    Ok(Session::builder()?
        .with_intra_threads(2)?
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?
        .commit_from_memory(model)?)
}

fn image_tensor(input: &RgbImage, width: u32) -> Result<Tensor<f32>, OcrError> {
    let plane = width as usize * input.height() as usize;
    let mut data = vec![0.0; plane * 3];
    for (x, y, pixel) in input.enumerate_pixels() {
        let offset = y as usize * width as usize + x as usize;
        for (channel, &value) in pixel.0.iter().rev().enumerate() {
            data[channel * plane + offset] = f32::from(value) / 127.5 - 1.0;
        }
    }
    Ok(Tensor::from_array((
        [1, 3, input.height() as usize, width as usize],
        data,
    ))?)
}

fn decode_ctc(scores: &[f32], dictionary: &[&str], minimum: f32) -> Option<String> {
    let mut text = String::new();
    let mut previous = 0;
    let mut confidence = 0.0;
    let mut count = 0;
    for step in scores.chunks_exact(dictionary.len()) {
        let (index, &score) = step
            .iter()
            .enumerate()
            .max_by(|left, right| left.1.total_cmp(right.1))?;
        if index != 0 && index != previous {
            text.push_str(dictionary[index]);
            confidence += score;
            count += 1;
        }
        previous = index;
    }
    (count > 0 && confidence / count as f32 >= minimum && !text.trim().is_empty()).then_some(text)
}

fn text_regions(
    map: &[f32],
    width: usize,
    height: usize,
    source: (u32, u32),
) -> Vec<(u32, u32, u32, u32)> {
    let mut mask: Vec<_> = map.iter().map(|&value| value >= 0.3).collect();
    let mut stack = Vec::new();
    let mut regions = Vec::new();
    for seed in 0..mask.len() {
        if !std::mem::take(&mut mask[seed]) {
            continue;
        }
        stack.push(seed);
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        let (mut sum, mut count) = (0.0, 0);
        while let Some(index) = stack.pop() {
            let (x, y) = (index % width, index / width);
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
            sum += map[index];
            count += 1;
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let neighbor = ny * width + nx;
                    if std::mem::take(&mut mask[neighbor]) {
                        stack.push(neighbor);
                    }
                }
            }
        }
        let (w, h) = (right - left, bottom - top);
        if w.min(h) < 3 || sum / (count as f32) < 0.5 {
            continue;
        }
        let padding = ((w * h) as f64 * 1.6 / (2 * (w + h)) as f64).ceil() as usize;
        let x = |value| (value * source.0 as usize / width) as u32;
        let y = |value| (value * source.1 as usize / height) as u32;
        let (x0, y0) = (
            x(left.saturating_sub(padding)),
            y(top.saturating_sub(padding)),
        );
        let (x1, y1) = (
            x((right + padding).min(width)),
            y((bottom + padding).min(height)),
        );
        if x1 > x0 && y1 > y0 {
            regions.push((x0, y0, x1 - x0, y1 - y0));
        }
    }
    regions.sort_by_key(|&(x, y, _, _)| (y, x));
    regions
}
