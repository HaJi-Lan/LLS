use eframe::egui;

use crate::global_config::GlobalConfig;

use super::theme;

type Choice = (&'static str, &'static str);

const INVITATIONS: [Choice; 5] = [
    ("accept", "全部接受"),
    ("reject", "全部拒绝"),
    ("only_jade", "仅接受勾玉协作"),
    ("jade_and_food", "接受勾玉和粮食协作"),
    ("ignore", "忽略邀请"),
];
const NETWORK_ABNORMAL: [Choice; 2] = [("wait_10s", "等待 10 秒"), ("restart", "重启游戏")];
const NETWORK_ERROR: [Choice; 1] = [("restart", "重启游戏")];
const MAIN_COSTUMES: [Choice; 18] = [
    ("costume_main", "初语谧景"),
    ("costume_main_1", "织梦莲庭"),
    ("costume_main_2", "琼夜淬光"),
    ("costume_main_3", "烬夜韶阁"),
    ("costume_main_4", "笔墨山河"),
    ("costume_main_5", "枫色秋庭"),
    ("costume_main_6", "暖池青苑"),
    ("costume_main_7", "盛夏幽庭"),
    ("costume_main_8", "远海航船"),
    ("costume_main_9", "结缘神社"),
    ("costume_main_10", "望月幽庭"),
    ("costume_main_11", "鏖刀禁府"),
    ("costume_main_12", "龙吟溯玉"),
    ("costume_main_13", "云景阆苑"),
    ("costume_main_14", "雪月华庭"),
    ("costume_main_15", "茨心乐园"),
    ("costume_main_16", "狐栖归处"),
    ("costume_main_17", "玉岚狐庭"),
];
const REALM_COSTUMES: [Choice; 1] = [("costume_realm_default", "妖扇结界")];
const CARP_COSTUMES: [Choice; 4] = [
    ("costume_carpbanner_default", "吉鲤游风"),
    ("costume_carpbanner_1", "无垢莲台"),
    ("costume_carpbanner_2", "萤灯月夜"),
    ("costume_carpbanner_3", "鸢戏游鲤"),
];
const THEME_COSTUMES: [Choice; 2] = [
    ("costume_theme_default", "伊始之卷"),
    ("costume_theme_xinyu_mingxiao", "新语明霄"),
];
const SHIKIGAMI_COSTUMES: [Choice; 14] = [
    ("costume_shikigami_default", "静栖走廊"),
    ("costume_shikigami_1", "妙音空境"),
    ("costume_shikigami_2", "缘台樱垂"),
    ("costume_shikigami_3", "启程之刻"),
    ("costume_shikigami_4", "冥夜游火"),
    ("costume_shikigami_5", "契光水境"),
    ("costume_shikigami_6", "月下火舞"),
    ("costume_shikigami_7", "赤溟幽界"),
    ("costume_shikigami_8", "童梦基地"),
    ("costume_shikigami_9", "鹿眠之森"),
    ("costume_shikigami_10", "今宵胧明"),
    ("costume_shikigami_11", "花札幕台"),
    ("costume_shikigami_12", "拾光之窗"),
    ("costume_shikigami_13", "梦隙闲花"),
];
const SIGN_COSTUMES: [Choice; 1] = [("costume_sign_default", "默认")];
const BATTLE_COSTUMES: [Choice; 16] = [
    ("costume_battle_default", "默认"),
    ("costume_battle_1", "雅乐之邦"),
    ("costume_battle_2", "蝶寻花踪"),
    ("costume_battle_3", "凛霜寒雪"),
    ("costume_battle_4", "春缕含青"),
    ("costume_battle_5", "祥夜幽芳"),
    ("costume_battle_6", "桂馥金秋"),
    ("costume_battle_7", "笼梦之境"),
    ("costume_battle_8", "藏金台阁"),
    ("costume_battle_9", "莲华圣域"),
    ("costume_battle_10", "流焰蝶舞"),
    ("costume_battle_11", "辰烁奇夜"),
    ("costume_battle_12", "招财纳福"),
    ("costume_battle_13", "登云问翠"),
    ("costume_battle_14", "茸茨跃动"),
    ("costume_battle_15", "灵狐寄愿"),
];
const BATTLE_SCENES: [Choice; 2] = [
    ("costume_battle_scene_default", "默认"),
    ("costume_battle_scene_1", "鎏金圣域"),
];

pub fn show(
    ui: &mut egui::Ui,
    config: &mut GlobalConfig,
    update_section: impl FnOnce(&mut egui::Ui, &mut String) -> bool,
) -> bool {
    let mut changed = false;
    egui::ScrollArea::vertical().show(ui, |ui| {
        theme::tile(theme::SIDEBAR, 20.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(theme::heading("全局配置", 31.0));
        });
        changed |= update_section(ui, &mut config.update_mirror);
        ui.columns(2, |columns| {
            theme::section(&mut columns[0], "突发检测", true, |ui| {
                changed |= choice_row(ui, "协作邀请", &mut config.friend_invitation, &INVITATIONS);
                changed |= choice_row(
                    ui,
                    "网络异常",
                    &mut config.when_network_abnormal,
                    &NETWORK_ABNORMAL,
                );
                changed |= choice_row(
                    ui,
                    "网络错误",
                    &mut config.when_network_error,
                    &NETWORK_ERROR,
                );
                changed |= theme::check(ui, &mut config.home_client_clear, "自动确认庭院缓存清理")
                    .changed();
            });

            theme::section(&mut columns[1], "游戏装饰自定义", true, |ui| {
                changed |= choice_row(ui, "庭院皮肤", &mut config.costume_main, &MAIN_COSTUMES);
                changed |= choice_row(ui, "结界皮肤", &mut config.costume_realm, &REALM_COSTUMES);
                changed |= choice_row(
                    ui,
                    "鲤鱼旗皮肤",
                    &mut config.costume_carpbanner,
                    &CARP_COSTUMES,
                );
                changed |= choice_row(ui, "主题", &mut config.costume_theme, &THEME_COSTUMES);
                changed |= choice_row(
                    ui,
                    "幕间",
                    &mut config.costume_shikigami,
                    &SHIKIGAMI_COSTUMES,
                );
                changed |= choice_row(ui, "签到主题", &mut config.costume_sign, &SIGN_COSTUMES);
                changed |= choice_row(ui, "战斗主题", &mut config.costume_battle, &BATTLE_COSTUMES);
                changed |= choice_row(
                    ui,
                    "战斗场景",
                    &mut config.costume_battle_scene,
                    &BATTLE_SCENES,
                );
            });
        });
    });
    changed
}

fn choice_row(ui: &mut egui::Ui, label: &str, selected: &mut String, choices: &[Choice]) -> bool {
    let mut changed = false;
    theme::field(ui, label, |ui| {
        let selected_label = choices
            .iter()
            .find(|(value, _)| *value == selected)
            .map(|(_, label)| *label)
            .unwrap_or("未识别选项");
        theme::combo(ui, label, 208.0)
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                for (value, option_label) in choices {
                    if theme::option(ui, selected == *value, option_label).clicked() {
                        *selected = (*value).to_owned();
                        changed = true;
                    }
                }
            });
    });
    changed
}
