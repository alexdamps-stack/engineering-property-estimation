//! Product distillation curves, cut points and gap/overlap specifications of the
//! petroleum fractionator (#190).
//!
//! Each product's TBP curve is built from its composition by
//! [`thermo_data::TbpCurve`] from the normal boiling points and standard
//! liquid volumes (60 °F) of the package's pseudo-components; ASTM D86 follows
//! by the inverse API (Riazi–Daubert) conversion. The curves are on a
//! pseudo-component basis by default. The optional TBP liquid-equivalent
//! basis places calibrated pure light ends before the unchanged pseudo cuts.
//!
//! A product may be specified by a cut point, the TBP or D86 temperature at
//! a liquid volume percent, or by its signed 5–95% gap to another product.
//! An outer quasi-Newton (Broyden) iteration on the
//! logarithms of side-product, reflux or bottoms flows meets the targets,
//! with a converged column at each evaluation, including any standard-volume
//! products. The Jacobian starts from
//! forward differences. A cut point that the column cannot reach fails
//! explicitly: a target outside the pseudo-components' TBP range, a column
//! with no solution on the way, a residual that no longer decreases, or no
//! convergence within the iteration limit.

use std::borrow::Cow;
use std::fmt;

use thermo_data::{
    CurveComponent, D86_MAX_VOLUME_PERCENT, REPORTED_VOLUME_PERCENTS, TbpCurve, petroleum_light_end,
};

use super::petroleum::{
    DrawRate, FractionatorBottom, FractionatorTop, PetroleumFractionatorSpec, standard_volumes,
};
use super::{
    BottomSpecification, DistillationColumnResult, DistillationCondenser, TopSpecification,
};
use crate::MaterialStream;
use crate::unit::{Sign, SpecIssue, SpecProblem, check_optional};
use crate::units::{CalcContext, UnitOutput};

/// Cut-point residual at which the specification is met, K.
pub const CUT_POINT_TOLERANCE_K: f64 = 1e-6;
const CUT_POINT_ITERATIONS: usize = 25;
/// Forward-difference step in the logarithm of the molar flow.
const DIFFERENCE_STEP: f64 = 1e-4;
/// Largest change of the logarithm of a molar flow in one step.
const MAX_LOG_STEP: f64 = 0.5;
const STEP_HALVINGS: usize = 4;

/// Distillation curve of a cut-point specification.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CurveBasis {
    /// True boiling point curve.
    #[default]
    Tbp,
    /// ASTM D86 curve converted from the TBP curve (0 to 95 vol%).
    AstmD86,
}

impl CurveBasis {
    fn temperature(self, curve: &ProductTbp, volume_percent: f64) -> Result<f64, String> {
        match self {
            Self::Tbp => curve.temperature_at(volume_percent),
            Self::AstmD86 => curve
                .pseudo
                .as_ref()
                .expect("D86 requires the pseudo-component basis")
                .d86_temperature_at(volume_percent)
                .map_err(|e| e.to_string()),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Tbp => "TBP",
            Self::AstmD86 => "D86",
        }
    }
}

pub(super) fn check_light_end_specs(spec: &PetroleumFractionatorSpec, issues: &mut Vec<SpecIssue>) {
    let d86 = |basis| basis == CurveBasis::AstmD86;
    if matches!(spec.top, FractionatorTop::DistillateCutPoint(cut) if d86(cut.basis))
        || matches!(spec.bottom, FractionatorBottom::ReboilerCutPoint(cut) if d86(cut.basis))
        || (0..usize::from(spec.side_draws)).any(|k| match spec.product(k).rate {
            DrawRate::CutPoint(cut) => d86(cut.basis),
            DrawRate::GapOverlap(gap) => d86(gap.basis),
            _ => false,
        })
    {
        issues.push(SpecIssue {
            field: "ASTM D86 with the light-end liquid-equivalent curve basis",
            problem: SpecProblem::NotAvailableForKind,
        });
    }
}

/// Cut-point specification of a product: the temperature of its TBP or
/// D86 curve at a liquid volume percent distilled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutPoint {
    pub basis: CurveBasis,
    /// Liquid volume percent distilled: 0 to 100 (TBP) or 0 to 95 (D86).
    pub volume_percent: f64,
    /// Specified temperature, K.
    pub temperature_k: Option<f64>,
    /// Starting molar flow, mol/s. For a distillate cut point this is the
    /// reflux flow, as it is for a bottoms cut point paired with a fixed
    /// distillate rate. Otherwise it is the specified product's flow.
    pub estimate_mol_s: Option<f64>,
}

impl Default for CutPoint {
    fn default() -> Self {
        Self {
            basis: CurveBasis::Tbp,
            volume_percent: 95.0,
            temperature_k: None,
            estimate_mol_s: None,
        }
    }
}

impl CutPoint {
    pub(super) fn issues(&self, out: &mut Vec<SpecIssue>, product: CutProduct) {
        let (percent, temperature, flow) = match product {
            CutProduct::Distillate => (
                "distillate cut-point volume percent",
                "distillate cut-point temperature",
                "distillate cut-point flow estimate",
            ),
            CutProduct::Bottoms => (
                "bottoms cut-point volume percent",
                "bottoms cut-point temperature",
                "bottoms cut-point flow estimate",
            ),
            CutProduct::SideDraw(_) => (
                "side-product cut-point volume percent",
                "side-product cut-point temperature",
                "side-product cut-point flow estimate",
            ),
        };
        let max = match self.basis {
            CurveBasis::Tbp => 100.0,
            CurveBasis::AstmD86 => D86_MAX_VOLUME_PERCENT,
        };
        if !(0.0..=max).contains(&self.volume_percent) {
            out.push(SpecIssue {
                field: percent,
                problem: SpecProblem::OutOfRange,
            });
        }
        check_optional(out, temperature, self.temperature_k, Sign::Positive);
        if let Some(estimate) = self.estimate_mol_s
            && !(estimate.is_finite() && estimate > 0.0)
        {
            out.push(SpecIssue {
                field: flow,
                problem: SpecProblem::OutOfRange,
            });
        }
    }
}

/// Comparison product for a side-product gap/overlap specification.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GapProduct {
    /// Total distillate, including both outlets of a split condenser.
    #[default]
    Distillate,
    Bottoms,
    /// One-based side product number, independent of its draw stage.
    SideDraw(u16),
}

/// Signed temperature difference T(5 vol% of the heavier product) minus
/// T(95 vol% of the lighter product), using the same basis for both.
/// Products are ordered by stage, from distillate to bottoms.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GapOverlap {
    pub basis: CurveBasis,
    pub other_product: GapProduct,
    /// Target difference in K: positive for a gap, negative for an overlap.
    pub difference_k: Option<f64>,
    /// Optional starting molar flow of the side product owning this spec.
    pub estimate_mol_s: Option<f64>,
}

impl GapOverlap {
    fn ordered_pair(
        self,
        spec: &PetroleumFractionatorSpec,
        draw: usize,
    ) -> Option<(CutProduct, CutProduct)> {
        let product = CutProduct::SideDraw(draw);
        let pair = match self.other_product {
            GapProduct::Distillate => (CutProduct::Distillate, product),
            GapProduct::Bottoms => (product, CutProduct::Bottoms),
            GapProduct::SideDraw(k) if (1..=spec.side_draws).contains(&k) => {
                let k = usize::from(k - 1);
                let other = CutProduct::SideDraw(k);
                match spec.product(draw).stage.cmp(&spec.product(k).stage) {
                    std::cmp::Ordering::Less => (product, other),
                    std::cmp::Ordering::Greater => (other, product),
                    std::cmp::Ordering::Equal => return None,
                }
            }
            GapProduct::SideDraw(_) => return None,
        };
        Some(pair)
    }

    pub(super) fn issues(
        self,
        out: &mut Vec<SpecIssue>,
        spec: &PetroleumFractionatorSpec,
        draw: usize,
    ) {
        let field = "side-product gap/overlap comparison product";
        if self.ordered_pair(spec, draw).is_none() {
            out.push(SpecIssue {
                field,
                problem: SpecProblem::OutOfRange,
            });
        } else if let GapProduct::SideDraw(k) = self.other_product
            && usize::from(k) <= draw
            && let DrawRate::GapOverlap(other) = spec.product(usize::from(k - 1)).rate
            && other.other_product == GapProduct::SideDraw(draw as u16 + 1)
            && self.basis == other.basis
        {
            out.push(SpecIssue {
                field,
                problem: SpecProblem::Duplicate,
            });
        }
        check_optional(
            out,
            "side-product gap/overlap temperature difference",
            self.difference_k,
            Sign::Any,
        );
        if self.estimate_mol_s.is_some() {
            check_optional(
                out,
                "side-product gap/overlap flow estimate",
                self.estimate_mol_s,
                Sign::Positive,
            );
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CutProduct {
    Distillate,
    Bottoms,
    SideDraw(usize),
}

impl CutProduct {
    fn composition<'a>(
        self,
        spec: &PetroleumFractionatorSpec,
        outlets: &'a [MaterialStream],
    ) -> Cow<'a, [f64]> {
        let port = match self {
            Self::Distillate => return distillate_composition(spec, outlets),
            Self::Bottoms => 1,
            Self::SideDraw(k) => 2 + k,
        };
        Cow::Borrowed(
            outlets[port]
                .state
                .as_ref()
                .expect("column products carry a state")
                .mole_fractions
                .as_slice(),
        )
    }
}

impl fmt::Display for CutProduct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Distillate => f.write_str("distillate"),
            Self::Bottoms => f.write_str("bottoms"),
            Self::SideDraw(k) => write!(f, "side draw {}", k + 1),
        }
    }
}

/// The top specification refers to total distillate, including both outlets
/// of a partial vapor-and-liquid condenser.
fn distillate_composition<'a>(
    spec: &PetroleumFractionatorSpec,
    outlets: &'a [MaterialStream],
) -> Cow<'a, [f64]> {
    let overhead = &outlets[0];
    let z = |outlet: &'a MaterialStream| {
        outlet
            .state
            .as_ref()
            .expect("column products carry a state")
            .mole_fractions
            .as_slice()
    };
    if matches!(
        spec.condenser,
        DistillationCondenser::PartialVaporLiquid { .. }
    ) {
        let liquid = &outlets[2 + usize::from(spec.side_draws)];
        let vapor_share =
            overhead.molar_flow_mol_s / (overhead.molar_flow_mol_s + liquid.molar_flow_mol_s);
        Cow::Owned(
            z(overhead)
                .iter()
                .zip(z(liquid))
                .map(|(y, x)| vapor_share * y + (1.0 - vapor_share) * x)
                .collect(),
        )
    } else {
        Cow::Borrowed(z(overhead))
    }
}

/// TBP and D86 points of one product at [`REPORTED_VOLUME_PERCENTS`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProductCurve {
    /// Outlet port label (`overhead`, `bottoms`, `side draw k`,
    /// `liquid distillate`) or `total distillate` for a combined curve specification.
    pub product: String,
    /// Whether the TBP curve uses saturated-liquid equivalents for light ends.
    pub light_end_liquid_equivalent: bool,
    /// Mole fraction of the product left out of the selected curve basis.
    pub excluded_mole_fraction: f64,
    /// `(volume %, K)` TBP points.
    pub tbp_k: Vec<(f64, f64)>,
    /// `(volume %, K)` ASTM D86 points.
    pub d86_k: Vec<(f64, f64)>,
}

/// Normal boiling temperatures and reference molar volumes in package order.
pub(super) struct CurveData {
    pseudo: Vec<Option<(f64, f64)>>,
    /// Empty on the pseudo-component basis.
    light: Vec<Option<(f64, f64)>>,
}

/// Pure light ends occupy steps at their normal boiling points. Only the
/// remaining volume is distributed over the pseudo-components' intervals.
struct ProductTbp {
    pseudo: Option<TbpCurve>,
    pseudo_volume: f64,
    light: Vec<(f64, f64)>,
}

impl ProductTbp {
    fn temperature_at(&self, percent: f64) -> Result<f64, String> {
        let mut pseudo_percent = percent;
        if !self.light.is_empty() && (percent < 100.0 || self.pseudo.is_none()) {
            let light_volume: f64 = self.light.iter().map(|&(_, volume)| volume).sum();
            let mut remaining = percent / 100.0 * (self.pseudo_volume + light_volume);
            for &(temperature, volume) in &self.light {
                if remaining <= volume {
                    return Ok(temperature);
                }
                remaining -= volume;
            }
            if self.pseudo.is_none() {
                return Ok(self.light.last().expect("light ends present").0);
            }
            pseudo_percent = (100.0 * remaining / self.pseudo_volume).min(100.0);
        }
        self.pseudo
            .as_ref()
            .expect("curve has positive characterised volume")
            .temperature_at(pseudo_percent)
            .map_err(|e| e.to_string())
    }
}

impl CurveData {
    pub(super) fn new(
        spec: &PetroleumFractionatorSpec,
        ctx: &CalcContext<'_>,
    ) -> Result<Self, String> {
        let volumes = standard_volumes(ctx)?;
        let components = ctx
            .package()
            .formation_components()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            pseudo: components
                .iter()
                .zip(volumes)
                .map(|(c, v)| {
                    c.pseudo_characterisation()
                        .zip(v)
                        .map(|(p, v)| (p.input.normal_boiling_point_k, v))
                })
                .collect(),
            light: if spec.include_light_ends {
                components
                    .iter()
                    .map(|c| {
                        petroleum_light_end(c.cas()).map(|data| {
                            (
                                data.normal_boiling_point_k,
                                data.saturated_liquid_molar_density_mol_m3.recip(),
                            )
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            },
        })
    }

    pub(super) fn validate_light_end_inlets(
        &self,
        inlets: &[MaterialStream],
        ids: &[&str],
    ) -> Result<(), String> {
        let unit: Vec<f64> = self.pseudo.iter().map(|d| f64::from(d.is_some())).collect();
        let (_, pseudo) = self.pseudo_curve(&unit)?;
        let pseudo_start = match pseudo {
            Some(curve) => curve.temperature_at(0.0).map_err(|e| e.to_string())?,
            None => return Err("petroleum fractionator needs characterised pseudo-components; the selected package has none".into()),
        };
        let mut light_present = false;
        for inlet in inlets.iter().filter(|s| s.molar_flow_mol_s > 0.0) {
            let Some(state) = &inlet.state else { continue };
            for (i, &z) in state.mole_fractions.iter().enumerate() {
                if z <= 0.0 || self.pseudo[i].is_some() {
                    continue;
                }
                let Some((boiling_point, _)) = self.light[i] else {
                    return Err(format!(
                        "petroleum fractionator light-end TBP basis has no calibrated liquid-equivalent data for {}",
                        ids[i]
                    ));
                };
                if boiling_point >= pseudo_start {
                    return Err(format!(
                        "petroleum fractionator light-end TBP basis requires {} to boil below the first pseudo-component interval ({pseudo_start:.2} K)",
                        ids[i]
                    ));
                }
                light_present = true;
            }
        }
        if !light_present {
            return Err(
                "petroleum fractionator light-end TBP basis needs ethane or propane in an inlet"
                    .into(),
            );
        }
        Ok(())
    }

    fn pseudo_curve(&self, x: &[f64]) -> Result<(f64, Option<TbpCurve>), String> {
        let components: Vec<_> = self
            .pseudo
            .iter()
            .zip(x)
            .filter_map(|(data, x)| {
                let (tb, v) = (*data)?;
                Some(CurveComponent {
                    normal_boiling_point_k: tb,
                    liquid_volume: x.max(0.0) * v,
                })
            })
            .collect();
        let volume = components.iter().map(|c| c.liquid_volume).sum();
        let curve = if volume > 0.0 {
            Some(TbpCurve::from_components(&components).map_err(|e| e.to_string())?)
        } else {
            None
        };
        Ok((volume, curve))
    }

    /// TBP curve and excluded mole fraction of the chosen basis.
    fn curve(&self, x: &[f64]) -> Result<Option<(ProductTbp, f64)>, String> {
        let (pseudo_volume, pseudo) = self.pseudo_curve(x)?;
        let mut excluded = 0.0;
        let mut light = Vec::new();
        for (i, &fraction) in x
            .iter()
            .enumerate()
            .filter(|(i, _)| self.pseudo[*i].is_none())
        {
            if let Some(&(tb, v)) = self.light.get(i).and_then(Option::as_ref) {
                if fraction > 0.0 {
                    light.push((tb, fraction * v));
                }
            } else {
                excluded += fraction;
            }
        }
        if pseudo.is_none() && light.is_empty() {
            return Ok(None);
        }
        light.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Some((
            ProductTbp {
                pseudo,
                pseudo_volume,
                light,
            },
            excluded,
        )))
    }

    /// Conservative TBP range of the components with curve data, K.
    fn range(&self) -> Result<(f64, f64), String> {
        let unit = vec![1.0; self.pseudo.len()];
        let (curve, _) = self.curve(&unit)?.expect("checked pseudo-components");
        Ok((
            curve.temperature_at(0.0).unwrap(),
            curve.temperature_at(100.0).unwrap(),
        ))
    }
}

/// The material outlet labels of a fractionator, in output order.
fn product_labels(spec: &PetroleumFractionatorSpec) -> Vec<String> {
    ["overhead".to_owned(), "bottoms".to_owned()]
        .into_iter()
        .chain((1..=spec.side_draws).map(|k| format!("side draw {k}")))
        .chain(
            matches!(
                spec.condenser,
                DistillationCondenser::PartialVaporLiquid { .. }
            )
            .then(|| "liquid distillate".to_owned()),
        )
        .collect()
}

/// TBP and, on the pseudo-component basis, D86 points of each product. A product
/// whose curve cannot be formed is reported as a warning.
pub(super) fn product_curves(
    spec: &PetroleumFractionatorSpec,
    output: &mut UnitOutput,
    data: &CurveData,
) -> Vec<ProductCurve> {
    let mut curves = Vec::new();
    let needs_total = matches!(spec.top, FractionatorTop::DistillateCutPoint(_))
        || (0..usize::from(spec.side_draws)).any(|k| {
            matches!(
                spec.product(k).rate,
                DrawRate::GapOverlap(GapOverlap {
                    other_product: GapProduct::Distillate,
                    ..
                })
            )
        });
    let total = (needs_total
        && matches!(
            spec.condenser,
            DistillationCondenser::PartialVaporLiquid { .. }
        ))
    .then(|| {
        (
            "total distillate".to_owned(),
            distillate_composition(spec, &output.outlets),
        )
    });
    let products = product_labels(spec)
        .into_iter()
        .zip(&output.outlets)
        .filter_map(|(label, outlet)| {
            let state = outlet.state.as_ref()?;
            Some((label, Cow::Borrowed(state.mole_fractions.as_slice())))
        })
        .chain(total);
    for (label, z) in products {
        let points = data.curve(&z).and_then(|curve| {
            let Some((curve, excluded)) = curve else {
                return Ok(None);
            };
            let mut tbp = Vec::new();
            let mut d86 = Vec::new();
            for v in REPORTED_VOLUME_PERCENTS {
                tbp.push((v, curve.temperature_at(v)?));
                if !spec.include_light_ends {
                    d86.push((v, CurveBasis::AstmD86.temperature(&curve, v)?));
                }
            }
            Ok(Some((tbp, d86, excluded)))
        });
        match points {
            Ok(Some((tbp_k, d86_k, excluded_mole_fraction))) => curves.push(ProductCurve {
                product: label,
                light_end_liquid_equivalent: spec.include_light_ends,
                excluded_mole_fraction,
                tbp_k,
                d86_k,
            }),
            Ok(None) => {}
            Err(e) => output
                .warnings
                .push(format!("{label} distillation curve is not reported: {e}")),
        }
    }
    curves
}

/// Solves a column calculation at the trial molar flows.
type Rates = fn(
    &PetroleumFractionatorSpec,
    &[MaterialStream],
    &CalcContext<'_>,
    Option<f64>,
) -> Result<(UnitOutput, DistillationColumnResult), String>;

#[derive(Clone, Copy)]
enum CurveTarget {
    CutPoint(CutPoint),
    GapOverlap {
        gap: GapOverlap,
        lighter: CutProduct,
        heavier: CutProduct,
    },
}

impl CurveTarget {
    fn estimate_mol_s(self) -> Option<f64> {
        match self {
            Self::CutPoint(cut) => cut.estimate_mol_s,
            Self::GapOverlap { gap, .. } => gap.estimate_mol_s,
        }
    }

    fn measure(
        self,
        product: CutProduct,
        data: &CurveData,
        spec: &PetroleumFractionatorSpec,
        outlets: &[MaterialStream],
    ) -> Result<f64, String> {
        let temperature = |product: CutProduct, basis: CurveBasis, percent, kind| {
            let z = product.composition(spec, outlets);
            let (curve, _) = data.curve(&z)?.ok_or_else(|| {
                format!("{product} carries no component on the selected curve basis for its {kind}")
            })?;
            basis.temperature(&curve, percent)
        };
        match self {
            Self::CutPoint(cut) => temperature(product, cut.basis, cut.volume_percent, "cut point"),
            Self::GapOverlap {
                gap,
                lighter,
                heavier,
            } => Ok(temperature(heavier, gap.basis, 5.0, "gap/overlap")?
                - temperature(lighter, gap.basis, 95.0, "gap/overlap")?),
        }
    }

    fn label(self, product: CutProduct) -> String {
        match self {
            Self::CutPoint(cut) => {
                format!(
                    "{product} {} {} vol%",
                    cut.basis.label(),
                    cut.volume_percent
                )
            }
            Self::GapOverlap {
                gap,
                lighter,
                heavier,
            } => {
                format!("{lighter} to {heavier} {} gap/overlap", gap.basis.label())
            }
        }
    }
}

/// Solves a fractionator with curve specifications by an outer iteration on trial
/// molar flows; `rates` solves the column at those flows.
pub(super) fn solve(
    spec: &PetroleumFractionatorSpec,
    inlets: &[MaterialStream],
    ctx: &CalcContext<'_>,
    data: &CurveData,
    rates: Rates,
) -> Result<(UnitOutput, DistillationColumnResult), String> {
    let draws = usize::from(spec.side_draws);
    let top = match spec.top {
        FractionatorTop::DistillateCutPoint(c) => {
            Some((CutProduct::Distillate, CurveTarget::CutPoint(c)))
        }
        FractionatorTop::Column(_) => None,
    };
    let bottom = match spec.bottom {
        FractionatorBottom::ReboilerCutPoint(c) => {
            Some((CutProduct::Bottoms, CurveTarget::CutPoint(c)))
        }
        _ => None,
    };
    let specifications: Vec<_> = top
        .into_iter()
        .chain(bottom)
        .chain((0..draws).filter_map(|k| match spec.product(k).rate {
            DrawRate::CutPoint(c) => Some((CutProduct::SideDraw(k), CurveTarget::CutPoint(c))),
            DrawRate::GapOverlap(gap) => {
                let (lighter, heavier) =
                    gap.ordered_pair(spec, k).expect("checked gap/overlap pair");
                Some((
                    CutProduct::SideDraw(k),
                    CurveTarget::GapOverlap {
                        gap,
                        lighter,
                        heavier,
                    },
                ))
            }
            _ => None,
        }))
        .collect();
    if specifications.is_empty() {
        return rates(spec, inlets, ctx, None);
    }
    let (kind, description) = if specifications
        .iter()
        .any(|(_, target)| matches!(target, CurveTarget::GapOverlap { .. }))
    {
        ("curve", "curve specifications")
    } else {
        ("cut-point", "cut points")
    };
    // When D is already specified, the bottoms flow follows from the total
    // material balance. Vary reflux in that case to change its composition.
    let bottoms_vary_reflux = bottom.is_some()
        && matches!(
            spec.top,
            FractionatorTop::Column(TopSpecification::DistillateRate(_))
        );
    if data.pseudo.iter().all(Option::is_none) {
        return Err(
            "petroleum fractionator needs characterised pseudo-components; the selected package has none"
                .into(),
        );
    }
    let (low, high) = data.range()?;
    let span = if spec.include_light_ends {
        "light-end liquid-equivalent TBP curve"
    } else {
        "pseudo-components' TBP curve"
    };
    let mut targets = Vec::new();
    for &(product, measurement) in &specifications {
        let target = match measurement {
            CurveTarget::CutPoint(cut) => {
                let target = cut.temperature_k.expect("checked cut-point temperature");
                let attainable = if spec.include_light_ends {
                    (low..=high).contains(&target)
                } else {
                    low < target && target < high
                };
                if cut.basis == CurveBasis::Tbp && !attainable {
                    return Err(format!(
                        "petroleum fractionator {product} cut point {target} K is not attainable: the {span} spans {low:.2} to {high:.2} K"
                    ));
                }
                target
            }
            CurveTarget::GapOverlap { gap, .. } => {
                let target = gap.difference_k.expect("checked gap/overlap difference");
                if gap.basis == CurveBasis::Tbp && target.abs() > high - low {
                    return Err(format!(
                        "petroleum fractionator {} target {target} K is not attainable: the {span} spans {low:.2} to {high:.2} K",
                        measurement.label(product)
                    ));
                }
                target
            }
        };
        targets.push(target);
    }
    let feed: f64 = inlets[..usize::from(spec.feeds)]
        .iter()
        .map(|s| s.molar_flow_mol_s)
        .sum();
    let side_start = feed / (2.0 * (draws as f64 + 1.0));
    let side_total: f64 = (0..draws)
        .map(|k| match spec.product(k).rate {
            DrawRate::Molar(Some(flow)) => flow,
            DrawRate::CutPoint(c) => c.estimate_mol_s.unwrap_or(side_start),
            DrawRate::GapOverlap(gap) => gap.estimate_mol_s.unwrap_or(side_start),
            _ => side_start,
        })
        .sum();
    let liquid_distillate = match spec.condenser {
        DistillationCondenser::PartialVaporLiquid {
            liquid_distillate_mol_s,
        } => liquid_distillate_mol_s.expect("checked liquid distillate rate"),
        _ => 0.0,
    };
    let available_to_bottoms = feed - side_total - liquid_distillate;
    let bottoms_start = if available_to_bottoms > 0.0 {
        0.5 * available_to_bottoms
    } else {
        0.5 * side_start
    };
    let reflux_start = match (&spec.top, &spec.bottom) {
        (FractionatorTop::Column(TopSpecification::DistillateRate(Some(d))), _) => 2.0 * d,
        (_, FractionatorBottom::Reboiler(BottomSpecification::DistillateFraction(Some(f)))) => {
            2.0 * f * feed
        }
        _ => 0.6 * feed,
    };
    let mut u: Vec<f64> = specifications
        .iter()
        .map(|(product, c)| {
            let start = match product {
                CutProduct::Distillate => reflux_start,
                CutProduct::Bottoms if bottoms_vary_reflux => reflux_start,
                CutProduct::Bottoms => bottoms_start,
                CutProduct::SideDraw(_) => side_start,
            };
            c.estimate_mol_s().unwrap_or(start).ln()
        })
        .collect();
    let flow_labels: Vec<_> = specifications
        .iter()
        .map(|(product, _)| match product {
            CutProduct::Distillate => "reflux (distillate target)".to_owned(),
            CutProduct::Bottoms if bottoms_vary_reflux => "reflux (bottoms target)".to_owned(),
            _ => product.to_string(),
        })
        .collect();
    let flow_labels = flow_labels.join(", ");
    let mut column = spec.clone();
    column.products.resize(draws, Default::default());
    let evaluate =
        |u: &[f64]| -> Result<(Vec<f64>, (UnitOutput, DistillationColumnResult)), String> {
            let mut column = column.clone();
            let mut fixed_reflux = None;
            for ((product, _), u) in specifications.iter().zip(u) {
                let rate = u.exp();
                if !(rate.is_finite() && rate > 0.0) {
                    return Err(format!(
                        "{product} trial molar flow must be positive and finite"
                    ));
                }
                let flow = Some(rate);
                match product {
                    CutProduct::Distillate => {
                        column.top = TopSpecification::RefluxRate(flow).into()
                    }
                    CutProduct::Bottoms if bottoms_vary_reflux => fixed_reflux = flow,
                    CutProduct::Bottoms => {
                        column.bottom =
                            FractionatorBottom::Reboiler(BottomSpecification::BottomsRate(flow))
                    }
                    CutProduct::SideDraw(k) => column.products[*k].rate = DrawRate::Molar(flow),
                }
            }
            let solved = rates(&column, inlets, ctx, fixed_reflux)?;
            let residuals = specifications
                .iter()
                .zip(&targets)
                .map(|(&(product, measurement), target)| {
                    Ok(measurement.measure(product, data, spec, &solved.0.outlets)? - target)
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok((residuals, solved))
        };
    let flows = |u: &[f64]| u.iter().map(|u| u.exp()).collect::<Vec<_>>();
    let norm = |r: &[f64]| r.iter().map(|r| r * r).sum::<f64>().sqrt();
    let (mut r, mut solved) = evaluate(&u).map_err(|e| {
        format!(
            "petroleum fractionator {kind} iteration at the starting molar flows ({flow_labels}) {:?} mol/s: {e}",
            flows(&u)
        )
    })?;
    let jacobian = |u: &[f64], r: &[f64]| -> Result<Vec<Vec<f64>>, String> {
        thermo_types::performance::Work::ColumnJacobianBuild.record();
        let m = u.len();
        let mut jac = vec![vec![0.0; m]; m];
        for j in 0..m {
            let mut shifted = u.to_vec();
            shifted[j] += DIFFERENCE_STEP;
            let (rj, _) = evaluate(&shifted).map_err(|e| {
                format!(
                    "petroleum fractionator {kind} sensitivity at molar flows ({flow_labels}) {:?} mol/s: {e}",
                    flows(&shifted)
                )
            })?;
            for i in 0..m {
                jac[i][j] = (rj[i] - r[i]) / DIFFERENCE_STEP;
            }
        }
        Ok(jac)
    };
    if r.iter().all(|r| r.abs() <= CUT_POINT_TOLERANCE_K) {
        return Ok(solved);
    }
    let mut jac = jacobian(&u, &r)?;
    let mut fresh = true;
    let mut limited = 0;
    for _ in 0..CUT_POINT_ITERATIONS {
        if r.iter().all(|r| r.abs() <= CUT_POINT_TOLERANCE_K) {
            return Ok(solved);
        }
        thermo_types::performance::Work::ColumnNewtonIteration.record();
        let step = solve_linear(&jac, &r.iter().map(|r| -r).collect::<Vec<_>>()).ok_or_else(|| {
            format!(
                "petroleum fractionator {description} do not respond independently to the trial molar flows ({flow_labels}) {:?} mol/s",
                flows(&u)
            )
        })?;
        let largest = step.iter().fold(0.0_f64, |m, s| m.max(s.abs()));
        let mut scale = (MAX_LOG_STEP / largest).min(1.0);
        let mut accepted = None;
        let mut failure = None;
        for _ in 0..=STEP_HALVINGS {
            let trial: Vec<f64> = u.iter().zip(&step).map(|(u, s)| u + scale * s).collect();
            match evaluate(&trial) {
                Ok((rt, st)) if norm(&rt) < norm(&r) => {
                    accepted = Some((trial, rt, st));
                    break;
                }
                Ok(_) => {}
                Err(e) => failure = Some(e),
            }
            scale *= 0.5;
        }
        let Some((trial, rt, st)) = accepted else {
            if !fresh && failure.is_none() {
                // A stale quasi-Newton direction: restart from differences.
                jac = jacobian(&u, &r)?;
                fresh = true;
                continue;
            }
            return Err(unattained(
                &specifications,
                &targets,
                &r,
                &flows(&u),
                &flow_labels,
                kind,
                failure,
            ));
        };
        // Steps cut back by column failures twice in a row: the targets lie
        // beyond the flows the column can deliver.
        if failure.is_some() {
            limited += 1;
            if limited >= 2 {
                return Err(unattained(
                    &specifications,
                    &targets,
                    &rt,
                    &flows(&trial),
                    &flow_labels,
                    kind,
                    failure,
                ));
            }
        } else {
            limited = 0;
        }
        // Broyden update J += (Δr − J Δu) Δuᵀ / (Δuᵀ Δu).
        let du: Vec<f64> = trial.iter().zip(&u).map(|(a, b)| a - b).collect();
        let dd: f64 = du.iter().map(|d| d * d).sum();
        for i in 0..jac.len() {
            let predicted: f64 = jac[i].iter().zip(&du).map(|(j, d)| j * d).sum();
            let correction = (rt[i] - r[i] - predicted) / dd;
            for (j, d) in jac[i].iter_mut().zip(&du) {
                *j += correction * d;
            }
        }
        fresh = false;
        (u, r, solved) = (trial, rt, st);
    }
    if r.iter().all(|r| r.abs() <= CUT_POINT_TOLERANCE_K) {
        return Ok(solved);
    }
    Err(format!(
        "petroleum fractionator {description} did not converge in {CUT_POINT_ITERATIONS} iterations (residuals {r:?} K at molar flows ({flow_labels}) {:?} mol/s)",
        flows(&u)
    ))
}

fn unattained(
    specifications: &[(CutProduct, CurveTarget)],
    targets: &[f64],
    residuals: &[f64],
    flows: &[f64],
    flow_labels: &str,
    kind: &str,
    failure: Option<String>,
) -> String {
    let parts: Vec<String> = specifications
        .iter()
        .zip(targets)
        .zip(residuals)
        .map(|((&(product, measurement), target), r)| {
            format!(
                "{} {target} K (reached {:.4} K)",
                measurement.label(product),
                target + r
            )
        })
        .collect();
    // Neither ending proves the target physically unattainable: the column
    // solve may fail numerically, and a stalled residual is a local minimum.
    let reason = failure.map_or_else(
        || "the residual no longer decreases".to_owned(),
        |e| format!("the column solve fails beyond these flows: {e}"),
    );
    format!(
        "petroleum fractionator {kind} specification could not be met: {} at molar flows ({flow_labels}) {flows:?} mol/s; {reason}",
        parts.join(", ")
    )
}

/// Solves `a x = b` by Gaussian elimination with partial pivoting; `None`
/// for a singular matrix.
fn solve_linear(a: &[Vec<f64>], b: &[f64]) -> Option<Vec<f64>> {
    let n = b.len();
    let mut m: Vec<Vec<f64>> = a
        .iter()
        .zip(b)
        .map(|(row, b)| row.iter().copied().chain([*b]).collect())
        .collect();
    let scale = a
        .iter()
        .flatten()
        .fold(0.0_f64, |s, v| s.max(v.abs()))
        .max(f64::MIN_POSITIVE);
    for col in 0..n {
        let pivot = (col..n).max_by(|&i, &j| m[i][col].abs().total_cmp(&m[j][col].abs()))?;
        // Also refuses NaN pivots.
        if m[pivot][col].abs().is_nan() || m[pivot][col].abs() <= 1e-12 * scale {
            return None;
        }
        m.swap(col, pivot);
        let (top, rest) = m.split_at_mut(col + 1);
        let pivot_row = &top[col];
        for row in rest {
            let factor = row[col] / pivot_row[col];
            for (value, p) in row[col..].iter_mut().zip(&pivot_row[col..]) {
                *value -= factor * p;
            }
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let sum: f64 = (row + 1..n).map(|k| m[row][k] * x[k]).sum();
        x[row] = (m[row][n] - sum) / m[row][row];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn petroleum_light_end_curve_matches_analytical_steps_and_pseudo_tail() {
        let reference: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../validation/columns/petroleum-light-end-v1.json"
        ))
        .unwrap();
        let light = |cas| {
            let data = petroleum_light_end(cas).unwrap();
            Some((
                data.normal_boiling_point_k,
                data.saturated_liquid_molar_density_mol_m3.recip(),
            ))
        };
        // Package order intentionally puts propane before ethane, and the
        // warmer pseudo-component before the cooler one.
        let data = CurveData {
            pseudo: vec![None, Some((400.0, 0.00015)), None, Some((360.0, 0.00015))],
            light: vec![light("74-98-6"), None, light("74-84-0"), None],
        };
        let (curve, excluded) = data.curve(&[0.30, 0.25, 0.20, 0.25]).unwrap().unwrap();
        assert_eq!(excluded, 0.0);
        for point in reference["tbp"].as_array().unwrap() {
            let percent = point[0].as_f64().unwrap();
            let expected = point[1].as_f64().unwrap();
            let actual = curve.temperature_at(percent).unwrap();
            assert!(
                (actual - expected).abs() < 1e-9,
                "{percent} vol%: {actual} vs {expected}"
            );
        }
        for (step, below, above) in [
            ("firstStep", 184.568588, 231.036248),
            ("secondStep", 231.036248, 340.0),
        ] {
            let percent = reference[step].as_f64().unwrap();
            assert_eq!(curve.temperature_at(percent - 1e-7).unwrap(), below);
            assert!((curve.temperature_at(percent + 1e-7).unwrap() - above).abs() < 1e-6);
        }
        let (propane, _) = data.curve(&[1.0, 0.0, 0.0, 0.0]).unwrap().unwrap();
        assert_eq!(propane.temperature_at(100.0).unwrap(), 231.036248);
    }

    #[test]
    fn cut_point_issues_follow_the_basis() {
        let mut issues = Vec::new();
        CutPoint {
            basis: CurveBasis::AstmD86,
            volume_percent: 97.0,
            temperature_k: None,
            estimate_mol_s: Some(-1.0),
        }
        .issues(&mut issues, CutProduct::SideDraw(0));
        let fields: Vec<_> = issues.iter().map(|i| i.field).collect();
        assert_eq!(
            fields,
            [
                "side-product cut-point volume percent",
                "side-product cut-point temperature",
                "side-product cut-point flow estimate"
            ]
        );
        let mut issues = Vec::new();
        CutPoint {
            volume_percent: 97.0,
            temperature_k: Some(500.0),
            ..Default::default()
        }
        .issues(&mut issues, CutProduct::SideDraw(0));
        assert!(issues.is_empty());
    }

    #[test]
    fn linear_solve_pivots_and_detects_singularity() {
        let x = solve_linear(&[vec![0.0, 2.0], vec![1.0, 1.0]], &[4.0, 3.0]).unwrap();
        assert!((x[0] - 1.0).abs() < 1e-15 && (x[1] - 2.0).abs() < 1e-15);
        assert!(solve_linear(&[vec![1.0, 2.0], vec![2.0, 4.0]], &[1.0, 2.0]).is_none());
    }
}
