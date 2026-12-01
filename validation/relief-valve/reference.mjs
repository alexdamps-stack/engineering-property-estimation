// Independent verification using NASA Glenn's closed-form mass flow equation.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const reference = {
    case_id: 'ideal_choked_nitrogen',
    molar_mass_kg_mol: 0.02801348,
    inlet_pressure_pa: 300_000,
    inlet_temperature_k: 300,
    molar_flow_mol_s: 100,
    back_pressure_pa: 101_325,
    heat_capacity_ratio: 1.4,
};
const {
    molar_mass_kg_mol: molarMass,
    inlet_pressure_pa: pressure,
    inlet_temperature_k: temperature,
    molar_flow_mol_s: flow,
    heat_capacity_ratio: gamma,
} = reference;
const specificGasConstant = 8.31446261815324 / molarMass;
const temperatureRatio = 2 / (gamma + 1);
const criticalRatio = temperatureRatio ** (gamma / (gamma - 1));
const criticalDensityRatio = criticalRatio / temperatureRatio;

// NACA Report 1135, printed p. 21, Table II, Mach 1 row. Half a unit in
// the last displayed decimal is the rounding tolerance of each ratio.
assert.ok(Math.abs(criticalRatio - 0.5283) <= 0.00005);
assert.ok(Math.abs(temperatureRatio - 0.8333) <= 0.00005);
assert.ok(Math.abs(criticalDensityRatio - 0.6339) <= 0.00005);
assert.ok(reference.back_pressure_pa / pressure < criticalRatio);

const sonicFlowFunction = temperatureRatio ** ((gamma + 1) / (2 * (gamma - 1)));
const massFlux = (pressure / Math.sqrt(temperature)) *
    Math.sqrt(gamma / specificGasConstant) * sonicFlowFunction;

const result = {
    ...reference,
    ideal_throat_area_m2: flow * molarMass / massFlux,
    critical_back_pressure_pa: pressure * criticalRatio,
};

function massFluxAtMach(mach) {
    // NASA Glenn's mass-flow function in stagnation variables.
    return pressure / Math.sqrt(temperature) * Math.sqrt(gamma / specificGasConstant) *
        mach * (1 + (gamma - 1) / 2 * mach ** 2) ** (-(gamma + 1) / (2 * (gamma - 1)));
}

// Start with a published Mach number and predict the pressure and area ratios
// using NASA Glenn's equations. The Rust calculation starts with pressure.
// NACA Report 1135, printed p. 21, Table I, Mach 0.60 row.
const subcriticalMach = 0.60;
const subcriticalTemperatureRatio = 1 / (1 + (gamma - 1) / 2 * subcriticalMach ** 2);
const subcriticalPressureRatio = subcriticalTemperatureRatio ** (gamma / (gamma - 1));
const subcriticalMassFlux = massFluxAtMach(subcriticalMach);
assert.ok(Math.abs(subcriticalPressureRatio - 0.7840) <= 0.00005);
assert.ok(Math.abs(subcriticalTemperatureRatio - 0.9328) <= 0.00005);
assert.ok(Math.abs(massFlux / subcriticalMassFlux - 1.1882) <= 0.00005);
assert.ok(Math.abs(massFluxAtMach(1) / massFlux - 1) < 1e-14);
const subcriticalResult = {
    ...result,
    case_id: 'ideal_subcritical_nitrogen',
    back_pressure_pa: pressure * subcriticalPressureRatio,
    ideal_throat_area_m2: flow * molarMass / subcriticalMassFlux,
};

if (process.argv.includes('--check')) {
    for (const baseline of [result, subcriticalResult]) {
        const url = new URL(`./${baseline.case_id}.json`, import.meta.url);
        assert.deepEqual(baseline, JSON.parse(readFileSync(url, 'utf8')));
    }
    console.log('Both nitrogen fixtures match the independent calculations and NACA sonic and subsonic ratios.');
} else {
    const output = process.argv.includes('--subcritical') ? subcriticalResult : result;
    console.log(JSON.stringify(output, null, 2));
}
