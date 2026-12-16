//! Jensen HP-FG compression and free-water knockout benchmark (issue #286).
//!
//! Run from the repository root with
//! `cargo run --locked -p property-packages --example jensen_hp_fg`.
//!
//! Source: [Jensen thesis, Appendix B / Paper 2](https://backend.orbit.dtu.dk/ws/files/419487564/Ebbe_Haugen_Jensen_PhD_Thesis_for_Print.pdf),
//! also [the published article](https://doi.org/10.1016/j.ijggc.2025.104309)
//! ([DTU full text](https://backend.orbit.dtu.dk/ws/portalfiles/portal/387877438/1-s2.0-S1750583625000076-main.pdf)).
//! Fig. 1 and §2.3.1 (thesis PDF page 115, one-based) define the two
//! compressors, intercooler, aftercooler and drums. The benchmark ends at
//! the second drum gas outlet. Tables A.1/A.2 (PDF page 127) provide the
//! HP-FG targets and the following wet process stream basis.
//!
//! | Published quantity | Feed | Drum 1 gas | Drum 2 gas |
//! |---|---:|---:|---:|
//! | kg/h | 50623 | 50344 | 50117 |
//! | °C | 30.0 | 40.0 | 40.0 |
//! | bara | 1.5 | 4.9 | 17.0 |
//! | CO₂, mol % | 97.08 | 98.37 | 99.44 |
//! | H₂O, mol ppmv | 28693 | 15757 | 5034 |
//! | N₂, mol ppmv | 486 | 492 | 498 |
//! | O₂, mol ppmv | 29 | 30 | 30 |
//! | CO, mol ppmv | 10 | 10 | 10 |
//! | H₂S, mol ppmv | 1 | 1 | 1 |
//! | MEA, mol ppmv | 1 | 0 | 0 |
//! | NH₃, mol ppmv | 5 | 5 | 4 |
//!
//! Table A.2 marks Ar, H₂, CH₄ and COS absent. CO₂ by wet-feed difference
//! is 970775 ppmv before lumping 7 ppmv of H₂S, MEA and NH₃ into CO₂.
//! Water and the other noncondensables stay in the model. The inlet is the
//! published gas stream, with no upstream knockout.
//!
//! Table 3 (PDF page 117) gives centrifugal stages at 78% polytropic efficiency. Each
//! shell-and-tube cooler loses 0.5 bar (§2.4) and has a 10 K approach and
//! 0.3 kW/(m² K) U (Table 4), with 30/45 °C supply/return cooling water
//! (§2.3.4). The process side uses the specified 40 °C outlets. Discharges
//! are inferred as 5.4 and 17.5 bara from the rounded drum pressures and
//! cooler losses. The resulting ratios 3.60 and 3.57 are consistent with
//! the equal-ratio design at the reported pressure precision. The benchmark
//! computes fluid shaft work, with no separate drive loss specified in the
//! paper. Table A.1 reports 3186 kW in the HP-FG compression category.
//!
//! The paper uses ProMax 6.0.23032 PR with the ProMax binary database (§2.2).
//! The native baseline uses PR-BM with explicitly zero interactions as an
//! untuned engineering approximation. A trace-lumping run reduces the same
//! wet feed to CO₂/H₂O at fixed total mass. A separate sensitivity uses the
//! published CO₂/H₂O k = −0.141498 from Table S1 of the
//! [RSC supplementary material](https://www.rsc.org/suppdata/c9/se/c9se00647h/c9se00647h1.pdf#page=7)
//! as a constant in PR-BM. That source compares aqueous CO₂ solubility at
//! 1 bar, so borrowing its k is a sensitivity only. An IF97 pure-water
//! saturation pressure divided by total pressure gives an ideal gas humidity
//! diagnostic without dissolved gas or vapor fugacity corrections.
//!
//! The 128-step PR-BM baseline gave 3187.782 kW total (1599.538 +
//! 1588.244 kW), +1.782 kW (+0.056%) versus Table A.1. The drums gave
//! 50307.951 and 50114.209 kg/h (−36.049 and −2.791 kg/h) and 13973.966
//! and 4720.458 ppmv H₂O (−1783.034 and −313.542 ppmv, or −11.32% and
//! −6.23%). The coolers rejected 1737.581 and 1879.390 kW. The measured
//! numerical residuals were +1.64e−11 kg/h and +3.41e−4 kW overall. The
//! largest drum component and log-fugacity residuals were 2.14e−13 mol/s
//! and 1.35e−12. Doubling the step count changed total work by 0.00027 kW.
//!
//! Lumping the remaining noncondensables into CO₂ changed work by 0.73 kW,
//! gas flow by at most 0.11 kg/h and humidity by at most 0.22 ppmv. The
//! independently borrowed water interaction shifted humidity by +137 and
//! +179 ppmv. IF97's ideal-water diagnostic gave 15070 and 4344 ppmv. The
//! outlet humidity is more sensitive to the water equilibrium treatment than
//! to trace composition or compression integration. The published figures
//! are simulator values, and the ProMax binary matrix is unavailable in the
//! paper. The cooler outlet temperatures are prescribed on the process side.
//!
//! The EOS-CG comparison uses the native freshwater Henry standards
//! from Sander (2023), doi:10.5194/acp-23-10901-2023, and an IF97 Region 1
//! water Poynting correction to the saturation fugacity. These use ideal
//! liquid mixing and hold the solute Henry standards independent of pressure.
//! The full compression and knockout calculation gives 3192.264 kW,
//! 50344.521 and 50120.539 kg/h, and 15754.835 and 5213.732 ppmv H₂O.
//! Gas enthalpy uses EOS-CG offsets, and liquid enthalpy uses the temperature
//! derivatives of its fugacity standards on the same ideal-gas datum.

use property_packages::{CubicPackage, EosCgKnockoutPackage, FlowsheetPackage};
use thermo_data::ComponentDatabase;
use thermo_models::if97::If97Water;
use thermo_models::{CubicModel, CubicVariant, RootSelection};
use thermo_types::{
    CalculationError, ComponentId, Composition, CompositionBasis, NormalizationPolicy, Phase,
    Pressure, Temperature,
};

#[path = "jensen_hp_fg/aqueous.rs"]
mod aqueous;
use aqueous::AqueousKnockout;

const COMPONENTS: [&str; 5] = [
    "carbon-dioxide",
    "water",
    "nitrogen",
    "oxygen",
    "carbon-monoxide",
];
const FEED_PPM: [f64; 5] = [970_782.0, 28_693.0, 486.0, 29.0, 10.0];
const FEED_KG_H: f64 = 50_623.0;
const FEED_K: f64 = 303.15;
const FEED_PA: f64 = 150_000.0;
const COOL_K: f64 = 313.15;
const DRUM_PA: [f64; 2] = [490_000.0, 1_700_000.0];
const COOLER_DP_PA: f64 = 50_000.0;
const ETA_POLY: f64 = 0.78;
const TARGET_KW: f64 = 3186.0;
const TARGET_KG_H: [f64; 2] = [50_344.0, 50_117.0];
const TARGET_PPM: [f64; 2] = [15_757.0, 5034.0];

type RunResult<T> = Result<T, Box<dyn std::error::Error>>;

struct GasState {
    temperature_k: f64,
    pressure_pa: f64,
    molar_volume: f64,
    enthalpy: f64,
    cp: f64,
    dh_dp_t: f64,
}

fn cubic_gas(model: &CubicModel, t: f64, p: f64) -> Result<GasState, CalculationError> {
    let state = model.evaluate(
        Temperature::new(t)?,
        Pressure::new(p)?,
        RootSelection::LargestVolume,
    )?;
    Ok(GasState {
        temperature_k: t,
        pressure_pa: p,
        molar_volume: state.molar_volume,
        enthalpy: state.enthalpy,
        cp: state.cp,
        dh_dp_t: state.molar_volume + t * state.dp_dt / state.dp_dv,
    })
}

/// Adiabatic polytropic compression with RK4 over uniform log-pressure steps.
/// dh = v dp / ηp and (∂h/∂p)T = v − T(∂v/∂T)p. Accumulate work by quadrature
/// to compare against the separate endpoint enthalpy rise.
fn compress(
    gas: impl Fn(f64, f64) -> Result<GasState, CalculationError>,
    inlet: &GasState,
    discharge_pa: f64,
    steps: usize,
) -> Result<(GasState, f64), CalculationError> {
    let slope = |t: f64, p: f64| {
        let state = gas(t, p)?;
        let dh_dlnp = p * state.molar_volume / ETA_POLY;
        Ok::<_, CalculationError>(((dh_dlnp - p * state.dh_dp_t) / state.cp, dh_dlnp))
    };
    let interval = (discharge_pa / inlet.pressure_pa).ln() / steps as f64;
    let mut t = inlet.temperature_k;
    let mut work = 0.0;
    for i in 0..steps {
        let p = |offset: f64| inlet.pressure_pa * (interval * (i as f64 + offset)).exp();
        let (a, wa) = slope(t, p(0.0))?;
        let (b, wb) = slope(t + 0.5 * interval * a, p(0.5))?;
        let (c, wc) = slope(t + 0.5 * interval * b, p(0.5))?;
        let (d, wd) = slope(t + interval * c, p(1.0))?;
        t += interval * (a + 2.0 * (b + c) + d) / 6.0;
        work += interval * (wa + 2.0 * (wb + wc) + wd) / 6.0;
    }
    Ok((gas(t, discharge_pa)?, work))
}

#[derive(Debug)]
struct Stage {
    discharge_c: f64,
    work_kw: f64,
    work_residual_kw: f64,
    cooling_kw: f64,
    gas_kg_h: f64,
    water_ppmv: f64,
    drain_kg_h: f64,
    drain_co2_kg_h: f64,
    mass_residual_kg_h: f64,
    component_residual_mol_s: f64,
    fugacity_residual: f64,
}

struct Split {
    vapor_fraction: f64,
    vapor: Vec<f64>,
    liquid: Vec<f64>,
    vapor_enthalpy: f64,
    liquid_enthalpy: f64,
    fugacity_residual: f64,
}

enum Properties {
    Cubic(CubicPackage),
    Aqueous(AqueousKnockout),
    Knockout(EosCgKnockoutPackage),
}

enum Method {
    Cubic(f64),
    AqueousScreen,
    Knockout,
}

impl Properties {
    fn gas(&self, fractions: &[f64], t: f64, p: f64) -> Result<GasState, CalculationError> {
        match self {
            Self::Cubic(package) => cubic_gas(&package.model().with_fractions(fractions)?, t, p),
            Self::Aqueous(aqueous) => aqueous.gas(fractions, t, p),
            Self::Knockout(package) => {
                let gas = |t| package.homogeneous(fractions, t, p, RootSelection::LargestVolume);
                let state = gas(t)?;
                let dt = 0.01;
                let dv_dt = (-3.0 * state.molar_volume + 4.0 * gas(t + dt)?.molar_volume
                    - gas(t + 2.0 * dt)?.molar_volume)
                    / (2.0 * dt);
                Ok(GasState {
                    temperature_k: t,
                    pressure_pa: p,
                    molar_volume: state.molar_volume,
                    enthalpy: state.enthalpy,
                    cp: state.cp,
                    dh_dp_t: state.molar_volume - t * dv_dt,
                })
            }
        }
    }

    fn split(&self, fractions: &[f64], t: f64, p: f64) -> RunResult<Split> {
        let package: &dyn FlowsheetPackage = match self {
            Self::Cubic(package) => package,
            Self::Aqueous(aqueous) => return aqueous.split(fractions, t, p),
            Self::Knockout(package) => package,
        };
        let flash = package.tp(fractions, t, p)?;
        let [vapor, liquid] = flash.phases.as_slice() else {
            return Err(format!("expected two knockout phases at {p} Pa").into());
        };
        if vapor.phase != Phase::Vapor
            || liquid.phase != Phase::Liquid
            || liquid.composition[1] < 0.5
        {
            return Err(format!("expected vapor and water-rich liquid at {p} Pa").into());
        }
        Ok(Split {
            vapor_fraction: vapor.phase_fraction,
            vapor: vapor.composition.clone(),
            liquid: liquid.composition.clone(),
            vapor_enthalpy: vapor.state.enthalpy,
            liquid_enthalpy: liquid.state.enthalpy,
            fugacity_residual: flash.convergence.max_ln_fugacity_residual,
        })
    }
}

fn simulate(ids: &[&str], ppm: &[f64], method: Method, steps: usize) -> RunResult<[Stage; 2]> {
    let db = ComponentDatabase::embedded()?;
    let composition = Composition::new(
        CompositionBasis::Mole,
        ids.iter()
            .zip(ppm)
            .map(|(id, ppm)| Ok((ComponentId::new(*id)?, ppm / 1e6)))
            .collect::<Result<Vec<_>, thermo_types::InputError>>()?,
        NormalizationPolicy::RequireUnitSum,
    )?;
    let properties = match method {
        Method::Cubic(water_k) => {
            let mut kij = vec![vec![0.0; ids.len()]; ids.len()];
            kij[0][1] = water_k;
            kij[1][0] = water_k;
            let source = if water_k == 0.0 {
                "HP-FG benchmark, explicit zero-kij approximation"
            } else {
                "HP-FG sensitivity, CO2/H2O from RSC c9se00647h Table S1, other pairs explicitly zero"
            };
            Properties::Cubic(CubicPackage::new(
                CubicModel::new(
                    &db,
                    &composition,
                    CubicVariant::PengRobinsonBostonMathias,
                    kij,
                    source,
                )?,
                Default::default(),
            ))
        }
        Method::AqueousScreen => Properties::Aqueous(AqueousKnockout::new(&composition)?),
        Method::Knockout => Properties::Knockout(EosCgKnockoutPackage::new(
            ids.iter().map(|id| (*id).into()).collect(),
            EosCgKnockoutPackage::TEMPERATURE_RANGE_K,
        )?),
    };
    let masses = if let Properties::Knockout(package) = &properties {
        package.component_molar_masses_kg_mol()?
    } else {
        ids.iter()
            .map(|id| db.get(id).map(|component| component.molar_mass().value()))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mass = |fractions: &[f64]| {
        fractions
            .iter()
            .zip(&masses)
            .map(|(z, m)| z * m)
            .sum::<f64>()
    };
    let mut fractions: Vec<_> = composition
        .entries()
        .iter()
        .map(|(_, fraction)| *fraction)
        .collect();
    let mut flow = FEED_KG_H / (3600.0 * mass(&fractions));
    let mut inlet = properties.gas(&fractions, FEED_K, FEED_PA)?;
    let inlet_kw = flow * inlet.enthalpy / 1000.0;
    let mut drain_kw = 0.0;
    let mut stages = Vec::new();
    for p in DRUM_PA {
        let (out, work_j_mol) = compress(
            |t, p| properties.gas(&fractions, t, p),
            &inlet,
            p + COOLER_DP_PA,
            steps,
        )?;
        let split = properties.split(&fractions, COOL_K, p)?;
        let vapor_flow = flow * split.vapor_fraction;
        let liquid_flow = flow * (1.0 - split.vapor_fraction);
        let gas_kg_h = 3600.0 * vapor_flow * mass(&split.vapor);
        let drain_kg_h = 3600.0 * liquid_flow * mass(&split.liquid);
        let liquid_kw = liquid_flow * split.liquid_enthalpy / 1000.0;
        drain_kw += liquid_kw;
        let component_residual_mol_s = fractions
            .iter()
            .zip(&split.vapor)
            .zip(&split.liquid)
            .map(|((&feed, &vapor), &liquid)| {
                (flow * feed - vapor_flow * vapor - liquid_flow * liquid).abs()
            })
            .fold(0.0, f64::max);
        stages.push(Stage {
            discharge_c: out.temperature_k - 273.15,
            work_kw: flow * work_j_mol / 1000.0,
            work_residual_kw: flow * (out.enthalpy - inlet.enthalpy - work_j_mol) / 1000.0,
            cooling_kw: (flow * out.enthalpy - vapor_flow * split.vapor_enthalpy) / 1000.0
                - liquid_kw,
            gas_kg_h,
            water_ppmv: 1e6 * split.vapor[1],
            drain_kg_h,
            drain_co2_kg_h: 3600.0 * liquid_flow * split.liquid[0] * masses[0],
            mass_residual_kg_h: flow * 3600.0 * mass(&fractions) - gas_kg_h - drain_kg_h,
            component_residual_mol_s,
            fugacity_residual: split.fugacity_residual,
        });
        flow = vapor_flow;
        fractions = split.vapor;
        inlet = properties.gas(&fractions, COOL_K, p)?;
    }
    let stages: [Stage; 2] = stages.try_into().expect("two configured drums");
    let mass_error =
        FEED_KG_H - stages[1].gas_kg_h - stages.iter().map(|s| s.drain_kg_h).sum::<f64>();
    let net_kw = stages.iter().map(|s| s.work_kw - s.cooling_kw).sum::<f64>();
    let energy_error = inlet_kw + net_kw - flow * inlet.enthalpy / 1000.0 - drain_kw;
    println!("Whole section residuals: mass {mass_error:+.3e} kg/h, energy {energy_error:+.3e} kW");
    assert!(mass_error.abs() < 1e-5 && energy_error.abs() < 0.002);
    if matches!(properties, Properties::Knockout(_)) {
        let energy_scale = inlet_kw.abs().max((flow * inlet.enthalpy / 1000.0).abs());
        assert!(energy_error.abs() / energy_scale < 2e-9);
    }
    Ok(stages)
}

fn print_kpis(stages: &[Stage; 2]) {
    let total_kw = stages.iter().map(|s| s.work_kw).sum::<f64>();
    println!(
        "Total shaft power {total_kw:.3} kW (Δ {:+.3} kW, {:+.3}%)",
        total_kw - TARGET_KW,
        (total_kw / TARGET_KW - 1.0) * 100.0
    );
    for (i, stage) in stages.iter().enumerate() {
        println!(
            "Stage {}: {:.3} °C, shaft {:.3} kW, cooling {:.3} kW",
            i + 1,
            stage.discharge_c,
            stage.work_kw,
            stage.cooling_kw
        );
        println!(
            "  wet gas {:.3} kg/h (Δ {:+.3}), water {:.3} ppmv (Δ {:+.3}), liquid {:.3} kg/h (CO₂ {:.3} kg/h)",
            stage.gas_kg_h,
            stage.gas_kg_h - TARGET_KG_H[i],
            stage.water_ppmv,
            stage.water_ppmv - TARGET_PPM[i],
            stage.drain_kg_h,
            stage.drain_co2_kg_h
        );
        println!(
            "  residuals: compression {:+.3e} kW, mass {:+.3e} kg/h, max component {:.3e} mol/s, max ln(fv/fl) {:.3e}",
            stage.work_residual_kw,
            stage.mass_residual_kg_h,
            stage.component_residual_mol_s,
            stage.fugacity_residual
        );
    }
}

fn main() -> RunResult<()> {
    println!("PR-BM, wet feed, explicit zero kij");
    let base = simulate(&COMPONENTS, &FEED_PPM, Method::Cubic(0.0), 128)?;
    print_kpis(&base);
    let refined = simulate(&COMPONENTS, &FEED_PPM, Method::Cubic(0.0), 256)?;
    for (i, (coarse, fine)) in base.iter().zip(refined).enumerate() {
        println!(
            "Stage {} step refinement (256 − 128): {:+.3e} K, {:+.3e} kW",
            i + 1,
            fine.discharge_c - coarse.discharge_c,
            fine.work_kw - coarse.work_kw
        );
    }

    println!("\nPR-BM, wet binary trace-lumping sensitivity");
    print_kpis(&simulate(
        &COMPONENTS[..2],
        &[1e6 - FEED_PPM[1], FEED_PPM[1]],
        Method::Cubic(0.0),
        128,
    )?);

    println!("\nPR-BM, wet feed, explicit nonzero CO₂/H₂O kij sensitivity");
    print_kpis(&simulate(
        &COMPONENTS,
        &FEED_PPM,
        Method::Cubic(-0.141_498),
        128,
    )?);

    let psat = If97Water::new()?
        .saturation_pressure(Temperature::new(COOL_K)?)?
        .value();
    println!("\nIdeal gas humidity diagnostic from IF97 water p_sat = {psat:.3} Pa:");
    for p in DRUM_PA {
        println!("  {p:.0} Pa: {:.3} ppmv", 1e6 * psat / p);
    }
    println!("\nEOS-CG vapor and dilute aqueous knockout");
    let aqueous = simulate(&COMPONENTS, &FEED_PPM, Method::AqueousScreen, 128)?;
    print_kpis(&aqueous);
    println!("\nEOS-CG-2021-Water package, wet binary trace-lumping");
    let binary = [1e6 - FEED_PPM[1], FEED_PPM[1]];
    let knockout = simulate(&COMPONENTS[..2], &binary, Method::Knockout, 128)?;
    print_kpis(&knockout);
    let refined = simulate(&COMPONENTS[..2], &binary, Method::Knockout, 256)?;
    for (coarse, fine) in knockout.iter().zip(refined) {
        assert!((fine.work_kw - coarse.work_kw).abs() < 1e-5);
        assert!(fine.component_residual_mol_s < 1e-8 && fine.fugacity_residual < 1e-10);
    }
    Ok(())
}
