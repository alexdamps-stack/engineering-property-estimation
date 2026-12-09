//! Adiabatic countercurrent equilibrium absorber or stripper (#187).

use thermo_types::Phase;

use super::ColumnInternals;
use super::mesh::{self, TEMPERATURE_SCALE};
use super::packing::{PackedCalculation, PackedSectionBasis, PackedSectionSpec};
use super::rate_based::{RateBasedProfile, RateColumn, RateInputs, RateStart};
use super::stages::{
    ColumnEnds, PlacedPackedSection, Stage, StageCascade, StageFeed, StageProperties,
};
use crate::MaterialStream;
use crate::unit::{Sign, SpecIssue, check_optional};
use crate::units::{CalcContext, UnitOutput};

/// Countercurrent contacting with liquid entering the top stage and gas
/// entering the bottom stage.
#[derive(Debug, Clone, PartialEq)]
pub struct AbsorberSpec {
    /// Column pressure in Pa, or bed top pressure with coupled or specified
    /// rate-based hydraulics.
    pub pressure_pa: Option<f64>,
    /// Ideal trays or a packed bed sized by HETP.
    pub internals: ColumnInternals,
    /// Equilibrium stages (default), rate-based segments over a packed
    /// height, or experimental rate-based sieve trays.
    pub calculation: PackedCalculation,
}

impl Default for AbsorberSpec {
    fn default() -> Self {
        Self {
            pressure_pa: None,
            internals: ColumnInternals::Trays(5),
            calculation: PackedCalculation::Equilibrium,
        }
    }
}

impl AbsorberSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        check_optional(
            &mut issues,
            "column pressure",
            self.pressure_pa,
            Sign::Positive,
        );
        match &self.calculation {
            PackedCalculation::Equilibrium => issues.extend(self.internals.issues()),
            PackedCalculation::RateBased(rate) => {
                if rate.sieve_tray.is_none() {
                    check_optional(
                        &mut issues,
                        "packed height",
                        self.rate_based_height(),
                        Sign::Positive,
                    );
                }
                issues.extend(rate.issues());
            }
        }
        issues
    }

    /// Packed height of the rate-based mode: the height basis of packed
    /// internals, `None` for trays or a stage basis.
    fn rate_based_height(&self) -> Option<f64> {
        match self.internals {
            ColumnInternals::Packed(PackedSectionSpec {
                basis: PackedSectionBasis::PackedHeight { height_m, .. },
                ..
            }) => height_m,
            _ => None,
        }
    }
}

/// Temperature profile of a solved adiabatic absorber or stripper.
#[derive(Debug, Clone, PartialEq)]
pub struct AbsorberResult {
    /// Equilibrium-stage temperatures, from the liquid inlet to the gas inlet.
    pub stage_temperatures_k: Vec<f64>,
    /// Specified or derived packed height, m.
    pub packed_height_m: Option<f64>,
    /// Accepted Newton iterations.
    pub iterations: usize,
    /// Segment profiles and hydraulics of the rate-based mode (#241); the
    /// stage temperatures above are then the bulk liquid temperatures of the
    /// segments.
    pub rate_based: Option<RateBasedProfile>,
}

struct Absorber<'a, 'p> {
    ctx: &'a CalcContext<'p>,
    pressure: f64,
    temperature_range: [f64; 2],
    stage_count: usize,
    gas: StageFeed,
    liquid: StageFeed,
    active: Vec<usize>,
    total_flow: f64,
    blend_temperature_k: f64,
}

fn logistic(value: f64) -> f64 {
    if value >= 0.0 {
        1.0 / (1.0 + (-value).exp())
    } else {
        let ratio = value.exp();
        ratio / (1.0 + ratio)
    }
}

impl Absorber<'_, '_> {
    fn decode(&self, values: &[f64]) -> StageCascade {
        let n = self.stage_count;
        let ratios = self.active.len() - 1;
        let expand = |v| mesh::fractions(v, &self.active, self.ctx.component_count());
        let gas_out = self.total_flow * logistic(values[0]);
        // Every internal cut has L_j - V_(j+1) = L_feed - V_out.
        // The positive free term preserves both internal flows and the net.
        let offset = self.liquid.molar_flow_mol_s - gas_out;
        let pairs: Vec<_> = values[1..n]
            .iter()
            .map(|value| {
                let free = self.total_flow * value.exp();
                (free + offset.max(0.0), free + (-offset).max(0.0))
            })
            .collect();
        let mut stages = Vec::with_capacity(n);
        for (j, vars) in values[n..].chunks_exact(1 + 2 * ratios).enumerate() {
            let liquid = pairs
                .get(j)
                .map_or(self.total_flow - gas_out, |pair| pair.0);
            let vapor = if j == 0 { gas_out } else { pairs[j - 1].1 };
            stages.push(Stage::equilibrium(
                vars[0] * TEMPERATURE_SCALE,
                self.pressure,
                liquid,
                vapor,
                expand(&vars[1..=ratios]),
                expand(&vars[ratios + 1..]),
            ));
        }
        StageCascade {
            stages,
            feeds: vec![self.liquid.clone(), self.gas.clone()],
        }
    }

    fn solve(&self, initial: Vec<f64>) -> Result<(Vec<f64>, usize), String> {
        let n = self.stage_count;
        let width = 2 * self.active.len();
        let rows = mesh::stage_ranges(0, std::iter::repeat_n(width, n));
        let states = mesh::stage_ranges(n, std::iter::repeat_n(width - 1, n));
        let mut pattern = mesh::Pattern::new(initial.len(), width);
        // Gas outlet flow sets the offset of every cut. Each remaining
        // flow variable sets the countercurrent pair on one cut only.
        pattern.add(0..1, 0..n * width);
        for (j, cols) in states.into_iter().enumerate() {
            pattern.add(cols, mesh::stage_stencil(&rows, j));
            if j > 0 {
                pattern.add(j..j + 1, rows[j - 1].start..rows[j].end);
            }
        }
        mesh::solve(
            self.ctx.iterative_tolerance(mesh::RESIDUAL_TOLERANCE),
            initial,
            pattern,
            |values,
             baseline: mesh::ProbeBaseline<
                '_,
                (StageCascade, Vec<StageProperties>),
                mesh::CompositionBlocks,
            >| {
                let cascade = self.decode(values);
                let properties = mesh::properties(
                    self.ctx,
                    &cascade,
                    ColumnEnds::NONE,
                    self.temperature_range,
                    baseline.map(
                        |((cascade, properties), composition)| mesh::PropertyBaseline {
                            cascade,
                            properties,
                            composition,
                        },
                    ),
                )?;
                Ok((cascade, properties))
            },
            |(cascade, _)| {
                let properties = mesh::composition_blocks(self.ctx, cascade);
                let m = self.active.len() - 1;
                let columns = (0..cascade.len()).map(|j| {
                    let x = cascade.len() + j * (1 + 2 * m) + 1;
                    [x, x + m]
                });
                let equilibrium = mesh::equilibrium_blocks(
                    cascade,
                    &properties,
                    &self.active,
                    ColumnEnds::NONE,
                    0,
                    columns,
                );
                (!equilibrium.is_empty()).then_some(mesh::CompositionJacobian {
                    properties,
                    equilibrium,
                })
            },
            |(cascade, properties), scale| {
                mesh::residuals(
                    cascade,
                    properties,
                    ColumnEnds::NONE,
                    &self.active,
                    self.total_flow,
                    scale,
                )
            },
        )
    }

    fn initial(&self) -> Result<Vec<f64>, String> {
        self.initial_at(None)
    }

    /// Initial cascade from the feed blend: flashed at the total incoming
    /// enthalpy, or (`Some(t)`, used only to seed the rate-based mode when
    /// the PH flash fails) at temperature `t`. The latter is a starting
    /// point only; the equilibrium-stage equations are solved from it.
    fn initial_at(&self, temperature_k: Option<f64>) -> Result<Vec<f64>, String> {
        // Flash a blend of both feeds at the total incoming enthalpy.
        // It is the exact one-stage solution and seeds each contact stage.
        let l = self.liquid.molar_flow_mol_s / self.total_flow;
        let v = self.gas.molar_flow_mol_s / self.total_flow;
        let z: Vec<_> = self
            .liquid
            .z
            .iter()
            .zip(&self.gas.z)
            .map(|(x, y)| l * x + v * y)
            .collect();
        let h = l * self.liquid.molar_enthalpy_j_mol + v * self.gas.molar_enthalpy_j_mol;
        let seed = match temperature_k {
            None => self
                .ctx
                .ph_from(&z, self.pressure, h, self.blend_temperature_k),
            Some(t) => self.ctx.tp(&z, t, self.pressure),
        }
        .map_err(|e| format!("absorber feed-blend PH initialization: {e}"))?;
        let [gas, liquid] = seed.phases.as_slice() else {
            return Err("absorber feed-blend PH initialization requires two phases".into());
        };
        if gas.phase != Phase::Vapor
            || liquid.phase != Phase::Liquid
            || gas.phase_fraction <= 0.0
            || liquid.phase_fraction <= 0.0
        {
            return Err("absorber feed-blend PH initialization requires positive liquid and vapor fractions".into());
        }
        let mut initial = vec![(gas.phase_fraction / liquid.phase_fraction).ln()];
        // When the contacts have equal compositions initially, the two
        // inlet flows give the scale for the free part of each cut.
        initial.resize(self.stage_count, l.min(v).ln());
        let mut stage = vec![seed.temperature_k / TEMPERATURE_SCALE];
        stage.extend(mesh::log_ratios(&liquid.composition, &self.active));
        stage.extend(mesh::log_ratios(&gas.composition, &self.active));
        for _ in 0..self.stage_count {
            initial.extend(&stage);
        }
        Ok(initial)
    }
}

fn inlet(
    stream: &MaterialStream,
    stage: usize,
    count: usize,
    pressure: f64,
    required: Phase,
    port: &str,
) -> Result<StageFeed, String> {
    let state = stream
        .state
        .as_ref()
        .ok_or_else(|| format!("absorber {port} needs a flowing feed"))?;
    if !stream.molar_flow_mol_s.is_finite() || stream.molar_flow_mol_s <= 0.0 {
        return Err(format!("absorber {port} needs a positive finite flow"));
    }
    if state.pressure_pa < pressure {
        return Err(format!("absorber pressure exceeds {port} pressure"));
    }
    if !matches!(state.phases.as_slice(), [phase] if phase.phase == required) {
        return Err(format!(
            "absorber {port} requires a single {required:?} phase at its inlet state"
        ));
    }
    StageFeed::from_stream(stage, stream, count)
}

pub(super) fn calculate(
    spec: &AbsorberSpec,
    inputs: &[MaterialStream],
    ctx: &CalcContext<'_>,
) -> Result<(UnitOutput, AbsorberResult), String> {
    if let Some(issue) = spec.issues().first() {
        return Err(format!("absorber {} {}", issue.field, issue.problem));
    }
    let (stage_count, bed) = match &spec.calculation {
        PackedCalculation::Equilibrium => spec.internals.resolve()?,
        PackedCalculation::RateBased(rate) => (usize::from(rate.segments), None),
    };
    let pressure = spec.pressure_pa.expect("checked absorber pressure");
    // The column's thermodynamic domain is the package's: stage temperatures
    // stay inside its bubble/dew interval, and the stage equations and checks
    // use only its PH, homogeneous-phase, TP and VLLE operations, which reject
    // states outside their own domains.
    let temperature_range = mesh::temperature_range(ctx)?;
    let c = ctx.component_count();
    let gas = inlet(
        &inputs[0],
        stage_count,
        c,
        pressure,
        Phase::Vapor,
        "gas inlet",
    )?;
    let liquid = inlet(&inputs[1], 1, c, pressure, Phase::Liquid, "liquid inlet")?;
    let active: Vec<f64> = gas.z.iter().zip(&liquid.z).map(|(y, x)| y + x).collect();
    let active = mesh::active_components(&active)?;
    let total_flow = gas.molar_flow_mol_s + liquid.molar_flow_mol_s;
    if !total_flow.is_finite() {
        return Err("absorber total feed flow is not finite".into());
    }
    let blend_temperature_k = inputs[..2]
        .iter()
        .filter_map(|s| {
            s.state
                .as_ref()
                .map(|st| s.molar_flow_mol_s * st.temperature_k)
        })
        .sum::<f64>()
        / total_flow;
    let column = Absorber {
        ctx,
        pressure,
        temperature_range,
        stage_count,
        gas,
        liquid,
        active,
        total_flow,
        blend_temperature_k,
    };
    if let PackedCalculation::RateBased(rate) = &spec.calculation {
        let gas_inlet_pressure_pa = inputs[0]
            .state
            .as_ref()
            .expect("checked gas inlet")
            .pressure_pa;
        return rate_based(spec, rate, column, gas_inlet_pressure_pa);
    }
    let accept = |solved: Vec<f64>, iterations| {
        let result = finish_equilibrium(&column, bed, &solved, iterations)?;
        Ok((solved, result))
    };
    super::solve_with_warm_start(
        ctx,
        &column.active,
        |start| {
            let (solved, iterations) = column.solve(start)?;
            accept(solved, iterations)
        },
        || {
            let (solved, iterations) = column.solve(column.initial()?)?;
            accept(solved, iterations)
        },
    )
}

fn finish_equilibrium(
    column: &Absorber<'_, '_>,
    bed: Option<super::packing::PackedStages>,
    solved: &[f64],
    iterations: usize,
) -> Result<(UnitOutput, AbsorberResult), String> {
    let ctx = column.ctx;
    let cascade = column.decode(solved);
    let warnings = mesh::check_liquid_liquid(ctx, &cascade)?;
    mesh::verify_phases(ctx, &cascade)?;
    ColumnEnds::NONE.check(&cascade)?;
    if let Some(packed) = bed {
        PlacedPackedSection {
            top_stage: 1,
            packed,
        }
        .check(&cascade, ColumnEnds::NONE)?;
    }
    let top = &cascade.stages[0];
    let bottom = &cascade.stages[column.stage_count - 1];
    let outlets = vec![
        mesh::product(ctx, top, top.vapor_mol_s, Phase::Vapor)?,
        mesh::product(ctx, bottom, bottom.liquid_mol_s, Phase::Liquid)?,
    ];
    Ok((
        UnitOutput::new(outlets, 0.0, warnings),
        AbsorberResult {
            stage_temperatures_k: cascade
                .stages
                .iter()
                .map(|stage| stage.temperature_k)
                .collect(),
            packed_height_m: bed.map(|packed| packed.packed_height_m),
            iterations,
            rate_based: None,
        },
    ))
}

/// Rate-based mode: the equilibrium cascade with one stage per segment
/// seeds the segment equations.
fn rate_based(
    spec: &AbsorberSpec,
    rate: &super::packing::RateBasedSpec,
    column: Absorber<'_, '_>,
    gas_inlet_pressure_pa: f64,
) -> Result<(UnitOutput, AbsorberResult), String> {
    let solve = |start: Option<f64>| {
        column
            .initial_at(start)
            .and_then(|initial| column.solve(initial))
    };
    let height_m = match &rate.sieve_tray {
        Some(tray) => tray.spacing_m * f64::from(rate.segments),
        None => spec.rate_based_height().expect("checked packed height"),
    };
    let solve_rate = |start| {
        RateColumn::new(RateInputs {
            ctx: column.ctx,
            spec: rate,
            pressure: column.pressure,
            temperature_range: column.temperature_range,
            height_m,
            gas: column.gas.clone(),
            liquid: column.liquid.clone(),
            active: column.active.clone(),
            total_flow: column.total_flow,
        })?
        .solve(start, gas_inlet_pressure_pa)
    };
    let (outlets, profile, warnings) = super::solve_with_warm_start(
        column.ctx,
        &column.active,
        |variables| solve_rate(RateStart::Profile(variables)),
        || {
            let (solved, _) = solve(None)
                .or_else(|_| solve(Some(column.blend_temperature_k)))
                .map_err(|e| format!("rate-based seed (one equilibrium stage per segment): {e}"))?;
            solve_rate(RateStart::Equilibrium(column.decode(&solved)))
        },
    )?;
    Ok((
        UnitOutput::new(outlets, 0.0, warnings),
        AbsorberResult {
            stage_temperatures_k: profile.liquid_temperatures_k.clone(),
            packed_height_m: rate.sieve_tray.is_none().then_some(height_m),
            iterations: profile.iterations,
            rate_based: Some(profile),
        },
    ))
}

#[cfg(test)]
mod published_boundary {
    use super::*;
    use property_packages::CubicPackage;
    use thermo_data::ComponentDatabase;
    use thermo_models::{CubicModel, CubicVariant};
    use thermo_types::{ComponentId, Composition, CompositionBasis, NormalizationPolicy};

    // Chowdhury, Ishikawa & Hirata (1980), Tables 2 and 3, Example 5.
    // The paper treats air as one component. The nitrogen-only run gives
    // a sensitivity to the carrier composition without fitting to the outlet.
    #[test]
    fn chowdhury_example_five_with_prescribed_vapor_feed() {
        compare_chowdhury_example_five(0.21);
        compare_chowdhury_example_five(0.0);
    }

    fn compare_chowdhury_example_five(oxygen_fraction_of_air: f64) {
        let ids =
            ["methanol", "water", "nitrogen", "oxygen"].map(|id| ComponentId::new(id).unwrap());
        let basis = Composition::new(
            CompositionBasis::Mole,
            ids.map(|id| (id, 0.25)).to_vec(),
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        let model = CubicModel::new(
            &ComponentDatabase::embedded().unwrap(),
            &basis,
            CubicVariant::PengRobinson,
            vec![vec![0.0; 4]; 4],
            "zero interactions for Chowdhury Example 5 comparison",
        )
        .unwrap();
        let pkg = CubicPackage::new(model, Default::default());
        let ctx = CalcContext::new(&pkg, None);
        let p = 101_325.0;
        let n_gas = 96.3 / 3600.0;
        let n_liquid = 67.41 / 3600.0;
        let gas_temperature_k = 25.0 + 273.15;
        let gas_composition = [
            3.42,
            2.88,
            90.0 * (1.0 - oxygen_fraction_of_air),
            90.0 * oxygen_fraction_of_air,
        ]
        .map(|n| n / 96.3)
        .to_vec();
        let tp = ctx.tp(&gas_composition, gas_temperature_k, p).unwrap();
        let flashed_vapor = tp
            .phases
            .iter()
            .find(|phase| phase.phase == Phase::Vapor)
            .unwrap();
        println!(
            "Carrier O2 fraction {oxygen_fraction_of_air:.2}, TP feed vapor fraction {:.9}",
            flashed_vapor.phase_fraction
        );
        // Check the normal unit boundary first. This PR calculation predicts
        // condensation, whereas the source model specifies the entire gas
        // inlet as vapor. Preserve that specified phase for the column-only
        // diagnostic, with the PR enthalpy evaluated on the vapor root.
        let tp_gas = MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: n_gas,
            state: Some(tp),
        };
        let feed = Stage::equilibrium(gas_temperature_k, p, 0.0, n_gas, vec![], gas_composition);
        let gas = mesh::product(&ctx, &feed, n_gas, Phase::Vapor).unwrap();
        let liquid = MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: n_liquid,
            state: Some(ctx.tp(&[0.0, 1.0, 0.0, 0.0], 20.0 + 273.15, p).unwrap()),
        };
        let spec = AbsorberSpec {
            pressure_pa: Some(p),
            internals: ColumnInternals::Trays(8),
            calculation: PackedCalculation::Equilibrium,
        };
        let diagnostic = calculate(&spec, &[tp_gas, liquid.clone()], &ctx).unwrap_err();
        assert!(diagnostic.contains("gas inlet requires a single Vapor phase"));
        let feeds = [gas, liquid];
        let (output, cold) = calculate(&spec, &feeds, &ctx).unwrap();
        if oxygen_fraction_of_air == 0.21 {
            use super::super::ColumnWarmStart;
            use crate::units::UnitWarmStart;
            use std::sync::OnceLock;

            let saved = OnceLock::new();
            calculate(&spec, &feeds, &ctx.with_warm_start(None, &saved)).unwrap();
            let start = saved.get().unwrap();
            let profile = start.downcast_ref::<ColumnWarmStart>().unwrap();
            let (_, warm) = calculate(
                &spec,
                &feeds,
                &ctx.with_warm_start(Some(start), &OnceLock::new()),
            )
            .unwrap();
            assert_eq!(warm.stage_temperatures_k, cold.stage_temperatures_k);
            assert!(warm.iterations < cold.iterations);

            // Start close enough for the exploratory tolerance, but outside
            // the configured residual tolerance on the first stage.
            let mut variables = profile.variables.clone();
            variables[0] += 1e-10;
            let nearby: UnitWarmStart = Box::new(ColumnWarmStart {
                active: profile.active.clone(),
                variables,
            });
            let relaxed_start = OnceLock::new();
            let (_, relaxed) = calculate(
                &spec,
                &feeds,
                &ctx.with_tolerance_floor(1e-6)
                    .with_warm_start(Some(&nearby), &relaxed_start),
            )
            .unwrap();
            assert_eq!(relaxed.iterations, 0);
            let (_, verified) = calculate(
                &spec,
                &feeds,
                &ctx.with_warm_start(relaxed_start.get(), &OnceLock::new()),
            )
            .unwrap();
            assert!(verified.iterations > 0);
            assert!(verified.iterations < cold.iterations);

            let mut unusable = ColumnWarmStart {
                active: profile.active.clone(),
                variables: profile.variables.clone(),
            };
            // The profile matches the layout, but its temperatures are
            // outside the package domain. Newton must retry the cold start.
            let (stages, _) = spec.internals.resolve().unwrap();
            unusable.variables[stages] = -1.0;
            let unusable: UnitWarmStart = Box::new(unusable);
            let (_, fallback) = calculate(
                &spec,
                &feeds,
                &ctx.with_warm_start(Some(&unusable), &OnceLock::new()),
            )
            .unwrap();
            assert_eq!(fallback, cold);

            let incompatible: UnitWarmStart = Box::new(ColumnWarmStart {
                active: vec![0, 1, 2],
                variables: Vec::new(),
            });
            let (_, restarted) = calculate(
                &spec,
                &feeds,
                &ctx.with_warm_start(Some(&incompatible), &OnceLock::new()),
            )
            .unwrap();
            assert_eq!(restarted, cold);
        }
        let [overhead, bottoms] = output.outlets.as_slice() else {
            panic!("expected two products");
        };
        let mass_residual = output
            .outlets
            .iter()
            .map(MaterialStream::mass_flow_kg_s)
            .sum::<f64>()
            - feeds
                .iter()
                .map(MaterialStream::mass_flow_kg_s)
                .sum::<f64>();
        let energy_residual = output
            .outlets
            .iter()
            .map(MaterialStream::enthalpy_flow_w)
            .sum::<f64>()
            - feeds
                .iter()
                .map(MaterialStream::enthalpy_flow_w)
                .sum::<f64>()
            - output.duty_w;
        let balance_scale = feeds
            .iter()
            .map(MaterialStream::thermal_scale_w)
            .sum::<f64>();
        let mut max_component_residual: f64 = 0.0;
        let inlet_flows = feeds
            .each_ref()
            .map(|stream| stream.component_flows_mol_s(4));
        let gas_flows = overhead.component_flows_mol_s(4);
        let liquid_flows = bottoms.component_flows_mol_s(4);
        for i in 0..4 {
            let residual = gas_flows[i] + liquid_flows[i] - inlet_flows[0][i] - inlet_flows[1][i];
            max_component_residual = max_component_residual.max(residual.abs());
        }
        assert!(max_component_residual <= 1e-9 * (n_gas + n_liquid));
        assert!(
            mass_residual.abs()
                <= 1e-9
                    * feeds
                        .iter()
                        .map(MaterialStream::mass_flow_kg_s)
                        .sum::<f64>()
        );
        assert!(energy_residual.abs() <= 1e-9 * balance_scale);
        println!(
            "Rust residuals (out - in), mass {mass_residual:+.3e} kg/s, max component {max_component_residual:.3e} mol/s, energy {energy_residual:+.3e} W"
        );
        for (port, outlet) in [("overhead", overhead), ("bottoms", bottoms)] {
            let state = outlet.state.as_ref().unwrap();
            println!(
                "{port}: {:.6} mol/h, {:.8} kg/h, {:.6} °C, wet mole fractions {:?}",
                outlet.molar_flow_mol_s * 3600.0,
                outlet.mass_flow_kg_s() * 3600.0,
                state.temperature_k - 273.15,
                state.mole_fractions,
            );
        }
        let recovery = 100.0 * (1.0 - gas_flows[0] / inlet_flows[0][0]);
        println!("Methanol removal by component flow: {recovery:.6}%");
    }
}
