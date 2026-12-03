//! Planning labels on energy connections.

/// Intended utility service for a duty-only energy stream.
///
/// These labels do not change the calculation or select a process package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtilityService {
    /// Site-defined low-pressure steam.
    SteamLp,
    /// Site-defined medium-pressure steam.
    SteamMp,
    /// Site-defined high-pressure steam.
    SteamHp,
    /// Pure liquid water for a utility circuit.
    Water,
    /// Aqueous ethylene glycol coolant.
    EthyleneGlycol,
    /// Aqueous propylene glycol coolant.
    PropyleneGlycol,
    /// Standard dry air.
    DryAir,
    /// Humid air.
    HumidAir,
}

impl UtilityService {
    /// Supported planning labels, in display order.
    pub const ALL: [Self; 8] = [
        Self::SteamLp,
        Self::SteamMp,
        Self::SteamHp,
        Self::Water,
        Self::EthyleneGlycol,
        Self::PropyleneGlycol,
        Self::DryAir,
        Self::HumidAir,
    ];

    /// Stable identifier in project files.
    pub const fn key(self) -> &'static str {
        match self {
            Self::SteamLp => "steam_lp",
            Self::SteamMp => "steam_mp",
            Self::SteamHp => "steam_hp",
            Self::Water => "water",
            Self::EthyleneGlycol => "ethylene_glycol_water",
            Self::PropyleneGlycol => "propylene_glycol_water",
            Self::DryAir => "dry_air",
            Self::HumidAir => "humid_air",
        }
    }

    /// The service for a stored identifier.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|service| service.key() == key)
    }

    /// Display name used by the desktop and reports.
    pub const fn label(self) -> &'static str {
        match self {
            Self::SteamLp => "LP steam",
            Self::SteamMp => "MP steam",
            Self::SteamHp => "HP steam",
            Self::Water => "Water / condensate",
            Self::EthyleneGlycol => "Cooling water with ethylene glycol",
            Self::PropyleneGlycol => "Cooling water with propylene glycol",
            Self::DryAir => "Dry air",
            Self::HumidAir => "Humid air",
        }
    }
}
