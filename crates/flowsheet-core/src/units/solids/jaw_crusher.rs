use crate::{MaterialStream, SpecIssue, SpecProblem};

use super::{CrusherSpec, UnitOutput};

/// Bounded product gradation re-rating for the Ciężkowski et al. laboratory jaw.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct JawCrusherRatingSpec {
    pub closed_side_setting_m: Option<f64>,
    /// The reference double-toggle jaw, plate geometry, stroke, and speed apply.
    pub reference_apparatus_confirmed: bool,
    /// The Jaźwica dolomite feed was impact-precrushed and screened as in the study.
    pub reference_feed_preparation_confirmed: bool,
}

impl JawCrusherRatingSpec {
    pub const CALIBRATION_ID: &str = "ciezkowski-2026-jazwica-dolomite-jaw-v1";
    pub const MATERIAL_ID: &str = "jazwica_dolomite";
    pub const FEED_MESH_M: [f64; 2] = [0.016, 0.025];
    pub const CSS_MIN_M: f64 = 0.0059;
    pub const CSS_MAX_M: f64 = 0.0085;
    pub const CSS_FIELD: &str = "Closed-side setting";
    pub const APPARATUS_FIELD: &str = "Reference apparatus";
    pub const FEED_PREPARATION_FIELD: &str = "Reference feed preparation";

    // The calibrated final class is the overflow above 10 mm. The upper feed edge
    // provides the finite native mesh bound without splitting that overflow.
    const PRODUCT_MESH_M: [f64; 8] = [0.0, 0.001, 0.002, 0.004, 0.0063, 0.008, 0.010, 0.025];

    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        if !self.reference_apparatus_confirmed {
            issues.push(SpecIssue {
                field: Self::APPARATUS_FIELD,
                problem: SpecProblem::Missing,
            });
        }
        if !self.reference_feed_preparation_confirmed {
            issues.push(SpecIssue {
                field: Self::FEED_PREPARATION_FIELD,
                problem: SpecProblem::Missing,
            });
        }
        match self.closed_side_setting_m {
            None => issues.push(SpecIssue {
                field: Self::CSS_FIELD,
                problem: SpecProblem::Missing,
            }),
            Some(css) if !(Self::CSS_MIN_M..=Self::CSS_MAX_M).contains(&css) => {
                issues.push(SpecIssue {
                    field: Self::CSS_FIELD,
                    problem: SpecProblem::OutOfRange,
                });
            }
            Some(_) => (),
        }
        issues
    }

    pub(super) fn calculate(&self, inlet: &MaterialStream) -> Result<UnitOutput, String> {
        if !self.issues().is_empty() {
            return Err("Confirm the reference jaw and feed preparation and enter a closed-side setting from 5.9 to 8.5 mm".into());
        }
        if inlet.molar_flow_mol_s != 0.0 {
            return Err("The calibrated jaw rating requires feed without a free carrier".into());
        }
        let mut outlet = inlet.clone();
        let mut flowing = outlet.particles.iter_mut().filter(|p| p.has_flow());
        let Some(population) = flowing.next() else {
            return Err(
                "The calibrated jaw rating requires one flowing dry Jaźwica dolomite population"
                    .into(),
            );
        };
        if flowing.next().is_some() || population.retained_mass_flow_kg_s() != 0.0 {
            return Err(
                "The calibrated jaw rating requires one flowing dry Jaźwica dolomite population"
                    .into(),
            );
        }
        let dry_mass = population.dry_mass_flow_kg_s();
        let specification = &mut population.specification;
        let [constituent] = specification.dry_constituents.as_mut_slice() else {
            return Err(
                "The calibrated jaw rating requires the sole dry constituent jazwica_dolomite"
                    .into(),
            );
        };
        if constituent.component != Self::MATERIAL_ID {
            return Err(
                "The calibrated jaw rating requires the sole dry constituent jazwica_dolomite"
                    .into(),
            );
        }
        if specification.mesh_edges_m.len() != Self::FEED_MESH_M.len()
            || specification
                .mesh_edges_m
                .iter()
                .zip(Self::FEED_MESH_M)
                .any(|(&actual, required)| !actual.is_finite() || (actual - required).abs() > 1e-12)
        {
            return Err(
                "The calibrated jaw rating requires a single 16–25 mm feed sieve class".into(),
            );
        }

        let css = self
            .closed_side_setting_m
            .ok_or("Missing closed-side setting")?;
        // Ciężkowski et al. (2026), DOI 10.3390/ma19112366, Figure 4.
        // Only calibration settings are included. See validation/solids/size-change-evidence.
        let cumulative = [
            [1307.0, 1126.5, 822.5, 526.0, 277.0, 179.0],
            [1320.5, 1156.5, 871.5, 601.0, 306.0, 192.0],
            [1356.5, 1215.0, 989.0, 763.5, 478.5, 228.0],
        ]
        .map(|row| row.map(|pixel| (1537.0 - pixel) / (1537.0 - 170.0)));
        let fractions = CrusherSpec::rate_sieve_gradation(
            css,
            &Self::PRODUCT_MESH_M[1..7],
            &[
                (Self::CSS_MIN_M, &cumulative[0]),
                (0.0072, &cumulative[1]),
                (Self::CSS_MAX_M, &cumulative[2]),
            ],
        )?;
        constituent.class_mass_kg_s = fractions
            .into_iter()
            .map(|fraction| dry_mass * fraction)
            .collect();
        specification.mesh_edges_m = Self::PRODUCT_MESH_M.to_vec();
        Ok(UnitOutput::new(
            vec![outlet],
            0.0,
            vec![
                format!("Jaw gradation calibration {} at {:.3} mm closed-side setting. The measured cuts are 1, 2, 4, 6.3, 8, and 10 mm.", Self::CALIBRATION_ID, css * 1000.0),
                "The jaw rating provides product gradation only. Capacity, power, and equipment sizing are unavailable. Leave the power port open.".into(),
            ],
        ))
    }
}
