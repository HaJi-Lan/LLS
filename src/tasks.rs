#[derive(Clone, Debug)]
pub struct TaskDefinition {
    pub id: String,
    pub name: String,
    pub description: String,
}

pub fn catalog() -> Vec<TaskDefinition> {
    [
        (
            "soul_run",
            "八岐大蛇",
            "可单人挑战、带队邀请或作为队员加入队伍",
        ),
        ("sougenbi", "业原火", "选择贪、嗔或痴，自动挑战并结算"),
        ("bondling", "契灵之境", "探查、结契与组队交接"),
        ("evo", "觉醒副本", "选择麒麟和层数，支持单刷和组队"),
        ("goryou", "御灵之境", "选择御灵，确认门票后挑战"),
        ("raid", "个人突破", "按勋章优先顺序挑战结界"),
        ("exploration", "探索", "按章节探索，支持单刷和组队"),
        ("scrolls", "绘卷", "按突破券数量在探索与个人突破之间切换"),
        ("memory_scrolls", "记忆绘卷", "选择指定分卷并自动贡献碎片"),
        ("abyss", "狭间暗域", "按领域路线与敌人顺序完成挑战"),
        ("climb", "当期爬塔", "按顺序挑战门票、体力和偿还之夜"),
    ]
    .into_iter()
    .map(|(id, name, description)| TaskDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        description: description.to_owned(),
    })
    .collect()
}
pub mod abyss;
pub mod bondling;
pub mod climb;
pub mod common;
pub mod exploration;
pub mod goryou;
pub mod instances;
pub mod raid;
pub mod soul;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SougenbiStage {
    Greed,
    Anger,
    #[default]
    Foolery,
}

impl SougenbiStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Greed => "贪",
            Self::Anger => "嗔",
            Self::Foolery => "痴",
        }
    }
}
