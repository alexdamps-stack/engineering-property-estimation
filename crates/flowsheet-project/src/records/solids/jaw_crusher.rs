use flowsheet_core::units::solids::JawCrusherRatingSpec;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JawCrusherRatingRecord {
    calibration_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) closed_side_setting_m: Option<f64>,
    #[serde(default)]
    reference_apparatus_confirmed: bool,
    #[serde(default)]
    reference_feed_preparation_confirmed: bool,
}

impl From<JawCrusherRatingSpec> for JawCrusherRatingRecord {
    fn from(spec: JawCrusherRatingSpec) -> Self {
        Self {
            calibration_id: JawCrusherRatingSpec::CALIBRATION_ID.into(),
            closed_side_setting_m: spec.closed_side_setting_m,
            reference_apparatus_confirmed: spec.reference_apparatus_confirmed,
            reference_feed_preparation_confirmed: spec.reference_feed_preparation_confirmed,
        }
    }
}

impl TryFrom<JawCrusherRatingRecord> for JawCrusherRatingSpec {
    type Error = String;

    fn try_from(record: JawCrusherRatingRecord) -> Result<Self, String> {
        if record.calibration_id != Self::CALIBRATION_ID {
            return Err(format!(
                "Unknown jaw crusher calibration '{}'",
                record.calibration_id
            ));
        }
        Ok(Self {
            closed_side_setting_m: record.closed_side_setting_m,
            reference_apparatus_confirmed: record.reference_apparatus_confirmed,
            reference_feed_preparation_confirmed: record.reference_feed_preparation_confirmed,
        })
    }
}
