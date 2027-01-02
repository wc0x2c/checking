//! The anti-roll bar (ARB) model: how the front and rear bar positions change the balance and the
//! roll stiffness.
//!
//! The IR18 manual gives the directions: a stiffer front bar adds push, and a stiffer rear bar makes
//! the car looser. It gives no stiffness values. This model thus counts bar positions, and uses the
//! same effect for each step of the two bars.

use serde::{Deserialize, Serialize};

/// The position of one bar, from 1 (softest) to 6 (stiffest).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "i64", into = "i64")]
pub struct BarPosition(u8);

impl BarPosition {
    pub const MIN: u8 = 1;
    pub const MAX: u8 = 6;

    /// Puts a value outside the range at the nearest end.
    pub const fn clamped(position: i64) -> Self {
        if position < Self::MIN as i64 {
            Self(Self::MIN)
        } else if position > Self::MAX as i64 {
            Self(Self::MAX)
        } else {
            Self(position as u8)
        }
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (Self::MIN..=Self::MAX).map(Self)
    }

    pub fn get(self) -> u8 {
        self.0
    }
}

/// Clamps, because an error here would make the app drop the full config file.
impl From<i64> for BarPosition {
    fn from(position: i64) -> Self {
        Self::clamped(position)
    }
}

impl From<BarPosition> for i64 {
    fn from(position: BarPosition) -> Self {
        position.0.into()
    }
}

/// The positions of the two bars. The dash shows them as FARB and RARB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArbSetting {
    pub front: BarPosition,
    pub rear: BarPosition,
}

impl ArbSetting {
    pub const fn new(front: i64, rear: i64) -> Self {
        Self {
            front: BarPosition::clamped(front),
            rear: BarPosition::clamped(rear),
        }
    }

    /// The number of steps toward push (positive) or loose (negative) from `neutral`.
    pub fn push_steps(self, neutral: Self) -> i32 {
        self.front_bias() - neutral.front_bias()
    }

    fn front_bias(self) -> i32 {
        i32::from(self.front.get()) - i32::from(self.rear.get())
    }

    /// The sum of the positions, from 2 to [`Self::MAX_ROLL_STIFFNESS`]. A larger value keeps the
    /// car flatter, but gives less mechanical grip.
    pub fn roll_stiffness(self) -> u8 {
        self.front.get() + self.rear.get()
    }

    pub const MAX_ROLL_STIFFNESS: u8 = 2 * BarPosition::MAX;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Balance {
    VeryLoose,
    Loose,
    Neutral,
    Push,
    HeavyPush,
}

impl Balance {
    pub fn from_push_steps(steps: i32) -> Self {
        match steps {
            ..=-3 => Self::VeryLoose,
            -2..=-1 => Self::Loose,
            0 => Self::Neutral,
            1..=2 => Self::Push,
            3.. => Self::HeavyPush,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::VeryLoose => "Very loose",
            Self::Loose => "Loose",
            Self::Neutral => "Neutral",
            Self::Push => "Push",
            Self::HeavyPush => "Heavy push",
        }
    }

    /// The tire that slides first on an oval. The bars do not wear a tire by themselves. The slide
    /// does.
    pub fn tire_at_risk(self) -> &'static str {
        match self {
            Self::VeryLoose | Self::Loose => "Right rear",
            Self::Neutral => "None",
            Self::Push | Self::HeavyPush => "Right front",
        }
    }
}

/// The settings of the Bars page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArbConfig {
    pub selected: ArbSetting,
    /// The setting where the car feels neutral. It depends on the garage setup and the track.
    pub neutral: ArbSetting,
}

impl ArbConfig {
    const DEFAULT_SETTING: ArbSetting = ArbSetting::new(5, 3);
}

impl Default for ArbConfig {
    fn default() -> Self {
        Self {
            selected: Self::DEFAULT_SETTING,
            neutral: Self::DEFAULT_SETTING,
        }
    }
}

/// A known bar setting for one situation.
pub struct ArbPreset {
    pub name: &'static str,
    pub setting: ArbSetting,
    pub detail: &'static str,
}

pub const PRESETS: [ArbPreset; 6] = [
    ArbPreset {
        name: "Cold tires",
        setting: ArbSetting::new(4, 1),
        detail: "First laps, when the car is snappy",
    },
    ArbPreset {
        name: "Warm tires",
        setting: ArbSetting::new(3, 1),
        detail: "Most of the run",
    },
    ArbPreset {
        name: "End of race",
        setting: ArbSetting::new(2, 1),
        detail: "More rotation",
    },
    ArbPreset {
        name: "Max rotation",
        setting: ArbSetting::new(1, 5),
        detail: "Some ovals, only on warm tires",
    },
    ArbPreset {
        name: "Indy clean air",
        setting: ArbSetting::new(6, 4),
        detail: "Weight jacker 0",
    },
    ArbPreset {
        name: "Indy traffic",
        setting: ArbSetting::new(6, 6),
        detail: "Weight jacker up to +15",
    },
];

#[cfg(test)]
mod tests {
    use bolero::check;

    use super::*;

    fn balance(front: i64, rear: i64, neutral: ArbSetting) -> Balance {
        Balance::from_push_steps(ArbSetting::new(front, rear).push_steps(neutral))
    }

    #[test]
    fn the_corners_are_heavy_push_and_very_loose() {
        for neutral in [ArbConfig::DEFAULT_SETTING, ArbSetting::new(3, 3)] {
            assert_eq!(balance(6, 1, neutral), Balance::HeavyPush);
            assert_eq!(balance(1, 6, neutral), Balance::VeryLoose);
        }
    }

    #[test]
    fn the_diagonal_changes_only_the_roll_stiffness() {
        let soft = ArbSetting::new(1, 1);
        let stiff = ArbSetting::new(6, 6);
        assert_eq!(stiff.push_steps(soft), 0);
        assert_eq!(soft.roll_stiffness(), 2);
        assert_eq!(stiff.roll_stiffness(), ArbSetting::MAX_ROLL_STIFFNESS);
    }

    #[test]
    fn balance_changes_at_one_and_three_steps() {
        let labels: Vec<_> = [-3, -2, -1, 0, 1, 2, 3]
            .map(|steps| Balance::from_push_steps(steps).label())
            .into();
        assert_eq!(
            labels,
            [
                "Very loose",
                "Loose",
                "Loose",
                "Neutral",
                "Push",
                "Push",
                "Heavy push"
            ]
        );
    }

    #[test]
    fn a_position_out_of_range_in_the_file_is_clamped() {
        let config: ArbConfig = toml::from_str("selected = { front = 900, rear = -4 }").unwrap();
        assert_eq!(
            config,
            ArbConfig {
                selected: ArbSetting::new(6, 1),
                neutral: ArbConfig::DEFAULT_SETTING,
            }
        );
    }

    #[test]
    fn config_round_trips() {
        check!()
            .with_generator((1i64..=6, 1i64..=6))
            .cloned()
            .for_each(|(front, rear)| {
                let config = ArbConfig {
                    selected: ArbSetting::new(front, rear),
                    neutral: ArbSetting::new(rear, front),
                };
                let text = toml::to_string_pretty(&config).unwrap();
                assert_eq!(toml::from_str::<ArbConfig>(&text).unwrap(), config);
            });
    }
}
