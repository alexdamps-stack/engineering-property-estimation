//! Rate-based (mass-transfer) packed absorber or stripper (#241).
//!
//! The packed height is divided into equal mixed-flow segments, numbered
//! from the top. Each segment has bulk vapor and bulk liquid at their
//! outlet states, an interface at phase equilibrium and component fluxes
//! from vapor to liquid. Two-film model with effective diffusivities:
//!
//! \[ N_i = c_V k_{V,i} A (y_i - y_{I,i}) + \bar y_i N_t, \qquad
//!    N_i = c_L k_{L,i} A (x_{I,i} - x_i) + \bar x_i N_t, \]
//!
//! for every component but one reference per phase (the most abundant in
//! that phase's feed), with \(N_t = \sum N_i\), film-average fractions
//! \(\bar y = (y + y_I)/2\), \(\bar x = (x + x_I)/2\) and interfacial area
//! \(A = f\,a_w A_c \Delta z\). Energy crosses the films as
//! \(E_V = h_V A (T_V - T_I) + \sum N_i \bar H^V_i\) and
//! \(E_L = h_L A (T_I - T_L) + \sum N_i \bar H^L_i\) with partial molar
//! enthalpies at the interface; \(E_V = E_L\) there. Heat-transfer
//! coefficients follow the Chilton–Colburn analogy \(j_H = j_D\) in both
//! phases, \(h = \bar k\,c\,c_p\,\mathrm{Le}^{2/3}\) with
//! \(\mathrm{Le} = \lambda/(c\,c_p \bar D)\) (Chilton and Colburn, Ind.
//! Eng. Chem. 26 (1934) 1183; Geankoplis, *Transport Processes*, 4th ed.,
//! p. 475). Component and
//! energy balances of each phase close every segment. With very large
//! transfer rates every segment becomes an ideal stage, so the seed is the
//! equilibrium-stage absorber with one stage per segment.
//!
//! The unknowns of all segments are solved simultaneously by Newton's method
//! with a finite-difference Jacobian assembled segment by segment.

use std::cell::OnceCell;

use property_packages::{EquilibriumPhase, PhaseProperties};
use thermo_models::{DiffusivityModel, FULLER_MAX_PRESSURE_PA, RootSelection};
use thermo_types::Phase;

use super::mesh::{self, TEMPERATURE_SCALE};
use super::packing::{MAX_NEGLECTED_TRANSPORT_FRACTION, RateBasedSpec};
use super::packing_data::{
    self as pd, FilmProperties, MassTransferCorrelation, Packing, PressureDropCorrelation,
    RochaBravoFair,
};
use super::sieve_tray::{SieveTrayOperatingPoint, SieveTrayRating};
use super::stages::{Stage, StageCascade, StageFeed};
use crate::MaterialStream;
use crate::numerics::{Block, BlockTridiagonalFactor, DenseFactor, NewtonReuse, dense_pivot_floor};
use crate::units::CalcContext;

const ENTHALPY_SCALE: f64 = 10_000.0;
const MAX_ITERATIONS: usize = 60;
const RESIDUAL_TOLERANCE: f64 = 1e-10;
const MAX_PRESSURE_ITERATIONS: usize = 30;
const PRESSURE_TOLERANCE_PA: f64 = 1e-6;
/// Relative mole-number step of the partial molar enthalpies.
const PARTIAL_MOLAR_STEP: f64 = 1e-6;
const CONTINUATION_START_DECADE: u32 = 4;
const MIN_CONTINUATION_STEP_DECADES: f64 = 1.0 / 64.0;
const MAX_CONTINUATION_RETRIES: usize = 32;

/// Profiles and hydraulics of a solved rate-based packed section, segments
/// from the top (liquid inlet) to the bottom (gas inlet).
#[derive(Debug, Clone, PartialEq)]
pub struct RateBasedProfile {
    /// Packing identity, absent for a tray column.
    pub packing: Option<Packing>,
    pub diameter_m: f64,
    pub segment_height_m: f64,
    pub vapor_temperatures_k: Vec<f64>,
    pub liquid_temperatures_k: Vec<f64>,
    pub interface_temperatures_k: Vec<f64>,
    /// Vapor leaving each segment upward, mol/s.
    pub vapor_flows_mol_s: Vec<f64>,
    /// Liquid leaving each segment downward, mol/s.
    pub liquid_flows_mol_s: Vec<f64>,
    /// Bulk vapor mole fractions, package order.
    pub vapor_mole_fractions: Vec<Vec<f64>>,
    /// Bulk liquid mole fractions, package order.
    pub liquid_mole_fractions: Vec<Vec<f64>>,
    /// Component transfer from vapor to liquid in each segment, mol/s.
    pub fluxes_mol_s: Vec<Vec<f64>>,
    /// Effective (wetted) interfacial area including the area factor, m²/m³.
    pub interfacial_area_m2_m3: Vec<f64>,
    pub flooding_fractions: Vec<f64>,
    pub pressure_drops_pa_m: Vec<f64>,
    /// Volume of liquid per bed volume, when provided by the pressure-drop correlation.
    pub liquid_holdup_fractions: Vec<f64>,
    /// Whether the boundary pressures were used in the segment equations.
    pub pressure_drop_coupled: bool,
    /// Whether hydraulic results use a supplied operating-point rating.
    pub hydraulics_specified: bool,
    /// Estimated absolute pressure at each segment boundary, from the top to
    /// the bottom. The top is anchored at the specified column pressure.
    pub estimated_boundary_pressures_pa: Vec<f64>,
    /// Total bed pressure drop, Pa.
    pub pressure_drop_pa: f64,
    pub max_flooding_fraction: f64,
    /// Target minus the largest segment pressure drop per metre, if specified.
    pub pressure_drop_margin_pa_m: Option<f64>,
    /// Target minus the largest segment flooding fraction, if specified.
    pub flooding_margin: Option<f64>,
    /// Largest fraction of a component neglected in a phase's transport
    /// properties, 0 when none is neglected.
    pub max_neglected_transport_fraction: f64,
    pub iterations: usize,
}

struct BedHydraulics {
    flooding: Vec<f64>,
    drops_pa_m: Vec<f64>,
    liquid_holdup_fractions: Vec<f64>,
}

struct BoundaryFeed {
    component_flows: Vec<f64>,
    enthalpy_rate: f64,
    film_reference: usize,
}

impl BoundaryFeed {
    fn new(feed: &StageFeed, active: &[usize]) -> Self {
        Self {
            component_flows: feed.z.iter().map(|z| z * feed.molar_flow_mol_s).collect(),
            enthalpy_rate: feed.molar_flow_mol_s * feed.molar_enthalpy_j_mol,
            film_reference: *active
                .iter()
                .max_by(|&&a, &&b| feed.z[a].total_cmp(&feed.z[b]))
                .expect("active components"),
        }
    }

    fn inflow(&self) -> (&[f64], f64) {
        (&self.component_flows, self.enthalpy_rate)
    }
}

/// Inputs shared by every segment.
pub(super) struct RateColumn<'a, 'p> {
    pub ctx: &'a CalcContext<'p>,
    pub spec: &'a RateBasedSpec,
    pub pressure: f64,
    pub temperature_range: [f64; 2],
    pub height_m: f64,
    gas: BoundaryFeed,
    liquid: BoundaryFeed,
    pub active: Vec<usize>,
    pub total_flow: f64,
    diffusivity: DiffusivityModel,
    gas_neglected: Vec<usize>,
    liquid_neglected: Vec<usize>,
    boundary_pressures_pa: Vec<f64>,
}

/// Inputs of [`RateColumn::new`].
pub(super) struct RateInputs<'a, 'p> {
    pub ctx: &'a CalcContext<'p>,
    pub spec: &'a RateBasedSpec,
    pub pressure: f64,
    pub temperature_range: [f64; 2],
    pub height_m: f64,
    pub gas: StageFeed,
    pub liquid: StageFeed,
    pub active: Vec<usize>,
    pub total_flow: f64,
}

fn indices(ctx: &CalcContext<'_>, ids: &[String]) -> Result<Vec<usize>, String> {
    let names = ctx.component_ids();
    ids.iter()
        .map(|id| {
            names.iter().position(|n| n == id).ok_or_else(|| {
                format!("rate-based transport basis: {id} is not a package component")
            })
        })
        .collect()
}

impl<'a, 'p> RateColumn<'a, 'p> {
    pub(super) fn new(inputs: RateInputs<'a, 'p>) -> Result<Self, String> {
        let ctx = inputs.ctx;
        let diffusivity = DiffusivityModel::new(&ctx.component_ids())
            .map_err(|e| format!("rate-based diffusivities: {e}"))?;
        Ok(Self {
            gas_neglected: indices(ctx, &inputs.spec.gas_transport_neglected)?,
            liquid_neglected: indices(ctx, &inputs.spec.liquid_transport_neglected)?,
            boundary_pressures_pa: vec![inputs.pressure; usize::from(inputs.spec.segments) + 1],
            diffusivity,
            ctx,
            spec: inputs.spec,
            pressure: inputs.pressure,
            temperature_range: inputs.temperature_range,
            height_m: inputs.height_m,
            gas: BoundaryFeed::new(&inputs.gas, &inputs.active),
            liquid: BoundaryFeed::new(&inputs.liquid, &inputs.active),
            active: inputs.active,
            total_flow: inputs.total_flow,
        })
    }
}

#[derive(Debug, Clone)]
struct Segment {
    v: Vec<f64>,
    l: Vec<f64>,
    t_v: f64,
    t_l: f64,
    t_i: f64,
    x_i: Vec<f64>,
    y_i: Vec<f64>,
    flux: Vec<f64>,
}

impl Segment {
    fn vapor(&self) -> f64 {
        self.v.iter().sum()
    }
    fn liquid(&self) -> f64 {
        self.l.iter().sum()
    }
}

#[derive(Debug, Clone)]
struct Props {
    y: Vec<f64>,
    x: Vec<f64>,
    h_v: f64,
    h_l: f64,
    ln_k: Vec<f64>,
    hbar_v: Vec<f64>,
    hbar_l: Vec<f64>,
    c_v: f64,
    c_l: f64,
    /// k_V,i·A (m³/s) per component; zero for the reference and inactive.
    ka_v: Vec<f64>,
    ka_l: Vec<f64>,
    /// h·A, W/K.
    ha_v: f64,
    ha_l: f64,
    area_m2_m3: f64,
    gas_film: FilmProperties,
    liquid_film: FilmProperties,
    rocha_bravo_fair: Option<RochaBravoFair>,
    sieve_tray: Option<SieveTrayRating>,
    liquid_velocity_m_s: f64,
    surface_tension_n_m: f64,
    neglected: f64,
}

/// Decoded segments, their properties and the scaled residual.
type Evaluation = (Vec<Segment>, Vec<Props>, Vec<f64>);
/// Outlets, profile and warnings of a solved section.
pub(super) type Solved = (Vec<MaterialStream>, RateBasedProfile, Vec<String>);

pub(super) enum RateStart {
    Equilibrium(StageCascade),
    Profile(Vec<f64>),
}

struct Unknowns {
    c: usize,
}

impl Unknowns {
    fn size(&self) -> usize {
        5 * self.c + 1
    }
}

/// One diagonal block per segment, plus the two neighboring block bands.
struct SegmentJacobian {
    lower: Vec<Block>,
    diagonal: Vec<Block>,
    upper: Vec<Block>,
}

impl SegmentJacobian {
    fn new(segments: usize, width: usize) -> Self {
        let band = vec![vec![vec![0.0; width]; width]; segments];
        Self {
            lower: band.clone(),
            diagonal: band.clone(),
            upper: band,
        }
    }

    fn dense(&self) -> Block {
        let n = self.diagonal.len();
        let width = self.diagonal[0].len();
        let mut matrix = vec![vec![0.0; n * width]; n * width];
        for (j, rows) in matrix.chunks_exact_mut(width).enumerate() {
            for (i, row) in rows.iter_mut().enumerate() {
                if j > 0 {
                    row[(j - 1) * width..j * width].copy_from_slice(&self.lower[j][i]);
                }
                row[j * width..(j + 1) * width].copy_from_slice(&self.diagonal[j][i]);
                if j + 1 < n {
                    row[(j + 1) * width..(j + 2) * width].copy_from_slice(&self.upper[j][i]);
                }
            }
        }
        matrix
    }

    fn factor(self) -> SegmentFactor {
        let block = if self.diagonal.len() > 1 {
            // Same pivot floor as the baseline dense solve, without modifying
            // the row or variable scales. Dense pivoting can cross segments.
            let max_entry = [&self.lower, &self.diagonal, &self.upper]
                .into_iter()
                .flatten()
                .flatten()
                .flatten()
                .fold(0.0_f64, |m, v| m.max(v.abs()));
            BlockTridiagonalFactor::new(
                self.lower.clone(),
                self.diagonal.clone(),
                &self.upper,
                Some(dense_pivot_floor(max_entry)),
            )
        } else {
            None
        };
        SegmentFactor {
            jacobian: self,
            block,
            dense: OnceCell::new(),
        }
    }
}

struct SegmentFactor {
    jacobian: SegmentJacobian,
    block: Option<BlockTridiagonalFactor>,
    dense: OnceCell<Option<DenseFactor>>,
}

impl SegmentFactor {
    fn try_step<T>(
        &self,
        rhs: Vec<f64>,
        mut accept: impl FnMut(&[f64]) -> Option<T>,
    ) -> Result<Option<T>, String> {
        if let Some(step) = self.block.as_ref().and_then(|block| block.solve(&rhs))
            && let Some(next) = accept(&step)
        {
            return Ok(Some(next));
        }
        let step = self
            .dense
            .get_or_init(|| DenseFactor::new(self.jacobian.dense()))
            .as_ref()
            .and_then(|dense| dense.solve(rhs))
            .ok_or("rate-based Jacobian is singular")?;
        Ok(accept(&step))
    }
}

fn phase_of(
    ctx: &CalcContext<'_>,
    composition: &[f64],
    t: f64,
    p: f64,
    phase: Phase,
) -> Result<EquilibriumPhase, String> {
    let root = match phase {
        Phase::Liquid => RootSelection::SmallestVolume,
        _ => RootSelection::LargestVolume,
    };
    Ok(EquilibriumPhase {
        phase,
        phase_fraction: 1.0,
        composition: composition.to_vec(),
        state: ctx.homogeneous(composition, t, p, root)?,
    })
}

/// `composition` without the neglected components, renormalised, and the
/// largest neglected fraction.
fn transport_basis(
    composition: &[f64],
    neglected: &[usize],
    phase: &str,
    segment: usize,
    ids: &[&str],
) -> Result<(Vec<f64>, f64), String> {
    let mut basis = composition.to_vec();
    let mut largest: f64 = 0.0;
    for &i in neglected {
        if composition[i] > MAX_NEGLECTED_TRANSPORT_FRACTION {
            return Err(format!(
                "rate-based segment {}: {} is {:.4} of the {phase}, more than the {} allowed for a component neglected in {phase} transport properties",
                segment + 1,
                ids[i],
                composition[i],
                MAX_NEGLECTED_TRANSPORT_FRACTION
            ));
        }
        largest = largest.max(composition[i]);
        basis[i] = 0.0;
    }
    let total: f64 = basis.iter().sum();
    if total <= 0.0 {
        return Err(format!(
            "rate-based segment {}: every {phase} component is neglected in transport properties",
            segment + 1
        ));
    }
    basis.iter_mut().for_each(|v| *v /= total);
    Ok((basis, largest))
}

fn partial_molar_enthalpies(
    ctx: &CalcContext<'_>,
    state: &PhaseProperties,
    composition: &[f64],
    active: &[usize],
    root: RootSelection,
) -> Result<Vec<f64>, String> {
    // Forward difference of total enthalpy starting from one mole, at
    // fixed T/P on the same phase root and caloric reference as the bulk.
    let mut out = vec![0.0; composition.len()];
    for &i in active {
        let mut shifted = composition.to_vec();
        shifted[i] += PARTIAL_MOLAR_STEP;
        let total = 1.0 + PARTIAL_MOLAR_STEP;
        shifted.iter_mut().for_each(|v| *v /= total);
        let h = ctx
            .homogeneous(&shifted, state.temperature_k, state.pressure_pa, root)?
            .enthalpy;
        out[i] = (total * h - state.enthalpy) / PARTIAL_MOLAR_STEP;
    }
    Ok(out)
}

impl RateColumn<'_, '_> {
    fn segments(&self) -> usize {
        usize::from(self.spec.segments)
    }

    fn unknowns(&self) -> Unknowns {
        Unknowns {
            c: self.active.len(),
        }
    }

    fn cross_section_m2(&self) -> f64 {
        let d = self.spec.diameter_m.expect("checked diameter");
        std::f64::consts::PI * d * d / 4.0
    }

    fn decode(&self, block: &[f64]) -> Segment {
        let c = self.active.len();
        let n = self.ctx.component_count();
        let f = self.total_flow;
        let mut v = vec![0.0; n];
        let mut l = vec![0.0; n];
        let mut flux = vec![0.0; n];
        for (k, &i) in self.active.iter().enumerate() {
            v[i] = f * block[k].exp();
            l[i] = f * block[c + k].exp();
            flux[i] = f * block[4 * c + 1 + k];
        }
        Segment {
            v,
            l,
            t_v: block[2 * c] * TEMPERATURE_SCALE,
            t_l: block[2 * c + 1] * TEMPERATURE_SCALE,
            t_i: block[2 * c + 2] * TEMPERATURE_SCALE,
            x_i: mesh::fractions(&block[2 * c + 3..3 * c + 2], &self.active, n),
            y_i: mesh::fractions(&block[3 * c + 2..4 * c + 1], &self.active, n),
            flux,
        }
    }

    fn encode(&self, s: &Segment) -> Vec<f64> {
        let f = self.total_flow;
        let mut out: Vec<f64> = self.active.iter().map(|&i| (s.v[i] / f).ln()).collect();
        out.extend(self.active.iter().map(|&i| (s.l[i] / f).ln()));
        out.extend([s.t_v, s.t_l, s.t_i].map(|t| t / TEMPERATURE_SCALE));
        out.extend(mesh::log_ratios(&s.x_i, &self.active));
        out.extend(mesh::log_ratios(&s.y_i, &self.active));
        out.extend(self.active.iter().map(|&i| s.flux[i] / f));
        out
    }

    fn props(&self, j: usize, s: &Segment, factor: f64) -> Result<Props, String> {
        let ctx = self.ctx;
        let p_v = self.boundary_pressures_pa[j];
        let p_l = self.boundary_pressures_pa[j + 1];
        let p_i = p_v.midpoint(p_l);
        let [lo, hi] = self.temperature_range;
        for (name, t) in [("vapor", s.t_v), ("liquid", s.t_l), ("interface", s.t_i)] {
            if !(lo..=hi).contains(&t) {
                return Err(format!(
                    "rate-based segment {} {name} temperature is outside {lo}..={hi} K",
                    j + 1
                ));
            }
        }
        let (vapor, liquid) = (s.vapor(), s.liquid());
        if !(vapor > 0.0 && liquid > 0.0 && vapor.is_finite() && liquid.is_finite()) {
            return Err(format!(
                "rate-based segment {} has no liquid or vapor flow",
                j + 1
            ));
        }
        let y: Vec<f64> = s.v.iter().map(|v| v / vapor).collect();
        let x: Vec<f64> = s.l.iter().map(|l| l / liquid).collect();
        let bulk_v = ctx.homogeneous(&y, s.t_v, p_v, RootSelection::LargestVolume)?;
        let bulk_l = ctx.homogeneous(&x, s.t_l, p_l, RootSelection::SmallestVolume)?;
        let int_v = ctx.homogeneous(&s.y_i, s.t_i, p_i, RootSelection::LargestVolume)?;
        let int_l = ctx.homogeneous(&s.x_i, s.t_i, p_i, RootSelection::SmallestVolume)?;
        if int_v.molar_volume <= 1.05 * int_l.molar_volume
            || bulk_v.molar_volume <= 1.05 * bulk_l.molar_volume
        {
            return Err(format!(
                "rate-based segment {} lacks distinct liquid and vapor roots",
                j + 1
            ));
        }
        let ln_k = int_l
            .ln_fugacity_coefficients
            .iter()
            .zip(&int_v.ln_fugacity_coefficients)
            .map(|(l, v)| l - v)
            .collect();
        let hbar_v = partial_molar_enthalpies(
            ctx,
            &int_v,
            &s.y_i,
            &self.active,
            RootSelection::LargestVolume,
        )?;
        let hbar_l = partial_molar_enthalpies(
            ctx,
            &int_l,
            &s.x_i,
            &self.active,
            RootSelection::SmallestVolume,
        )?;

        // Transport properties on the stated basis.
        let ids = ctx.component_ids();
        let (gas_basis, gas_dropped) = transport_basis(&y, &self.gas_neglected, "gas", j, &ids)?;
        let (liquid_basis, liquid_dropped) =
            transport_basis(&x, &self.liquid_neglected, "liquid", j, &ids)?;
        let context = |e: String| format!("rate-based segment {}: {e}", j + 1);
        let gas_phase = phase_of(ctx, &gas_basis, s.t_v, p_v, Phase::Vapor).map_err(context)?;
        let liquid_phase =
            phase_of(ctx, &liquid_basis, s.t_l, p_l, Phase::Liquid).map_err(context)?;
        let gas_t = ctx.transport(&gas_phase).map_err(context)?;
        let liquid_t = ctx.transport(&liquid_phase).map_err(context)?;
        let unavailable =
            |what: &str, e: thermo_types::CalculationError| context(format!("{what}: {e}"));
        let mu_v = gas_t
            .viscosity
            .map_err(|e| unavailable("gas viscosity", e))?;
        let lambda_v = gas_t
            .thermal_conductivity
            .map_err(|e| unavailable("gas thermal conductivity", e))?;
        let mu_l = liquid_t
            .viscosity
            .map_err(|e| unavailable("liquid viscosity", e))?;
        let lambda_l = liquid_t
            .thermal_conductivity
            .map_err(|e| unavailable("liquid thermal conductivity", e))?;
        let sigma = liquid_t
            .surface_tension
            .map_err(|e| unavailable("liquid surface tension", e))?;
        let density = ctx
            .package()
            .engineering_liquid_density(&x, s.t_l, p_l)
            .map_err(|e| unavailable("engineering liquid density", e))?;

        let d_v = self
            .diffusivity
            .gas_effective(&y, s.t_v, p_v)
            .map_err(|e| {
                context(format!(
                    "Fuller gas diffusivity at the bulk vapor outlet: {e}"
                ))
            })?;
        let d_l = self
            .diffusivity
            .liquid_in_solvent(self.liquid.film_reference, s.t_l, mu_l)
            .map_err(|e| context(e.to_string()))?;

        // Hydraulic loads.
        let area = self.cross_section_m2();
        let m_v = bulk_v.mass_density * bulk_v.molar_volume;
        let m_l = density.mass_density * density.molar_volume;
        let gas_film = FilmProperties {
            mass_flux_kg_m2_s: vapor * m_v / area,
            density_kg_m3: bulk_v.mass_density,
            viscosity_pa_s: mu_v,
        };
        let liquid_film = FilmProperties {
            mass_flux_kg_m2_s: liquid * m_l / area,
            density_kg_m3: density.mass_density,
            viscosity_pa_s: mu_l,
        };
        let sieve_tray = self
            .spec
            .sieve_tray
            .as_ref()
            .map(|tray| {
                tray.geometry.rate(SieveTrayOperatingPoint {
                    liquid_flow_m3_s: liquid * density.molar_volume,
                    vapor_flow_m3_s: vapor * bulk_v.molar_volume,
                    liquid_density_kg_m3: density.mass_density,
                    vapor_density_kg_m3: bulk_v.mass_density,
                    surface_tension_n_m: sigma,
                    relative_froth_density: tray.relative_froth_density,
                    liquid_residence_s: tray.liquid_residence_s,
                    minimum_vapor_velocity_m_s: tray.minimum_vapor_velocity_m_s,
                    flood_vapor_velocity_m_s: tray.flood_vapor_velocity_m_s,
                })
            })
            .transpose()
            .map_err(context)?;
        let volume_m3 = area * self.height_m / self.segments() as f64;
        let packing = self.spec.packing.data();
        let rocha_bravo_fair = if sieve_tray.is_none()
            && self.spec.correlation == MassTransferCorrelation::RochaBravoFair1996
        {
            Some(
                RochaBravoFair::evaluate(
                    &gas_film,
                    &liquid_film,
                    sigma,
                    self.spec
                        .packing_contact_angle_deg
                        .expect("checked contact angle"),
                )
                .map_err(context)?,
            )
        } else {
            None
        };
        let wetted = if let Some(tray) = sieve_tray {
            tray.interfacial_area_m2 / volume_m3
        } else {
            match self.spec.correlation {
                MassTransferCorrelation::Onda1968 => {
                    let sigma_c = self
                        .spec
                        .critical_surface_tension_n_m
                        .expect("checked critical surface tension");
                    pd::onda_wetted_area(
                        &packing.expect("checked Onda packing"),
                        &liquid_film,
                        sigma,
                        sigma_c,
                    )
                }
                MassTransferCorrelation::OndaWithBilletSchultesArea
                | MassTransferCorrelation::BilletSchultes1999 => {
                    pd::billet_schultes_effective_area(
                        self.spec
                            .packing
                            .billet_schultes_data()
                            .expect("checked Billet–Schultes packing"),
                        &liquid_film,
                        sigma,
                    )
                }
                MassTransferCorrelation::RochaBravoFair1996 => {
                    rocha_bravo_fair
                        .as_ref()
                        .expect("evaluated Rocha–Bravo–Fair films")
                        .area_m2_m3
                }
            }
        };
        let billet_films = (sieve_tray.is_none()
            && self.spec.correlation == MassTransferCorrelation::BilletSchultes1999)
            .then(|| {
                pd::BilletSchultesFilms::pre_loading(self.spec.packing, &gas_film, &liquid_film)
            })
            .transpose()
            .map_err(context)?;
        let gas_coefficient = |diffusivity| {
            if let Some(tray) = sieve_tray {
                tray.vapor_conductance(diffusivity) / tray.interfacial_area_m2
            } else {
                match (&billet_films, &rocha_bravo_fair) {
                    (Some(films), _) => films.vapor_coefficient(diffusivity),
                    (_, Some(films)) => films.gas_coefficient(diffusivity),
                    _ => pd::onda_gas_coefficient(
                        &packing.expect("checked Onda packing"),
                        &gas_film,
                        diffusivity,
                    ),
                }
            }
        };
        let liquid_coefficient = |diffusivity| {
            if let Some(tray) = sieve_tray {
                tray.liquid_conductance(diffusivity) / tray.interfacial_area_m2
            } else {
                match (&billet_films, &rocha_bravo_fair) {
                    (Some(films), _) => films.liquid_coefficient(diffusivity),
                    (_, Some(films)) => films.liquid_coefficient(diffusivity),
                    _ => pd::onda_liquid_coefficient(
                        &packing.expect("checked Onda packing"),
                        &liquid_film,
                        wetted,
                        diffusivity,
                    ),
                }
            }
        };
        let area_m2_m3 = factor * wetted;
        let interface_m2 = area_m2_m3 * area * self.height_m / self.segments() as f64;
        let ref_v = self.gas.film_reference;
        let ref_l = self.liquid.film_reference;
        let n = ids.len();
        let mut ka_v = vec![0.0; n];
        let mut ka_l = vec![0.0; n];
        let (mut dv_mean, mut dl_mean) = (0.0, 0.0);
        let c = self.active.len() as f64;
        for &i in &self.active {
            if i != ref_v {
                ka_v[i] = gas_coefficient(d_v[i]) * interface_m2;
                dv_mean += d_v[i] / (c - 1.0);
            }
            if i != ref_l {
                ka_l[i] = liquid_coefficient(d_l[i]) * interface_m2;
                dl_mean += d_l[i] / (c - 1.0);
            }
        }
        let c_v = 1.0 / bulk_v.molar_volume;
        let c_l = 1.0 / density.molar_volume;
        let k_v = gas_coefficient(dv_mean);
        let k_l = liquid_coefficient(dl_mean);
        let le_v = lambda_v / (c_v * bulk_v.cp * dv_mean);
        let le_l = lambda_l / (c_l * bulk_l.cp * dl_mean);
        let ha_v = k_v * c_v * bulk_v.cp * le_v.powf(2.0 / 3.0) * interface_m2;
        let ha_l = k_l * c_l * bulk_l.cp * le_l.powf(2.0 / 3.0) * interface_m2;
        let values = [ha_v, ha_l, area_m2_m3, gas_film.mass_flux_kg_m2_s];
        if values.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err(context("nonfinite transfer coefficient".into()));
        }
        Ok(Props {
            y,
            x,
            h_v: bulk_v.enthalpy,
            h_l: bulk_l.enthalpy,
            ln_k,
            hbar_v,
            hbar_l,
            c_v,
            c_l,
            ka_v,
            ka_l,
            ha_v,
            ha_l,
            area_m2_m3,
            gas_film,
            liquid_film,
            rocha_bravo_fair,
            sieve_tray,
            liquid_velocity_m_s: liquid * density.molar_volume / area,
            surface_tension_n_m: sigma,
            neglected: gas_dropped.max(liquid_dropped),
        })
    }

    /// Residual block of segment `j` from its own state and its neighbours'.
    fn block(
        &self,
        (l_in, hl_in): (&[f64], f64),
        (s, pr): (&Segment, &Props),
        (v_in, hv_in): (&[f64], f64),
    ) -> Vec<f64> {
        let f = self.total_flow;
        let scale = f * ENTHALPY_SCALE;
        let mut out = Vec::with_capacity(self.unknowns().size());
        for &i in &self.active {
            out.push((v_in[i] - s.v[i] - s.flux[i]) / f);
        }
        for &i in &self.active {
            out.push((l_in[i] - s.l[i] + s.flux[i]) / f);
        }
        let carried_v: f64 = self.active.iter().map(|&i| s.flux[i] * pr.hbar_v[i]).sum();
        let carried_l: f64 = self.active.iter().map(|&i| s.flux[i] * pr.hbar_l[i]).sum();
        let e_v = pr.ha_v * (s.t_v - s.t_i) + carried_v;
        let e_l = pr.ha_l * (s.t_i - s.t_l) + carried_l;
        // Film terms are scaled by their own conductance as well, so very
        // large transfer rates (the equilibrium limit) stay well scaled.
        let scale_v = scale + pr.ha_v * TEMPERATURE_SCALE;
        let scale_l = scale + pr.ha_l * TEMPERATURE_SCALE;
        out.push((hv_in - s.vapor() * pr.h_v - e_v) / scale_v);
        out.push((hl_in - s.liquid() * pr.h_l + e_l) / scale_l);
        out.push((e_v - e_l) / (scale_v + scale_l - scale));
        for &i in &self.active {
            out.push(s.y_i[i].ln() - s.x_i[i].ln() - pr.ln_k[i]);
        }
        let total: f64 = s.flux.iter().sum();
        let ref_v = self.gas.film_reference;
        let ref_l = self.liquid.film_reference;
        for &i in self.active.iter().filter(|&&i| i != ref_v) {
            let mean = 0.5 * (pr.y[i] + s.y_i[i]);
            let conductance = pr.c_v * pr.ka_v[i];
            out.push(
                (s.flux[i] - conductance * (pr.y[i] - s.y_i[i]) - mean * total) / (f + conductance),
            );
        }
        for &i in self.active.iter().filter(|&&i| i != ref_l) {
            let mean = 0.5 * (pr.x[i] + s.x_i[i]);
            let conductance = pr.c_l * pr.ka_l[i];
            out.push(
                (s.flux[i] - conductance * (s.x_i[i] - pr.x[i]) - mean * total) / (f + conductance),
            );
        }
        out
    }

    fn evaluate(&self, values: &[f64], factor: f64) -> Result<Evaluation, String> {
        let size = self.unknowns().size();
        let segments: Vec<Segment> = values.chunks_exact(size).map(|b| self.decode(b)).collect();
        let props = segments
            .iter()
            .enumerate()
            .map(|(j, s)| self.props(j, s, factor))
            .collect::<Result<Vec<_>, _>>()?;
        let residual = self.residual(&segments, &props)?;
        Ok((segments, props, residual))
    }

    fn residual(&self, segments: &[Segment], props: &[Props]) -> Result<Vec<f64>, String> {
        let n = segments.len();
        let mut out = Vec::with_capacity(n * self.unknowns().size());
        for j in 0..n {
            out.extend(self.block_at(j, segments, props, None));
        }
        if out.iter().any(|v| !v.is_finite()) {
            return Err("rate-based column has a nonfinite residual".into());
        }
        Ok(out)
    }

    /// Block `j` with segment `swap.0` replaced by `swap.1`.
    fn block_at(
        &self,
        j: usize,
        segments: &[Segment],
        props: &[Props],
        swap: Option<(usize, &Segment, &Props)>,
    ) -> Vec<f64> {
        let get = |k: usize| match swap {
            Some((m, s, p)) if m == k => (s, p),
            _ => (&segments[k], &props[k]),
        };
        let liquid = if j > 0 {
            let (s, p) = get(j - 1);
            (s.l.as_slice(), s.liquid() * p.h_l)
        } else {
            self.liquid.inflow()
        };
        let vapor = if j + 1 < segments.len() {
            let (s, p) = get(j + 1);
            (s.v.as_slice(), s.vapor() * p.h_v)
        } else {
            self.gas.inflow()
        };
        self.block(liquid, get(j), vapor)
    }

    fn jacobian(
        &self,
        values: &[f64],
        (segments, props, residual): &Evaluation,
        factor: f64,
    ) -> Result<SegmentJacobian, String> {
        let size = self.unknowns().size();
        let n = self.segments();
        let mut jacobian = SegmentJacobian::new(n, size);
        // Eligible by construction: only the two terminal feeds, and fixed
        // boundary pressures during this Newton solve. A wider topology needs
        // a full Jacobian with its extra derivatives and the dense solver.
        let probe = |index: usize| {
            let (j, k) = (index / size, index % size);
            let base = &values[j * size..][..size];
            let mut trial = base.to_vec();
            let h = 1e-6 * base[k].abs().max(1.0);
            let mut evaluate = |delta: f64| {
                trial[k] = base[k] + delta;
                let segment = self.decode(&trial);
                self.props(j, &segment, factor).map(|p| (segment, p))
            };
            let (delta, (s, p)) = match evaluate(h) {
                Ok(v) => (h, v),
                Err(_) => (
                    -h,
                    evaluate(-h).map_err(|e| format!("rate-based Jacobian: {e}"))?,
                ),
            };
            Ok((delta, s, p))
        };
        let consume = |index: usize, result: Result<_, String>| {
            let (delta, s, p) = match result {
                Ok(probe) => probe,
                Err(error) => return std::ops::ControlFlow::Break(error),
            };
            let (j, k) = (index / size, index % size);
            for row_segment in j.saturating_sub(1)..(j + 2).min(n) {
                let shifted = self.block_at(row_segment, segments, props, Some((j, &s, &p)));
                let block = match row_segment.cmp(&j) {
                    std::cmp::Ordering::Less => &mut jacobian.upper[row_segment],
                    std::cmp::Ordering::Equal => &mut jacobian.diagonal[row_segment],
                    std::cmp::Ordering::Greater => &mut jacobian.lower[row_segment],
                };
                let start = row_segment * size;
                for ((row, value), base_value) in block
                    .iter_mut()
                    .zip(shifted)
                    .zip(&residual[start..start + size])
                {
                    row[k] = (value - base_value) / delta;
                }
            }
            std::ops::ControlFlow::Continue(())
        };
        match thermo_types::parallel::ordered(n * size, probe, consume) {
            std::ops::ControlFlow::Continue(()) => Ok(jacobian),
            std::ops::ControlFlow::Break(error) => Err(error),
        }
    }

    fn solve_at(&self, mut values: Vec<f64>, factor: f64) -> Result<(Vec<f64>, usize), String> {
        let mut current = self.evaluate(&values, factor)?;
        let mut reuse = NewtonReuse::new();
        for iteration in 0..=MAX_ITERATIONS {
            let error = norm(&current.2);
            if error <= RESIDUAL_TOLERANCE {
                return Ok((values, iteration));
            }
            if iteration == MAX_ITERATIONS {
                break;
            }
            thermo_types::performance::Work::ColumnNewtonIteration.record();
            let search = |factorization: &SegmentFactor, target, trials| {
                let rhs = current.2.iter().map(|v| -v).collect();
                let mut trial = values.clone();
                factorization.try_step(rhs, |step| {
                    for backtrack in 0..trials {
                        let scale = 0.5_f64.powi(backtrack);
                        for ((t, v), d) in trial.iter_mut().zip(&values).zip(step) {
                            *t = v + scale * d;
                        }
                        if let Ok(next) = self.evaluate(&trial, factor)
                            && norm(&next.2) < target
                        {
                            return Some((trial.clone(), next));
                        }
                    }
                    None
                })
            };
            let (trial, next) = reuse.try_step(
                |factorization| search(factorization, 0.5 * error, 1).ok().flatten(),
                || {
                    thermo_types::performance::Work::ColumnJacobianBuild.record();
                    let factorization = self.jacobian(&values, &current, factor)?.factor();
                    let next = search(&factorization, error, 30)?.ok_or_else(|| {
                        format!("rate-based line search stalled (scaled residual {error:.3e})")
                    })?;
                    Ok::<_, String>((factorization, next))
                },
            )?;
            reuse.update(error, norm(&next.2));
            values = trial;
            current = next;
        }
        Err(format!(
            "rate-based column did not converge in {MAX_ITERATIONS} iterations (scaled residual {:.3e})",
            norm(&current.2)
        ))
    }

    /// Initial segments from an equilibrium cascade with one stage per segment.
    fn seed(&self, cascade: &StageCascade) -> Vec<f64> {
        let n = cascade.len();
        let mut out = Vec::new();
        for (j, stage) in cascade.stages.iter().enumerate() {
            let v: Vec<f64> = stage.y.iter().map(|y| y * stage.vapor_mol_s).collect();
            let l: Vec<f64> = stage.x.iter().map(|x| x * stage.liquid_mol_s).collect();
            let v_in: Vec<f64> = if j + 1 < n {
                let below = &cascade.stages[j + 1];
                below.y.iter().map(|y| y * below.vapor_mol_s).collect()
            } else {
                self.gas.component_flows.clone()
            };
            let flux = v_in.iter().zip(&v).map(|(a, b)| a - b).collect();
            out.extend(self.encode(&Segment {
                v,
                l,
                t_v: stage.temperature_k,
                t_l: stage.temperature_k,
                t_i: stage.temperature_k,
                x_i: stage.x.clone(),
                y_i: stage.y.clone(),
                flux,
            }));
        }
        out
    }

    fn uses_robbins_drop(&self) -> bool {
        self.spec.sieve_tray.is_none()
            && self.spec.pressure_drop_correlation == PressureDropCorrelation::Robbins1991
    }

    fn uses_kister_gill(&self) -> bool {
        self.spec.sieve_tray.is_none()
            && self.spec.flooding_correlation == pd::FloodingCorrelation::KisterGill
    }

    fn check_pressure_applicability(&self, pressures: &[f64]) -> Result<(), String> {
        let hydraulic_method = match (self.uses_robbins_drop(), self.uses_kister_gill()) {
            (true, true) => Some("Robbins pressure drop and Kister–Gill flood capacity"),
            (true, false) => Some("Robbins pressure drop"),
            (false, true) => Some("Kister–Gill flood capacity (using Robbins)"),
            (false, false) => None,
        };
        for (j, bounds) in pressures.windows(2).enumerate() {
            let vapor = bounds[0];
            if vapor > FULLER_MAX_PRESSURE_PA {
                return Err(format!(
                    "rate-based segment {}: bulk vapor outlet pressure {vapor} Pa exceeds the Fuller gas diffusivity ceiling of 20 bar absolute",
                    j + 1,
                ));
            }
            let midpoint = vapor.midpoint(bounds[1]);
            if let Some(method) = hydraulic_method
                && midpoint > pd::ROBBINS_MAX_PRESSURE_PA
            {
                return Err(format!(
                    "rate-based segment {}: {method} not suitable above 3 bar absolute (hydraulic midpoint pressure {midpoint} Pa)",
                    j + 1,
                ));
            }
        }
        Ok(())
    }

    /// Keep predictive pressure updates inside the method domains while
    /// iterating. The profile increases from top to bottom, so the last
    /// segment has the highest vapor outlet and hydraulic midpoint pressures.
    fn bound_pressure_update(&self, pressures: &mut [f64]) {
        let (bottom, vapor_outlets) = pressures.split_last_mut().expect("bed boundary");
        if self.uses_robbins_drop() || self.uses_kister_gill() {
            let limit = pd::ROBBINS_MAX_PRESSURE_PA;
            for pressure in &mut *vapor_outlets {
                *pressure = pressure.min(limit);
            }
            let last_vapor = vapor_outlets.last().expect("last segment vapor outlet");
            *bottom = bottom.min(limit + (limit - last_vapor));
        } else {
            for pressure in vapor_outlets {
                *pressure = pressure.min(FULLER_MAX_PRESSURE_PA);
            }
        }
    }

    pub(super) fn solve(
        mut self,
        start: RateStart,
        gas_inlet_pressure_pa: f64,
    ) -> Result<(Vec<f64>, Solved), String> {
        let vendor_drop = self.spec.sieve_tray.is_none()
            && self.spec.pressure_drop_correlation == PressureDropCorrelation::VendorRating;
        if vendor_drop && self.spec.couple_pressure_drop {
            let drop = self
                .spec
                .specified_hydraulics
                .and_then(|r| r.pressure_drop_pa)
                .expect("specified pressure drop checked");
            let n = self.segments();
            for (j, pressure) in self.boundary_pressures_pa.iter_mut().enumerate() {
                *pressure = self.pressure + drop * (j as f64 / n as f64);
            }
        }
        self.check_pressure_applicability(&self.boundary_pressures_pa)?;
        if vendor_drop && self.spec.couple_pressure_drop {
            let bottom = *self.boundary_pressures_pa.last().expect("bed boundary");
            check_gas_inlet_pressure(bottom, gas_inlet_pressure_pa)?;
        }
        if self.uses_kister_gill() {
            pd::flood_pressure_drop_pa_m(
                &self
                    .spec
                    .packing
                    .data()
                    .expect("checked Kister–Gill packing"),
            )
            .map_err(|e| format!("rate-based hydraulics: {e}"))?;
        }
        let target = self.spec.interfacial_area_factor;
        let (mut values, mut iterations) = match start {
            RateStart::Profile(values) => self.solve_at(values, target)?,
            RateStart::Equilibrium(seed) => {
                let initial = self.seed(&seed);
                match self.solve_at(initial.clone(), target) {
                    Ok(solved) => solved,
                    Err(direct) => continue_area_factor(initial, target, |values, factor| {
                        self.solve_at(values, factor)
                    })
                    .map_err(|error| format!("{error}; direct solve: {direct}"))?,
                }
            }
        };
        let mut pressure_updates = 0;
        loop {
            let (segments, props, _) = self.evaluate(&values, target)?;
            let hydraulics = self.hydraulics(&props)?;
            if vendor_drop && self.spec.couple_pressure_drop {
                let result = self.finish(
                    &segments,
                    &props,
                    hydraulics,
                    self.boundary_pressures_pa.clone(),
                    iterations,
                )?;
                return Ok((values, result));
            }
            let mut pressures = Vec::with_capacity(segments.len() + 1);
            pressures.push(self.pressure);
            let dz = self.height_m / segments.len() as f64;
            let mut cumulative_drop = 0.0;
            for drop_per_m in &hydraulics.drops_pa_m {
                cumulative_drop += drop_per_m * dz;
                pressures.push(self.pressure + cumulative_drop);
            }
            if !self.spec.couple_pressure_drop {
                let result = self.finish(&segments, &props, hydraulics, pressures, iterations)?;
                return Ok((values, result));
            }
            let bottom = *pressures.last().expect("bed boundary");
            let applicability = self.check_pressure_applicability(&pressures);
            if applicability.is_err() {
                self.bound_pressure_update(&mut pressures);
            }
            let change = pressures
                .iter()
                .zip(&self.boundary_pressures_pa)
                .map(|(next, current)| (next - current).abs())
                .fold(0.0, f64::max);
            if change <= PRESSURE_TOLERANCE_PA {
                applicability?;
                check_gas_inlet_pressure(bottom, gas_inlet_pressure_pa)?;
                let result = self.finish(
                    &segments,
                    &props,
                    hydraulics,
                    self.boundary_pressures_pa.clone(),
                    iterations,
                )?;
                return Ok((values, result));
            }
            if pressure_updates == MAX_PRESSURE_ITERATIONS {
                return Err(format!(
                    "rate-based pressure profile did not converge in {MAX_PRESSURE_ITERATIONS} updates (maximum pressure change {change:.3e} Pa)"
                ));
            }
            self.boundary_pressures_pa = pressures;
            pressure_updates += 1;
            let (next, used) = self
                .solve_at(values, target)
                .map_err(|e| format!("rate-based pressure update {pressure_updates}: {e}"))?;
            values = next;
            iterations += used;
        }
    }

    fn hydraulics(&self, props: &[Props]) -> Result<BedHydraulics, String> {
        let packing = self.spec.packing.data();
        let mut flooding = Vec::with_capacity(props.len());
        let mut drops = Vec::with_capacity(props.len());
        let mut liquid_holdup_fractions = Vec::new();
        for (j, pr) in props.iter().enumerate() {
            let annotate = |error| format!("rate-based segment {}: {error}", j + 1);
            if let Some(tray) = pr.sieve_tray {
                let spec = self.spec.sieve_tray.as_ref().expect("tray rating");
                let froth_height = tray.clear_liquid_height_m / spec.relative_froth_density;
                if froth_height >= spec.spacing_m {
                    return Err(annotate(
                        "sieve-tray froth height reaches the tray spacing".into(),
                    ));
                }
                flooding.push(tray.flood_fraction);
                drops.push(tray.pressure_drop_pa / spec.spacing_m);
                liquid_holdup_fractions.push(
                    tray.clear_liquid_height_m * spec.geometry.bubbling_area_m2
                        / (self.cross_section_m2() * spec.spacing_m),
                );
                continue;
            }
            let stichlmair = if self.spec.flooding_correlation
                == pd::FloodingCorrelation::Stichlmair1989
                || self.spec.pressure_drop_correlation == PressureDropCorrelation::Stichlmair1989
            {
                Some(
                    pd::StichlmairBed::new(self.spec.packing, pr.gas_film, &pr.liquid_film)
                        .map_err(annotate)?,
                )
            } else {
                None
            };
            let p = self.boundary_pressures_pa[j].midpoint(self.boundary_pressures_pa[j + 1]);
            let fraction = match self.spec.flooding_correlation {
                pd::FloodingCorrelation::KisterGill => pd::flooding_fraction(
                    &packing.expect("checked Kister–Gill packing"),
                    &pr.gas_film,
                    &pr.liquid_film,
                    p,
                )
                .map_err(|e| annotate(format!("Kister–Gill flood capacity: {e}")))?,
                pd::FloodingCorrelation::Stichlmair1989 => stichlmair
                    .as_ref()
                    .expect("Stichlmair bed initialized")
                    .flooding_fraction()
                    .map_err(annotate)?,
                pd::FloodingCorrelation::RochaBravoFair1993 => {
                    pr.rocha_bravo_fair
                        .as_ref()
                        .expect("evaluated Rocha–Bravo–Fair hydraulics")
                        .flood_fraction
                }
                pd::FloodingCorrelation::VendorRating => {
                    let rating = self
                        .spec
                        .specified_hydraulics
                        .expect("flood rating checked");
                    let gas_flow = pr.gas_film.mass_flux_kg_m2_s * self.cross_section_m2();
                    gas_flow
                        / rating
                            .flood_gas_flow_kg_s
                            .expect("checked gas flow at flooding")
                }
            };
            if !(fraction.is_finite() && fraction < 1.0) {
                return Err(format!(
                    "rate-based segment {}: flooding exceeded (fraction of flood {fraction:.3})",
                    j + 1
                ));
            }
            let (drop_per_m, liquid_holdup) = match self.spec.pressure_drop_correlation {
                PressureDropCorrelation::Robbins1991 => (
                    pd::robbins_pressure_drop_pa_m(
                        &packing.expect("checked Robbins packing"),
                        &pr.gas_film,
                        &pr.liquid_film,
                        p,
                    )
                    .map_err(|e| annotate(format!("Robbins pressure drop: {e}")))?,
                    None,
                ),
                PressureDropCorrelation::BilletSchultes1999 => {
                    let diameter = self.spec.diameter_m.expect("diameter checked");
                    let (drop, holdup) = match self.spec.packing.billet_schultes_data() {
                        Some(data) => pd::billet_schultes_irrigated_hydraulics(
                            data,
                            &pr.gas_film,
                            &pr.liquid_film,
                            diameter,
                        ),
                        None => pd::billet_schultes_mellapak_drop(
                            &pr.gas_film,
                            &pr.liquid_film,
                            diameter,
                        ),
                    }
                    .map_err(annotate)?;
                    (drop, Some(holdup))
                }
                PressureDropCorrelation::Stichlmair1989 => stichlmair
                    .as_ref()
                    .expect("Stichlmair bed initialized")
                    .irrigated_hydraulics()
                    .map(|(drop, holdup)| (drop, Some(holdup)))
                    .map_err(annotate)?,
                PressureDropCorrelation::RochaBravoFair1993 => {
                    let state = pr
                        .rocha_bravo_fair
                        .as_ref()
                        .expect("evaluated Rocha–Bravo–Fair hydraulics");
                    (state.pressure_drop_pa_m, Some(state.holdup))
                }
                PressureDropCorrelation::VendorRating => (
                    self.spec
                        .specified_hydraulics
                        .expect("specified pressure drop rating checked")
                        .pressure_drop_pa
                        .expect("specified pressure drop checked")
                        / self.height_m,
                    pr.rocha_bravo_fair.as_ref().map(|state| state.holdup),
                ),
            };
            if self.spec.pressure_drop_correlation == PressureDropCorrelation::BilletSchultes1999
                && fraction > 0.70
            {
                return Err(format!(
                    "rate-based segment {}: Billet–Schultes pressure-drop implementation uses its pre-loading holdup equation and is limited here to 70% of the selected flood criterion (calculated {fraction:.3})",
                    j + 1
                ));
            }
            if matches!(
                self.spec.correlation,
                MassTransferCorrelation::OndaWithBilletSchultesArea
                    | MassTransferCorrelation::BilletSchultes1999
            ) && fraction > 0.70
            {
                return Err(format!(
                    "rate-based segment {}: experimental Billet-Schultes area uses the pre-loading equation and is limited to 70% of the selected flood criterion (calculated {fraction:.3})",
                    j + 1
                ));
            }
            let load = pr.liquid_velocity_m_s * 3600.0;
            let (minimum, wetting_basis) = match packing {
                Some(data) => (
                    pd::minimum_wetting_rate_m_h(
                        &data,
                        self.spec.wetting_surface,
                        pr.surface_tension_n_m,
                    ),
                    self.spec.wetting_surface.name(),
                ),
                // Sulzer structured packings brochure, Mellapak sheet metal.
                None => (0.2, "Sulzer's approximate Mellapak minimum"),
            };
            if load < minimum {
                return Err(format!(
                    "rate-based segment {}: liquid load {load:.2} m³/(m² h) is below the minimum wetting rate {minimum:.2} m³/(m² h) for {} ({})",
                    j + 1,
                    self.spec.packing.name(),
                    wetting_basis,
                ));
            }
            flooding.push(fraction);
            if !drop_per_m.is_finite() {
                return Err(format!(
                    "rate-based segment {}: nonfinite pressure drop per metre",
                    j + 1
                ));
            }
            drops.push(drop_per_m);
            liquid_holdup_fractions.extend(liquid_holdup);
        }
        Ok(BedHydraulics {
            flooding,
            drops_pa_m: drops,
            liquid_holdup_fractions,
        })
    }

    fn finish(
        &self,
        segments: &[Segment],
        props: &[Props],
        hydraulics: BedHydraulics,
        boundary_pressures: Vec<f64>,
        iterations: usize,
    ) -> Result<Solved, String> {
        let ctx = self.ctx;
        let n = segments.len();
        let dz = self.height_m / n as f64;
        // The interface of every segment must be a stable vapor–liquid split.
        let interfaces = StageCascade {
            stages: segments
                .iter()
                .enumerate()
                .map(|(j, s)| {
                    Stage::equilibrium(
                        s.t_i,
                        self.boundary_pressures_pa[j].midpoint(self.boundary_pressures_pa[j + 1]),
                        s.liquid(),
                        s.vapor(),
                        s.x_i.clone(),
                        s.y_i.clone(),
                    )
                })
                .collect(),
            feeds: Vec::new(),
        };
        let mut warnings = mesh::check_liquid_liquid(ctx, &interfaces)?;
        if self.spec.sieve_tray.is_some() {
            warnings.push("Experimental sieve trays use specified froth density, residence time and velocity limits.".into());
        } else {
            match self.spec.correlation {
            MassTransferCorrelation::Onda1968 => {}
            MassTransferCorrelation::OndaWithBilletSchultesArea => warnings.push(
                "Experimental mass transfer uses Billet-Schultes pre-loading area with Onda films"
                    .into(),
            ),
            MassTransferCorrelation::BilletSchultes1999 => warnings.push(
                "Experimental mass transfer uses Billet-Schultes pre-loading films and area".into(),
            ),
            MassTransferCorrelation::RochaBravoFair1996 => warnings.push(
                "Experimental Mellapak 250Y film velocities and effective area use Rocha–Bravo–Fair.".into(),
            ),
        }
        }
        mesh::verify_phases(ctx, &interfaces).map_err(|e| format!("rate-based interface: {e}"))?;
        let hydraulics_specified = self.spec.sieve_tray.is_some()
            || self.spec.pressure_drop_correlation == PressureDropCorrelation::VendorRating
            || self.spec.flooding_correlation == pd::FloodingCorrelation::VendorRating;
        if hydraulics_specified && self.spec.sieve_tray.is_none() {
            warnings.push(
                "rate-based hydraulics include at least one specified vendor or measured rating for this operating point".into(),
            );
        }
        if self.spec.sieve_tray.is_none()
            && self.spec.pressure_drop_correlation == PressureDropCorrelation::BilletSchultes1999
        {
            warnings.push("Billet-Schultes pressure drop uses pre-loading holdup (up to 70% of the selected flood capacity)".into());
            if self.spec.packing == Packing::Mellapak250Y {
                warnings.push("Experimental Mellapak 250Y pressure drop and reported holdup use the Billet–Schultes Table 2b geometry (void fraction 0.970). Film velocities still use Rocha–Bravo–Fair holdup and geometry.".into());
            }
        }
        let top = &segments[0];
        let bottom = &segments[n - 1];
        let gas_out = Stage::equilibrium(
            top.t_v,
            self.pressure,
            top.liquid(),
            top.vapor(),
            props[0].x.clone(),
            props[0].y.clone(),
        );
        let liquid_out = Stage::equilibrium(
            bottom.t_l,
            self.boundary_pressures_pa[n],
            bottom.liquid(),
            bottom.vapor(),
            props[n - 1].x.clone(),
            props[n - 1].y.clone(),
        );
        let outlets = vec![
            mesh::product(ctx, &gas_out, top.vapor(), Phase::Vapor)?,
            mesh::product(ctx, &liquid_out, bottom.liquid(), Phase::Liquid)?,
        ];
        let neglected = props.iter().map(|p| p.neglected).fold(0.0, f64::max);
        if !self.spec.gas_transport_neglected.is_empty()
            || !self.spec.liquid_transport_neglected.is_empty()
        {
            warnings.push(format!(
                "rate-based transport properties neglect trace components (gas: {:?}, liquid: {:?}; largest neglected fraction {neglected:.2e})",
                self.spec.gas_transport_neglected, self.spec.liquid_transport_neglected
            ));
        }
        let pressure_drop_pa = if self.spec.sieve_tray.is_none()
            && self.spec.pressure_drop_correlation == PressureDropCorrelation::VendorRating
        {
            self.spec
                .specified_hydraulics
                .and_then(|rating| rating.pressure_drop_pa)
                .expect("specified drop checked")
        } else {
            hydraulics.drops_pa_m.iter().sum::<f64>() * dz
        };
        let (flood_segment, max_flooding_fraction) = hydraulic_peak(&hydraulics.flooding);
        let (drop_segment, max_drop) = hydraulic_peak(&hydraulics.drops_pa_m);
        let pressure_drop_margin_pa_m = self
            .spec
            .max_pressure_drop_pa_m
            .map(|target| target - max_drop);
        let flooding_margin = self
            .spec
            .max_flooding_fraction
            .map(|target| target - max_flooding_fraction);
        if let Some(margin) = pressure_drop_margin_pa_m.filter(|margin| *margin < 0.0) {
            warnings.push(format!(
                "rate-based segment {drop_segment}: pressure drop exceeds the rating target by {:.1} Pa/m",
                -margin
            ));
        }
        if let Some(margin) = flooding_margin.filter(|margin| *margin < 0.0) {
            warnings.push(format!(
                "rate-based segment {flood_segment}: flood fraction exceeds the rating target by {:.2} percentage points",
                -100.0 * margin
            ));
        }
        let profile = RateBasedProfile {
            packing: self.spec.sieve_tray.is_none().then_some(self.spec.packing),
            diameter_m: self.spec.diameter_m.expect("checked diameter"),
            segment_height_m: dz,
            vapor_temperatures_k: segments.iter().map(|s| s.t_v).collect(),
            liquid_temperatures_k: segments.iter().map(|s| s.t_l).collect(),
            interface_temperatures_k: segments.iter().map(|s| s.t_i).collect(),
            vapor_flows_mol_s: segments.iter().map(Segment::vapor).collect(),
            liquid_flows_mol_s: segments.iter().map(Segment::liquid).collect(),
            vapor_mole_fractions: props.iter().map(|p| p.y.clone()).collect(),
            liquid_mole_fractions: props.iter().map(|p| p.x.clone()).collect(),
            fluxes_mol_s: segments.iter().map(|s| s.flux.clone()).collect(),
            interfacial_area_m2_m3: props.iter().map(|p| p.area_m2_m3).collect(),
            flooding_fractions: hydraulics.flooding,
            pressure_drops_pa_m: hydraulics.drops_pa_m,
            liquid_holdup_fractions: hydraulics.liquid_holdup_fractions,
            pressure_drop_coupled: self.spec.couple_pressure_drop,
            hydraulics_specified,
            estimated_boundary_pressures_pa: boundary_pressures,
            pressure_drop_pa,
            max_flooding_fraction,
            pressure_drop_margin_pa_m,
            flooding_margin,
            max_neglected_transport_fraction: neglected,
            iterations,
        };
        Ok((outlets, profile, warnings))
    }
}

/// Start near equilibrium, then reduce the multiplier by a decade at a
/// time. Subdivide a failed step without discarding the last converged state.
fn continue_area_factor(
    initial: Vec<f64>,
    target: f64,
    mut solve: impl FnMut(Vec<f64>, f64) -> Result<(Vec<f64>, usize), String>,
) -> Result<(Vec<f64>, usize), String> {
    let mut accepted = f64::from(CONTINUATION_START_DECADE);
    let (mut values, mut iterations) = solve(initial, target * 10_f64.powf(accepted))
        .map_err(|error| format!("rate-based continuation seed: {error}"))?;
    let mut retries = 0;
    for waypoint in (0..CONTINUATION_START_DECADE).rev().map(f64::from) {
        let mut trial = waypoint;
        while accepted > waypoint {
            let factor = target * 10_f64.powf(trial);
            match solve(values.clone(), factor) {
                Ok((next, used)) => {
                    accepted = trial;
                    values = next;
                    iterations += used;
                    trial = waypoint;
                }
                Err(error) => {
                    let smaller_step = 0.5 * (accepted - trial);
                    if retries == MAX_CONTINUATION_RETRIES
                        || smaller_step < MIN_CONTINUATION_STEP_DECADES
                    {
                        return Err(format!(
                            "rate-based continuation stalled at area factor {factor:.6e}: {error}"
                        ));
                    }
                    retries += 1;
                    trial = accepted - smaller_step;
                }
            }
        }
    }
    Ok((values, iterations))
}

fn check_gas_inlet_pressure(bottom: f64, gas_inlet: f64) -> Result<(), String> {
    if bottom > gas_inlet + PRESSURE_TOLERANCE_PA {
        return Err(format!(
            "rate-based bed bottom pressure {bottom:.2} Pa exceeds the gas inlet pressure {gas_inlet:.2} Pa"
        ));
    }
    Ok(())
}

fn norm(values: &[f64]) -> f64 {
    values.iter().map(|x| x.abs()).fold(0.0, f64::max)
}

/// One-based peak segment, choosing the first segment on a tie.
fn hydraulic_peak(values: &[f64]) -> (usize, f64) {
    values.iter().enumerate().fold(
        (1, 0.0),
        |peak, (j, &v)| {
            if v > peak.1 { (j + 1, v) } else { peak }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_recovers_from_failed_decade_steps_and_reaches_target() {
        let target = 2.0;
        let mut rejected = 0;
        let (values, iterations) = continue_area_factor(vec![4.0], target, |values, factor| {
            let trial = (factor / target).log10();
            if values[0] - trial > 0.75 {
                rejected += 1;
                return Err("step too large".to_owned());
            }
            Ok((vec![trial], 1))
        })
        .unwrap();
        assert_eq!(values, vec![0.0]);
        assert_eq!(rejected, 4);
        assert_eq!(iterations, 9);
    }

    #[test]
    fn continuation_reports_persistent_failure() {
        let mut attempts = 0;
        let error = continue_area_factor(vec![], 1.0, |values, _| {
            attempts += 1;
            if attempts == 1 {
                return Ok((values, 0));
            }
            Err("invalid trial state".to_owned())
        })
        .unwrap_err();
        assert_eq!(attempts, 8);
        assert!(error.contains("continuation stalled at area factor"));
        assert!(error.contains("invalid trial state"));
    }

    #[test]
    fn dense_step_can_pivot_across_segments() {
        for pivot in [0.0, 1e-16] {
            let mut jacobian = SegmentJacobian::new(2, 1);
            jacobian.diagonal[0][0][0] = pivot;
            jacobian.diagonal[1][0][0] = 2.0;
            jacobian.upper[0][0][0] = 1.0;
            jacobian.lower[1][0][0] = 1.0;
            let mut attempts = 0;
            let step = jacobian
                .factor()
                .try_step(vec![1.0, 5.0], |step| {
                    attempts += 1;
                    Some(step.to_vec())
                })
                .unwrap()
                .unwrap();
            assert_eq!(attempts, 1);
            assert!((step[0] - 3.0).abs() < 1e-14);
            assert!((step[1] - 1.0).abs() < 1e-14);
        }
    }

    #[test]
    fn rejected_block_step_retries_the_dense_step() {
        let mut jacobian = SegmentJacobian::new(2, 1);
        jacobian.diagonal[0][0][0] = 4.0;
        jacobian.diagonal[1][0][0] = 5.0;
        jacobian.upper[0][0][0] = 1.0;
        jacobian.lower[1][0][0] = 2.0;
        let mut attempts = 0;
        let step = jacobian
            .factor()
            .try_step(vec![6.0, 12.0], |step| {
                attempts += 1;
                (attempts == 2).then(|| step.to_vec())
            })
            .unwrap()
            .unwrap();
        assert_eq!(step, vec![1.0, 2.0]);
    }
}
