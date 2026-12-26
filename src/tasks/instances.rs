use serde::{Deserialize, Serialize};

use super::{
    abyss::AbyssSettings,
    bondling::BondlingSettings,
    climb::ClimbSettings,
    common::invite::{BattleTaskSettings, TeamMode},
    exploration::{ExplorationSettings, ScrollSettings},
    raid::RaidSettings,
};

pub const KIRIN: [&str; 4] = ["火麒麟", "风麒麟", "水麒麟", "雷麒麟"];
pub const KIRIN_RULES: [&str; 4] = ["fire_kirin", "wind_kirin", "water_kirin", "lightning_kirin"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceSettings {
    pub abyss: AbyssSettings,
    pub climb: ClimbSettings,
    pub sougenbi: SougenbiSettings,
    pub bondling: BondlingSettings,
    pub evo: InstanceOptions,
    pub goryou: InstanceOptions,
    pub raid: RaidSettings,
    pub exploration: ExplorationSettings,
    pub scrolls: ScrollSettings,
}

impl Default for InstanceSettings {
    fn default() -> Self {
        let mut evo = InstanceOptions::new(3);
        evo.common.dungeon.layer = 10;
        Self {
            abyss: Default::default(),
            climb: Default::default(),
            sougenbi: Default::default(),
            bondling: BondlingSettings::default(),
            evo,
            goryou: InstanceOptions::new(0),
            raid: Default::default(),
            exploration: Default::default(),
            scrolls: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SougenbiSettings {
    pub time_limit_seconds: Option<u32>,
    pub lock_team: bool,
    pub bonuses: [bool; 4],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceOptions {
    pub stage: u8,
    pub common: BattleTaskSettings,
}

impl InstanceOptions {
    fn new(stage: u8) -> Self {
        let mut common = BattleTaskSettings::default();
        common.dungeon.limit_time = true;
        Self { stage, common }
    }
}

impl Default for InstanceOptions {
    fn default() -> Self {
        Self::new(0)
    }
}

impl InstanceSettings {
    pub fn common(&self, task: &str) -> Option<&BattleTaskSettings> {
        match task {
            "bondling" => Some(&self.bondling.common),
            "evo" => Some(&self.evo.common),
            "goryou" => Some(&self.goryou.common),
            "raid" => Some(&self.raid.common),
            "exploration" | "scrolls" => Some(&self.exploration.common),
            _ => None,
        }
    }

    pub fn validate(&self, task: &str) -> Result<(), &'static str> {
        if let Some(common) = self.common(task) {
            if common.mode == TeamMode::Wild {
                return Err("公开野队仅适用于八岐大蛇");
            }
            common.validate()?;
        }
        match task {
            "abyss" => self.abyss.validate(),
            "climb" => self.climb.validate(),
            "sougenbi"
                if self
                    .sougenbi
                    .time_limit_seconds
                    .is_some_and(|seconds| !(1..=86_400).contains(&seconds)) =>
            {
                Err("业原火总时长需要介于 1 和 86400 秒之间")
            }
            "raid" => self.raid.validate(),
            "exploration" => self.exploration.validate(),
            "scrolls" => {
                self.raid.validate()?;
                self.exploration.validate()?;
                self.scrolls.validate()
            }
            "evo" if self.evo.stage >= 4 || !(1..=10).contains(&self.evo.common.dungeon.layer) => {
                Err("觉醒副本的麒麟或层数无效")
            }
            "goryou" if self.goryou.stage >= 5 => Err("御灵选择无效"),
            "bondling" => {
                let settings = &self.bondling;
                if settings.target >= 8 || settings.plate >= 4 || settings.handoff >= 3 {
                    return Err("契灵选择、式盘或交接配置无效");
                }
                if settings.plate == 0
                    && (settings.common.mode != TeamMode::Solo || settings.handoff != 0)
                {
                    return Err("契灵探查只支持单刷");
                }
                if settings.handoff != 0 && settings.common.invite.friend_1.trim().is_empty() {
                    return Err("交接模式需要填写队友全名");
                }
                if settings.handoff != 0
                    && !(1..86_400).contains(&settings.common.invite.wait_seconds)
                {
                    return Err("交接等待时间需要介于 00:00:01 和 23:59:59 之间");
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
