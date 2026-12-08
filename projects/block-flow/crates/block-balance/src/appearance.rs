use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{EnergyKind, Quantity, flow_color};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SankeyTheme {
    #[default]
    System,
    Light,
    Dark,
    Grayscale,
}

impl SankeyTheme {
    pub const ALL: [Self; 4] = [Self::System, Self::Light, Self::Dark, Self::Grayscale];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Grayscale => "Grayscale",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SankeySpacing {
    Compact,
    #[default]
    Standard,
    Spacious,
}

impl SankeySpacing {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Standard, Self::Spacious];

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Standard => "Standard",
            Self::Spacious => "Spacious",
        }
    }

    pub(crate) fn spacing(self) -> [f32; 2] {
        match self {
            Self::Compact => [170.0, 110.0],
            Self::Standard => [205.0, 125.0],
            Self::Spacious => [255.0, 155.0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SankeyColor {
    Background,
    Text,
    Blocks,
    Mass,
    MaterialEnergy,
    ElectricalPower,
    ShaftWork,
    Heat,
    Cooling,
    Unspecified,
}

impl SankeyColor {
    pub const ALL: [Self; 10] = [
        Self::Background,
        Self::Text,
        Self::Blocks,
        Self::Mass,
        Self::MaterialEnergy,
        Self::ElectricalPower,
        Self::ShaftWork,
        Self::Heat,
        Self::Cooling,
        Self::Unspecified,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Background => "Background",
            Self::Text => "Text",
            Self::Blocks => "Blocks",
            Self::Mass => "Mass ribbons",
            Self::MaterialEnergy => EnergyKind::MATERIAL_LABEL,
            Self::ElectricalPower => EnergyKind::ElectricalPower.label(),
            Self::ShaftWork => EnergyKind::ShaftWork.label(),
            Self::Heat => EnergyKind::Heat.label(),
            Self::Cooling => EnergyKind::Cooling.label(),
            Self::Unspecified => EnergyKind::Unspecified.label(),
        }
    }

    pub fn for_ribbon(quantity: Quantity, kind: Option<EnergyKind>) -> Self {
        match (quantity, kind) {
            (Quantity::Mass, _) => Self::Mass,
            (_, None) => Self::MaterialEnergy,
            (_, Some(EnergyKind::ElectricalPower)) => Self::ElectricalPower,
            (_, Some(EnergyKind::ShaftWork)) => Self::ShaftWork,
            (_, Some(EnergyKind::Heat)) => Self::Heat,
            (_, Some(EnergyKind::Cooling)) => Self::Cooling,
            (_, Some(EnergyKind::Unspecified)) => Self::Unspecified,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SankeyAppearance {
    pub theme: SankeyTheme,
    pub spacing: SankeySpacing,
    pub label_size: u8,
    pub ribbon_opacity_percent: u8,
    pub show_labels: bool,
    pub show_legend: bool,
    pub rounded_blocks: bool,
    pub colors: BTreeMap<SankeyColor, [u8; 3]>,
}

impl Default for SankeyAppearance {
    fn default() -> Self {
        Self {
            theme: SankeyTheme::System,
            spacing: SankeySpacing::Standard,
            label_size: 13,
            ribbon_opacity_percent: 85,
            show_labels: true,
            show_legend: true,
            rounded_blocks: true,
            colors: BTreeMap::new(),
        }
    }
}

impl SankeyAppearance {
    pub const LABEL_SIZE_RANGE: std::ops::RangeInclusive<u8> = 12..=20;

    // Versions that predate the accessible minimum could save 10 or 11.
    pub fn effective_label_size(&self) -> u8 {
        self.label_size.max(*Self::LABEL_SIZE_RANGE.start())
    }
    pub const OPACITY_RANGE: std::ops::RangeInclusive<u8> = 20..=100;

    pub(crate) fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if (10..=*Self::LABEL_SIZE_RANGE.end()).contains(&self.label_size)
            && Self::OPACITY_RANGE.contains(&self.ribbon_opacity_percent)
        {
            Ok(())
        } else {
            Err("Sankey label size or ribbon opacity is outside its supported range.".into())
        }
    }

    pub fn color(&self, target: SankeyColor, system_dark: bool) -> [u8; 3] {
        if let Some(&color) = self.colors.get(&target) {
            return color;
        }
        let theme_dark =
            self.theme == SankeyTheme::Dark || (self.theme == SankeyTheme::System && system_dark);
        let dark = self
            .colors
            .get(&SankeyColor::Background)
            .map_or(theme_dark, |&[r, g, b]| {
                299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) < 140_000
            });
        if self.theme == SankeyTheme::Grayscale {
            let ink = match target {
                SankeyColor::Background => return [255; 3],
                SankeyColor::Text | SankeyColor::Blocks => 24,
                SankeyColor::Mass | SankeyColor::MaterialEnergy => 95,
                SankeyColor::ElectricalPower => 42,
                SankeyColor::ShaftWork => 62,
                SankeyColor::Heat => 104,
                SankeyColor::Cooling => 115,
                SankeyColor::Unspecified => 125,
            };
            return [if dark { 255 - ink } else { ink }; 3];
        }
        match target {
            SankeyColor::Background if theme_dark => [20, 25, 32],
            SankeyColor::Background => [255; 3],
            SankeyColor::Text if dark => [228, 235, 243],
            SankeyColor::Text => [32, 45, 54],
            SankeyColor::Blocks if dark => [165, 181, 196],
            SankeyColor::Blocks => [35, 56, 64],
            SankeyColor::Mass => flow_color(Quantity::Mass, None, dark),
            SankeyColor::MaterialEnergy => flow_color(Quantity::Energy, None, dark),
            SankeyColor::ElectricalPower => {
                flow_color(Quantity::Energy, Some(EnergyKind::ElectricalPower), dark)
            }
            SankeyColor::ShaftWork => {
                flow_color(Quantity::Energy, Some(EnergyKind::ShaftWork), dark)
            }
            SankeyColor::Heat => flow_color(Quantity::Energy, Some(EnergyKind::Heat), dark),
            SankeyColor::Cooling => flow_color(Quantity::Energy, Some(EnergyKind::Cooling), dark),
            SankeyColor::Unspecified => {
                flow_color(Quantity::Energy, Some(EnergyKind::Unspecified), dark)
            }
        }
    }

    pub fn ribbon_opacity(&self) -> f32 {
        f32::from(self.ribbon_opacity_percent) / 100.0
    }

    pub fn block_radius(&self) -> f32 {
        if self.rounded_blocks { 2.0 } else { 0.0 }
    }
}
