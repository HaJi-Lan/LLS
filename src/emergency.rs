use image::GrayImage;

use crate::vision;

use crate::connections::Point;

struct Rule {
    png: &'static [u8],
    search: [u32; 4],
}

macro_rules! rule {
    ($name:literal, $x:literal, $y:literal, $w:literal, $h:literal) => {
        Rule {
            png: include_bytes!(concat!(
                "../assets/tasks/common/GlobalGame/gg/",
                $name,
                ".png"
            )),
            search: [$x, $y, $w, $h],
        }
    };
}

const ACCEPT: Rule = rule!("gg_g_accept", 810, 448, 120, 192);
const REJECT: Rule = rule!("gg_g_reject", 826, 458, 99, 172);
const JADE: Rule = rule!("gg_g_jade", 549, 483, 202, 111);
const CAT_FOOD: Rule = rule!("gg_g_cat_food", 558, 472, 191, 132);
const DOG_FOOD: Rule = rule!("gg_g_dog_food", 541, 485, 234, 115);
const IGNORE: Rule = rule!("gg_g_ignore", 725, 40, 197, 142);
const NETWORK_ABNORMAL: Rule = rule!("gg_network_abnormal", 583, 330, 221, 67);
const NETWORK_ERROR: Rule = rule!("gg_network_error", 431, 253, 416, 208);
const CLEAR: Rule = rule!("gg_client_clear", 578, 369, 151, 72);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NetworkAlert {
    Temporary,
    Disconnected,
}

pub fn network(image: &GrayImage) -> Option<NetworkAlert> {
    if locate(image, &NETWORK_ERROR).is_some() {
        Some(NetworkAlert::Disconnected)
    } else if locate(image, &NETWORK_ABNORMAL).is_some() {
        Some(NetworkAlert::Temporary)
    } else {
        None
    }
}

pub fn cache_confirm_button(image: &GrayImage) -> Option<Point> {
    locate(image, &CLEAR)
}

pub fn is_cache_prompt(text: &[String]) -> bool {
    let text = text.concat();
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    text.contains("清理缓存") || text.contains("清空缓存") || text.contains("清除缓存")
}

pub fn invitation(image: &GrayImage, policy: &str) -> Option<(Point, &'static str)> {
    let accept = locate(image, &ACCEPT)?;
    let (point, label) = match policy {
        "accept" => (accept, "接受协作邀请"),
        "reject" => (locate(image, &REJECT)?, "拒绝协作邀请"),
        "only_jade" if locate(image, &JADE).is_some() => (accept, "接受勾玉协作邀请"),
        "jade_and_food"
            if [&JADE, &CAT_FOOD, &DOG_FOOD]
                .iter()
                .any(|rule| locate(image, rule).is_some()) =>
        {
            (accept, "接受勾玉或粮食协作邀请")
        }
        "only_jade" | "jade_and_food" | "ignore" => (locate(image, &IGNORE)?, "忽略协作邀请"),
        _ => return None,
    };
    Some((point, label))
}

fn locate(image: &GrayImage, rule: &Rule) -> Option<Point> {
    let template = image::load_from_memory_with_format(rule.png, image::ImageFormat::Png)
        .ok()?
        .into_luma8();
    vision::locate(image, &template, rule.search, 0.8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::PreviewImage;
    use image::imageops;

    #[test]
    fn network_alerts_and_cache_prompt_are_distinguished() {
        let mut frame = GrayImage::new(1280, 720);
        assert!(network(&frame).is_none());
        let abnormal = image::load_from_memory(NETWORK_ABNORMAL.png)
            .unwrap()
            .into_luma8();
        imageops::replace(&mut frame, &abnormal, 583, 330);
        assert!(network(&frame) == Some(NetworkAlert::Temporary));
        let error = image::load_from_memory(NETWORK_ERROR.png)
            .unwrap()
            .into_luma8();
        imageops::replace(&mut frame, &error, 431, 253);
        assert!(network(&frame) == Some(NetworkAlert::Disconnected));
        assert!(is_cache_prompt(&["请先清理".into(), "缓存".into()]));
        assert!(!is_cache_prompt(&["确定".into()]));
    }

    #[test]
    fn invitation_requires_a_matched_button_for_the_selected_policy() {
        let mut image = image::RgbaImage::new(1280, 720);
        let accept = image::load_from_memory(ACCEPT.png).unwrap().into_rgba8();
        imageops::replace(&mut image, &accept, 852, 472);
        let frame = PreviewImage {
            width: 1280,
            height: 720,
            rgba: image.into_raw(),
        };
        let image = vision::normalize(&frame).unwrap();
        let (point, _) = invitation(&image, "accept").unwrap();
        assert_eq!((point.x, point.y), (873, 497));
        assert!(invitation(&image, "reject").is_none());
    }
}
