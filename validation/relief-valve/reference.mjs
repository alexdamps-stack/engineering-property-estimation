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

if (process.argv.includes('--check')) {
    const fixture = JSON.parse(readFileSync(new URL('./ideal_choked_nitrogen.json', import.meta.url), 'utf8'));
    assert.deepEqual(result, fixture);
    console.log('The independent calculation matches the committed nitrogen fixture and NACA sonic ratios.');
} else {
    console.log(JSON.stringify(result, null, 2));
}
