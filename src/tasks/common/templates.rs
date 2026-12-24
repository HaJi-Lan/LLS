use std::{collections::HashMap, path::PathBuf};

use image::GrayImage;
use serde::Deserialize;

use crate::{connections::Point, materials, vision};

#[derive(Deserialize)]
struct Rule {
    path: PathBuf,
    search: [u32; 4],
    threshold: f64,
    masked: bool,
}

pub(in crate::tasks) struct Template {
    rule: Rule,
    pub(in crate::tasks) image: GrayImage,
    mask: Option<GrayImage>,
}

pub(in crate::tasks) struct Templates(pub(in crate::tasks) HashMap<String, Template>);

impl Templates {
    pub(in crate::tasks) fn extend(&mut self, json: &str) -> Result<(), String> {
        self.0.extend(Self::load(json)?.0);
        Ok(())
    }

    pub(in crate::tasks) fn load(json: &str) -> Result<Self, String> {
        let rules: HashMap<String, Rule> =
            serde_json::from_str(json).map_err(|error| error.to_string())?;
        let root = materials::asset_directory().join("tasks");
        let mut templates = HashMap::new();
        for (key, rule) in rules {
            let path = root.join(&rule.path);
            let image = image::open(&path)
                .map_err(|error| format!("读取素材 {} 失败：{error}", path.display()))?
                .into_luma8();
            let mask = if rule.masked {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                image::open(path.with_file_name(format!("{stem}_mask.png")))
                    .ok()
                    .map(image::DynamicImage::into_luma8)
                    .filter(|mask| mask.dimensions() == image.dimensions())
            } else {
                None
            };
            templates.insert(key, Template { rule, image, mask });
        }
        Ok(Self(templates))
    }

    pub(in crate::tasks) fn find(&self, frame: &GrayImage, key: &str) -> Option<Point> {
        self.score(frame, key).map(|(_, point)| point)
    }

    pub(in crate::tasks) fn score(&self, frame: &GrayImage, key: &str) -> Option<(f64, Point)> {
        let template = self.0.get(key)?;
        vision::locate_scored(
            frame,
            &template.image,
            template.rule.search,
            template.rule.threshold,
            template.mask.as_ref(),
        )
    }

    pub(in crate::tasks) fn find_in(
        &self,
        frame: &GrayImage,
        key: &str,
        search: [u32; 4],
    ) -> Option<Point> {
        self.score_in(frame, key, search).map(|(_, point)| point)
    }

    pub(in crate::tasks) fn score_in(
        &self,
        frame: &GrayImage,
        key: &str,
        search: [u32; 4],
    ) -> Option<(f64, Point)> {
        let template = self.0.get(key)?;
        vision::locate_scored(
            frame,
            &template.image,
            search,
            template.rule.threshold,
            template.mask.as_ref(),
        )
    }

    pub(in crate::tasks) fn themed(
        &self,
        frame: &GrayImage,
        key: &str,
        theme: &str,
    ) -> Option<Point> {
        let variant = format!("{key}_{theme}");
        self.find(frame, &variant).or_else(|| self.find(frame, key))
    }
}
