//! Project records of the solids group (#198–#211); owned by the solids work
//! package. Add fields with `#[serde(default)]` behind format version 4.

use flowsheet_core::units::SolidsSpec;
use flowsheet_core::units::solids::{
    CakeSeparationSpec, CalcinerSpec, CalciumLoopingSpec, CarbonatorSpec, CrusherSpec,
    CrystallizerSpec, CycloneSpec, DryerSpec, GranulatorSpec, HydrocycloneSpec, ScreenSpec,
    SolidsSeparatorSpec, SolidsWasherSpec, SpecifiedDryCollectorSpec, VenturiScrubberSpec,
};
use serde::{Deserialize, Serialize};

mod jaw_crusher;
use jaw_crusher::JawCrusherRatingRecord;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CalciumLoopingRecord {
    carbonator_temperature_k: f64,
    calciner_temperature_k: f64,
    calcium_to_co2_ratio: f64,
    oxide_utilization: f64,
    sulfate_removal: f64,
    calcination: f64,
    purge_fraction: f64,
    nitrogen_carryover: f64,
}

impl Default for CalciumLoopingRecord {
    fn default() -> Self {
        CalciumLoopingSpec::default().into()
    }
}

impl From<CalciumLoopingSpec> for CalciumLoopingRecord {
    fn from(spec: CalciumLoopingSpec) -> Self {
        Self {
            carbonator_temperature_k: spec.carbonator_temperature_k,
            calciner_temperature_k: spec.calciner_temperature_k,
            calcium_to_co2_ratio: spec.calcium_to_co2_ratio,
            oxide_utilization: spec.oxide_utilization,
            sulfate_removal: spec.sulfate_removal,
            calcination: spec.calcination,
            purge_fraction: spec.purge_fraction,
            nitrogen_carryover: spec.nitrogen_carryover,
        }
    }
}

impl From<CalciumLoopingRecord> for CalciumLoopingSpec {
    fn from(record: CalciumLoopingRecord) -> Self {
        Self {
            carbonator_temperature_k: record.carbonator_temperature_k,
            calciner_temperature_k: record.calciner_temperature_k,
            calcium_to_co2_ratio: record.calcium_to_co2_ratio,
            oxide_utilization: record.oxide_utilization,
            sulfate_removal: record.sulfate_removal,
            calcination: record.calcination,
            purge_fraction: record.purge_fraction,
            nitrogen_carryover: record.nitrogen_carryover,
        }
    }
}

macro_rules! optional_number_record {
    ($record:ident, $spec:ident, $($field:ident),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct $record {
            $(
                #[serde(default, skip_serializing_if = "Option::is_none")]
                $field: Option<f64>,
            )+
        }

        impl From<$spec> for $record {
            fn from(s: $spec) -> Self {
                Self { $($field: s.$field,)+ }
            }
        }

        impl From<$record> for $spec {
            fn from(s: $record) -> Self {
                Self { $($field: s.$field,)+ }
            }
        }

        impl $record {
            fn numbers(&self) -> impl Iterator<Item = f64> {
                [$(self.$field,)+].into_iter().flatten()
            }
        }
    };
}

optional_number_record!(
    CycloneRecord,
    CycloneSpec,
    body_diameter_m,
    gas_outlet_diameter_m,
    inlet_height_m,
    inlet_width_m,
    vortex_finder_immersion_m,
    total_height_m,
    cylinder_height_m,
    dust_outlet_diameter_m,
    gas_viscosity_pa_s,
);
optional_number_record!(
    HydrocycloneRecord,
    HydrocycloneSpec,
    solids_recovery,
    liquor_recovery
);
optional_number_record!(
    CakeSeparationRecord,
    CakeSeparationSpec,
    solids_recovery,
    cake_liquor_fraction
);
optional_number_record!(SolidsWasherRecord, SolidsWasherSpec, cake_liquor_fraction);
optional_number_record!(
    DryerRecord,
    DryerSpec,
    water_evaporation_fraction,
    outlet_temperature_k
);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SpecifiedCollectorRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pressure_drop_pa: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mesh_edges_m: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    capture_by_bin: Vec<f64>,
}

impl SpecifiedCollectorRecord {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.pressure_drop_pa
            .into_iter()
            .chain(self.mesh_edges_m.iter().copied())
            .chain(self.capture_by_bin.iter().copied())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct VenturiRecord {
    #[serde(skip_serializing_if = "SpecifiedCollectorRecord::is_empty")]
    collection: SpecifiedCollectorRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    droplet_recovery: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    water_evaporation_fraction: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outlet_temperature_k: Option<f64>,
}

impl From<&VenturiScrubberSpec> for VenturiRecord {
    fn from(s: &VenturiScrubberSpec) -> Self {
        Self {
            collection: (&s.collection).into(),
            droplet_recovery: s.droplet_recovery,
            water_evaporation_fraction: s.water_evaporation_fraction,
            outlet_temperature_k: s.outlet_temperature_k,
        }
    }
}

impl From<VenturiRecord> for VenturiScrubberSpec {
    fn from(s: VenturiRecord) -> Self {
        Self {
            collection: s.collection.into(),
            droplet_recovery: s.droplet_recovery,
            water_evaporation_fraction: s.water_evaporation_fraction,
            outlet_temperature_k: s.outlet_temperature_k,
        }
    }
}

impl From<&SpecifiedDryCollectorSpec> for SpecifiedCollectorRecord {
    fn from(s: &SpecifiedDryCollectorSpec) -> Self {
        Self {
            pressure_drop_pa: s.pressure_drop_pa,
            mesh_edges_m: s.mesh_edges_m.clone(),
            capture_by_bin: s.capture_by_bin.clone(),
        }
    }
}

impl From<SpecifiedCollectorRecord> for SpecifiedDryCollectorSpec {
    fn from(s: SpecifiedCollectorRecord) -> Self {
        Self {
            pressure_drop_pa: s.pressure_drop_pa,
            mesh_edges_m: s.mesh_edges_m,
            capture_by_bin: s.capture_by_bin,
        }
    }
}

/// Solids specification, tagged by unit kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SolidsRecord {
    Cyclone(CycloneRecord),
    Hydrocyclone(HydrocycloneRecord),
    RotaryFilter(CakeSeparationRecord),
    Centrifuge(CakeSeparationRecord),
    SolidsWasher(SolidsWasherRecord),
    Dryer(DryerRecord),
    Baghouse(SpecifiedCollectorRecord),
    ElectrostaticPrecipitator(SpecifiedCollectorRecord),
    VenturiScrubber(VenturiRecord),
    Crystallizer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outlet_temperature_k: Option<f64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        grow_sized_seeds: bool,
    },
    Crusher {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mesh_edges_m: Vec<f64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        daughter_mass_fractions: Vec<Vec<f64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jaw_rating: Option<JawCrusherRatingRecord>,
    },
    Granulator {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed_diameter_m: Option<f64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        product_mesh_edges_m: Vec<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        calibration_residence_s: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        calibration_count_ratio: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        residence_s: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_count_ratio: Option<f64>,
    },
    SolidsSeparator {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        solids_recovery: Option<f64>,
    },
    Screen {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        oversize_recovery_by_bin: Vec<f64>,
    },
    CalciumLooping(CalciumLoopingRecord),
    Carbonator {
        temperature_k: f64,
        oxide_utilization: f64,
        sulfate_removal: f64,
        nitrogen_carryover: f64,
    },
    Calciner {
        temperature_k: f64,
        pressure_pa: f64,
        calcination: f64,
    },
}

impl From<&SolidsSpec> for SolidsRecord {
    fn from(s: &SolidsSpec) -> Self {
        match s {
            SolidsSpec::Cyclone(s) => Self::Cyclone((*s).into()),
            SolidsSpec::Hydrocyclone(s) => Self::Hydrocyclone((*s).into()),
            SolidsSpec::RotaryFilter(s) => Self::RotaryFilter((*s).into()),
            SolidsSpec::Centrifuge(s) => Self::Centrifuge((*s).into()),
            SolidsSpec::SolidsWasher(s) => Self::SolidsWasher((*s).into()),
            SolidsSpec::Dryer(s) => Self::Dryer((*s).into()),
            SolidsSpec::Baghouse(s) => Self::Baghouse(s.into()),
            SolidsSpec::ElectrostaticPrecipitator(s) => Self::ElectrostaticPrecipitator(s.into()),
            SolidsSpec::VenturiScrubber(s) => Self::VenturiScrubber(s.into()),
            SolidsSpec::Crystallizer(s) => Self::Crystallizer {
                outlet_temperature_k: s.outlet_temperature_k,
                grow_sized_seeds: s.grow_sized_seeds,
            },
            SolidsSpec::Crusher(s) => Self::Crusher {
                mesh_edges_m: s.mesh_edges_m.clone(),
                daughter_mass_fractions: s.daughter_mass_fractions.clone(),
                jaw_rating: s.jaw_rating.map(Into::into),
            },
            SolidsSpec::Granulator(s) => Self::Granulator {
                seed_diameter_m: s.seed_diameter_m,
                product_mesh_edges_m: s.product_mesh_edges_m.clone(),
                calibration_residence_s: s.calibration_residence_s,
                calibration_count_ratio: s.calibration_count_ratio,
                residence_s: s.residence_s,
                target_count_ratio: s.target_count_ratio,
            },
            SolidsSpec::SolidsSeparator(spec) => Self::SolidsSeparator {
                solids_recovery: spec.solids_recovery,
            },
            SolidsSpec::Screen(spec) => Self::Screen {
                oversize_recovery_by_bin: spec.oversize_recovery_by_bin.clone(),
            },
            SolidsSpec::CalciumLooping(spec) => Self::CalciumLooping((*spec).into()),
            SolidsSpec::Carbonator(s) => Self::Carbonator {
                temperature_k: s.temperature_k,
                oxide_utilization: s.oxide_utilization,
                sulfate_removal: s.sulfate_removal,
                nitrogen_carryover: s.nitrogen_carryover,
            },
            SolidsSpec::Calciner(s) => Self::Calciner {
                temperature_k: s.temperature_k,
                pressure_pa: s.pressure_pa,
                calcination: s.calcination,
            },
        }
    }
}

impl TryFrom<SolidsRecord> for SolidsSpec {
    type Error = String;

    fn try_from(r: SolidsRecord) -> Result<Self, String> {
        Ok(match r {
            SolidsRecord::Cyclone(s) => Self::Cyclone(s.into()),
            SolidsRecord::Hydrocyclone(s) => Self::Hydrocyclone(s.into()),
            SolidsRecord::RotaryFilter(s) => Self::RotaryFilter(s.into()),
            SolidsRecord::Centrifuge(s) => Self::Centrifuge(s.into()),
            SolidsRecord::SolidsWasher(s) => Self::SolidsWasher(s.into()),
            SolidsRecord::Dryer(s) => Self::Dryer(s.into()),
            SolidsRecord::Baghouse(s) => Self::Baghouse(s.into()),
            SolidsRecord::ElectrostaticPrecipitator(s) => Self::ElectrostaticPrecipitator(s.into()),
            SolidsRecord::VenturiScrubber(s) => Self::VenturiScrubber(s.into()),
            SolidsRecord::Crystallizer {
                outlet_temperature_k,
                grow_sized_seeds,
            } => Self::Crystallizer(CrystallizerSpec {
                outlet_temperature_k,
                grow_sized_seeds,
            }),
            SolidsRecord::Crusher {
                mesh_edges_m,
                daughter_mass_fractions,
                jaw_rating,
            } => Self::Crusher(CrusherSpec {
                mesh_edges_m,
                daughter_mass_fractions,
                jaw_rating: jaw_rating.map(TryInto::try_into).transpose()?,
            }),
            SolidsRecord::Granulator {
                seed_diameter_m,
                product_mesh_edges_m,
                calibration_residence_s,
                calibration_count_ratio,
                residence_s,
                target_count_ratio,
            } => Self::Granulator(GranulatorSpec {
                seed_diameter_m,
                product_mesh_edges_m,
                calibration_residence_s,
                calibration_count_ratio,
                residence_s,
                target_count_ratio,
            }),
            SolidsRecord::SolidsSeparator { solids_recovery } => {
                Self::SolidsSeparator(SolidsSeparatorSpec { solids_recovery })
            }
            SolidsRecord::Screen {
                oversize_recovery_by_bin,
            } => Self::Screen(ScreenSpec {
                oversize_recovery_by_bin,
            }),
            SolidsRecord::CalciumLooping(record) => Self::CalciumLooping(record.into()),
            SolidsRecord::Carbonator {
                temperature_k,
                oxide_utilization,
                sulfate_removal,
                nitrogen_carryover,
            } => Self::Carbonator(CarbonatorSpec {
                temperature_k,
                oxide_utilization,
                sulfate_removal,
                nitrogen_carryover,
            }),
            SolidsRecord::Calciner {
                temperature_k,
                pressure_pa,
                calcination,
            } => Self::Calciner(CalcinerSpec {
                temperature_k,
                pressure_pa,
                calcination,
            }),
        })
    }
}

impl SolidsRecord {
    /// Every number set in the record.
    pub(crate) fn numbers(&self) -> Vec<f64> {
        match self {
            Self::Cyclone(s) => s.numbers().collect(),
            Self::Hydrocyclone(s) => s.numbers().collect(),
            Self::RotaryFilter(s) | Self::Centrifuge(s) => s.numbers().collect(),
            Self::SolidsWasher(s) => s.numbers().collect(),
            Self::Dryer(s) => s.numbers().collect(),
            Self::Crystallizer {
                outlet_temperature_k,
                ..
            } => outlet_temperature_k.iter().copied().collect(),
            Self::Crusher {
                mesh_edges_m,
                daughter_mass_fractions,
                jaw_rating,
            } => mesh_edges_m
                .iter()
                .chain(daughter_mass_fractions.iter().flatten())
                .copied()
                .chain(
                    jaw_rating
                        .as_ref()
                        .and_then(|rating| rating.closed_side_setting_m),
                )
                .collect(),
            Self::Granulator {
                seed_diameter_m,
                product_mesh_edges_m,
                calibration_residence_s,
                calibration_count_ratio,
                residence_s,
                target_count_ratio,
            } => product_mesh_edges_m
                .iter()
                .copied()
                .chain(
                    [
                        *seed_diameter_m,
                        *calibration_residence_s,
                        *calibration_count_ratio,
                        *residence_s,
                        *target_count_ratio,
                    ]
                    .into_iter()
                    .flatten(),
                )
                .collect(),
            Self::Baghouse(s) | Self::ElectrostaticPrecipitator(s) => s.numbers().collect(),
            Self::VenturiScrubber(s) => s
                .collection
                .numbers()
                .chain(
                    [
                        s.droplet_recovery,
                        s.water_evaporation_fraction,
                        s.outlet_temperature_k,
                    ]
                    .into_iter()
                    .flatten(),
                )
                .collect(),
            Self::SolidsSeparator { solids_recovery } => solids_recovery.iter().copied().collect(),
            Self::Screen {
                oversize_recovery_by_bin,
            } => oversize_recovery_by_bin.clone(),
            Self::CalciumLooping(s) => vec![
                s.carbonator_temperature_k,
                s.calciner_temperature_k,
                s.calcium_to_co2_ratio,
                s.oxide_utilization,
                s.sulfate_removal,
                s.calcination,
                s.purge_fraction,
                s.nitrogen_carryover,
            ],
            Self::Carbonator {
                temperature_k,
                oxide_utilization,
                sulfate_removal,
                nitrogen_carryover,
            } => vec![
                *temperature_k,
                *oxide_utilization,
                *sulfate_removal,
                *nitrogen_carryover,
            ],
            Self::Calciner {
                temperature_k,
                pressure_pa,
                calcination,
            } => vec![*temperature_k, *pressure_pa, *calcination],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_drawn_solids_load_with_missing_specs() {
        for kind in [
            "cyclone",
            "baghouse",
            "electrostatic_precipitator",
            "venturi_scrubber",
            "hydrocyclone",
            "rotary_filter",
            "centrifuge",
            "solids_washer",
            "dryer",
            "crusher",
            "granulator",
            "crystallizer",
        ] {
            let old = serde_json::json!({ "kind": kind });
            let record: SolidsRecord = serde_json::from_value(old.clone()).unwrap();
            let spec = SolidsSpec::try_from(record).unwrap();
            assert!(match &spec {
                SolidsSpec::Cyclone(s) => *s == CycloneSpec::default(),
                SolidsSpec::Baghouse(s) | SolidsSpec::ElectrostaticPrecipitator(s) =>
                    *s == SpecifiedDryCollectorSpec::default(),
                SolidsSpec::Hydrocyclone(s) => *s == HydrocycloneSpec::default(),
                SolidsSpec::RotaryFilter(s) | SolidsSpec::Centrifuge(s) =>
                    *s == CakeSeparationSpec::default(),
                SolidsSpec::SolidsWasher(s) => *s == SolidsWasherSpec::default(),
                SolidsSpec::Dryer(s) => *s == DryerSpec::default(),
                SolidsSpec::Crusher(s) => *s == CrusherSpec::default(),
                SolidsSpec::Granulator(s) => *s == GranulatorSpec::default(),
                SolidsSpec::Crystallizer(s) => *s == CrystallizerSpec::default(),
                SolidsSpec::VenturiScrubber(s) => *s == VenturiScrubberSpec::default(),
                _ => false,
            });
            assert_eq!(
                serde_json::to_value(SolidsRecord::from(&spec)).unwrap(),
                old
            );
        }
    }
}
