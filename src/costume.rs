use std::collections::HashMap;

use image::{imageops, GrayImage};
use serde::Deserialize;

use crate::{global_config::GlobalConfig, materials, vision};

#[derive(Deserialize)]
struct Marker {
    path: String,
    search: [u32; 4],
    threshold: f64,
    multiscale: bool,
}

struct Template {
    images: Vec<GrayImage>,
    search: [u32; 4],
    threshold: f64,
}

pub struct CostumeDetector(Vec<(&'static str, Vec<Template>)>);

impl CostumeDetector {
    pub fn new(config: &GlobalConfig) -> Result<Self, Box<dyn std::error::Error>> {
        let mut index: HashMap<String, Vec<Marker>> =
            serde_json::from_str(include_str!("../assets/tasks/common/costume-markers.json"))?;
        let root = materials::asset_directory();
        let mut groups = Vec::new();
        for (label, key, default) in [
            ("庭院", &config.costume_main, "costume_main"),
            (
                "结界鲤鱼旗",
                &config.costume_carpbanner,
                "costume_carpbanner_default",
            ),
            ("庭院菜单", &config.costume_theme, "costume_theme_default"),
            (
                "式神录幕间",
                &config.costume_shikigami,
                "costume_shikigami_default",
            ),
            ("战斗界面", &config.costume_battle, "costume_battle_default"),
            (
                "战斗结算",
                &config.costume_battle_scene,
                "costume_battle_scene_default",
            ),
        ] {
            let markers = index
                .remove(key)
                .or_else(|| index.remove(default))
                .ok_or_else(|| std::io::Error::other(format!("缺少{label}识别规则")))?;
            let mut templates = Vec::new();
            for marker in markers {
                let path = root.join(marker.path);
                let image = image::open(&path)
                    .map_err(|error| {
                        std::io::Error::other(format!(
                            "读取识别素材 {} 失败：{error}",
                            path.display()
                        ))
                    })?
                    .into_luma8();
                let mut images = Vec::new();
                if marker.multiscale {
                    for scale in [0.8, 0.9, 1.1, 1.2] {
                        images.push(imageops::resize(
                            &image,
                            (image.width() as f64 * scale).round().max(1.0) as u32,
                            (image.height() as f64 * scale).round().max(1.0) as u32,
                            imageops::FilterType::Triangle,
                        ));
                    }
                }
                images.insert(0, image);
                templates.push(Template {
                    images,
                    search: marker.search,
                    threshold: marker.threshold,
                });
            }
            groups.push((label, templates));
        }
        Ok(Self(groups))
    }

    pub fn detect(&self, frame: &GrayImage) -> Vec<&'static str> {
        self.0
            .iter()
            .filter_map(|(label, templates)| {
                templates
                    .iter()
                    .all(|template| {
                        template.images.iter().any(|image| {
                            vision::locate(frame, image, template.search, template.threshold)
                                .is_some()
                        })
                    })
                    .then_some(*label)
            })
            .collect()
    }

    pub fn is_courtyard(&self, frame: &GrayImage) -> bool {
        self.0.first().is_some_and(|(_, templates)| {
            templates.iter().any(|template| {
                template.images.iter().any(|image| {
                    vision::locate(frame, image, template.search, template.threshold).is_some()
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_courtyard_matches_an_alternate_template() {
        let config = GlobalConfig {
            costume_main: "costume_main_17".into(),
            ..Default::default()
        };
        let detector = CostumeDetector::new(&config).unwrap();
        let mut frame = GrayImage::new(1280, 720);
        let image = &detector.0[0].1[1].images[0];
        imageops::replace(&mut frame, image, 260, 168);
        assert_eq!(detector.detect(&frame), ["庭院"]);
    }
}
