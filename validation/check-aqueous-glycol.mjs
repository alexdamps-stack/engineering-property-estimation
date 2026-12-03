// Independent scalar evaluation of the pinned source polynomials and published
// observations. No Rust code or outputs are used.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

const sourceFile = new URL("../data/source-extracts/aqueous-glycol-v1.json", import.meta.url);
const reproductionFile = new URL("fixtures/aqueous-glycol-reproduction-v1.json", import.meta.url);
const qualificationFile = new URL("fixtures/aqueous-glycol-qualification-v1.json", import.meta.url);
const readJson = (file) => JSON.parse(readFileSync(file, "utf8"));
const writeJson = (file, value) => writeFileSync(file, JSON.stringify(value, null, 2) + "\n");
const revision = "98b3523d5daa98454618d381d2ae53f7471d216b";
const keys = { ethylene_glycol: "MEG", propylene_glycol: "MPG" };
const tRef = 298.15;
const pRef = 100000;
const temperatures = [253.15, 278.15, 298.15, 318.15, 353.15];
const pressures = [95000, pRef, 500000];
const fractions = {
  ethylene_glycol: [0.15, 0.30, 0.40],
  propylene_glycol: [0.15, 0.30, 0.55],
};
const freezeMargin = 5;

async function extractSource() {
  const fluids = await Promise.all(Object.entries(keys).map(async ([kind, name]) => {
    const source = `https://raw.githubusercontent.com/CoolProp/CoolProp/${revision}/dev/incompressible_liquids/json/${name}.json`;
    const response = await fetch(source);
    assert(response.ok, `Could not read ${source}: ${response.status}`);
    const bytes = Buffer.from(await response.arrayBuffer());
    const record = JSON.parse(bytes);
    assert.equal(record.name, name);
    assert.equal(record.reference, "Melinder2010");
    assert.equal(record.xid, "mass");
    assert(fractions[kind][0] >= record.xmin && fractions[kind].at(-1) <= record.xmax);
    assert(temperatures[0] >= record.Tmin && temperatures.at(-1) <= record.Tmax);
    for (const key of ["density", "specific_heat", "conductivity", "T_freeze"]) {
      assert.equal(record[key].type, "polynomial");
    }
    assert.equal(record.viscosity.type, "exppolynomial");
    return [kind, {
      name, source, sha256: createHash("sha256").update(bytes).digest("hex"),
      temperature_base_k: record.Tbase,
      mass_fraction_base: record.xbase,
      density: record.density.coeffs,
      specific_heat: record.specific_heat.coeffs,
      log_dynamic_viscosity: record.viscosity.coeffs,
      thermal_conductivity: record.conductivity.coeffs,
      freezing_temperature: record.T_freeze.coeffs[0],
    }];
  }));
  return Object.fromEntries(fluids);
}

function freezing(fluid, massFraction) {
  return fluid.freezing_temperature.reduce(
    (sum, c, j) => sum + c * (massFraction - fluid.mass_fraction_base) ** j, 0);
}

function evaluate(fluid, w, t, p) {
  // Direct monomial sum. Estimate derivatives/antiderivatives independently of
  // Rust with a centered stencil and exact Simpson integration of a cubic.
  const surface = (field, temperature) => fluid[field].reduce((total, row, i) =>
    total + row.reduce((sum, c, j) =>
      sum + c * (temperature - fluid.temperature_base_k) ** i *
        (w - fluid.mass_fraction_base) ** j, 0), 0);
  const density = (temperature) => surface("density", temperature);
  const cp = (temperature) => surface("specific_heat", temperature);
  const v = (temperature) => 1 / density(temperature);
  const step = 0.125;
  const slope = (v(t - 2 * step) - 8 * v(t - step) + 8 * v(t + step) - v(t + 2 * step)) /
    (12 * step);
  const curvature = (-v(t - 2 * step) + 16 * v(t - step) - 30 * v(t) +
    16 * v(t + step) - v(t + 2 * step)) / (12 * step * step);
  const thermalEnthalpy = (t - tRef) * (cp(tRef) + 4 * cp((t + tRef) / 2) + cp(t)) / 6;

  return {
    density_kg_per_m3: density(t),
    enthalpy_j_per_kg: thermalEnthalpy + (p - pRef) * (v(t) - t * slope),
    cp_j_per_kg_k: cp(t) - (p - pRef) * t * curvature,
    dynamic_viscosity_pa_s: Math.exp(surface("log_dynamic_viscosity", t)),
    thermal_conductivity_w_per_m_k: surface("thermal_conductivity", t),
  };
}

function generateReproduction(sources) {
  const fixture = {
    schema: "aqueous-glycol-reproduction-v1",
    source_revision: revision,
    source_sha256: Object.fromEntries(Object.entries(sources).map(([k, v]) => [k, v.sha256])),
    generator: "validation/check-aqueous-glycol.mjs",
    states: [],
    freezing: [],
  };
  for (const [glycol, fluid] of Object.entries(sources)) {
    for (const glycol_mass_fraction of fractions[glycol]) {
      const freezing_temperature_k = freezing(fluid, glycol_mass_fraction);
      fixture.freezing.push({ glycol, glycol_mass_fraction, freezing_temperature_k });
      for (const temperature_k of temperatures) {
        if (temperature_k <= freezing_temperature_k + freezeMargin) continue;
        for (const pressure_pa of pressures) {
          fixture.states.push({
            glycol, glycol_mass_fraction, temperature_k, pressure_pa,
            ...evaluate(fluid, glycol_mass_fraction, temperature_k, pressure_pa),
          });
        }
      }
    }
  }
  return fixture;
}

function qualify(sources) {
  const { tsurko_2026: tsurko, conductivity, qualification_limits: limits } = readJson(qualificationFile);
  const worst = {};
  const failures = [];
  const outside = {};
  function check(name, actual, expected, limit, relative = true, inDomain = true) {
    const error = Math.abs(actual - expected) / (relative ? Math.abs(expected) : 1);
    const report = inDomain ? worst : outside;
    report[name] = Math.max(report[name] ?? 0, error);
    if (inDomain && !(error <= limit)) {
      failures.push(`${name}: ${error}, got ${actual}, expected ${expected}`);
    }
  }
  for (const sample of tsurko.solutions) {
    const mGlycol = sample.molality_mol_per_kg_water * sample.molar_mass_g_per_mol / 1000;
    const w = mGlycol / (1 + mGlycol);
    const fluid = sources[sample.glycol];
    const inDomain = w >= fractions[sample.glycol][0] && w <= fractions[sample.glycol].at(-1);
    assert.equal(inDomain, !sample.extension_only);
    check("freezing [K]", freezing(fluid, w), sample.freezing_temperature_c + 273.15,
      limits.freezing_absolute_k, false, inDomain);
    for (const [i, t] of tsurko.temperature_c.entries()) {
      const state = evaluate(fluid, w, t + 273.15, tsurko.pressure_pa);
      check("density", state.density_kg_per_m3, sample.density_g_per_cm3[i] * 1000,
        limits.density_relative, true, inDomain);
      check("viscosity", state.dynamic_viscosity_pa_s, sample.viscosity_mpa_s[i] / 1000,
        limits.viscosity_relative, true, inDomain);
    }

    let previousT;
    let previousCp;
    let previousH;
    let cumulativeH = 0;
    for (const [i, t] of tsurko.calorimetry_temperature_c.entries()) {
      const cp = sample.cp_j_per_g_k[i] * 1000;
      const state = evaluate(fluid, w, t + 273.15, tsurko.pressure_pa);
      check("cp", state.cp_j_per_kg_k, cp, limits.cp_relative, true, inDomain);
      if (i > 0) {
        const segmentH = (t - previousT) * (previousCp + cp) / 2;
        cumulativeH += segmentH;
        check("enthalpy difference", state.enthalpy_j_per_kg, cumulativeH,
          limits.enthalpy_difference_relative, true, inDomain);
        const flow = 2.5;
        check("duty", flow * (state.enthalpy_j_per_kg - previousH), flow * segmentH,
          limits.duty_relative, true, inDomain);
      }
      previousT = t;
      previousCp = cp;
      previousH = state.enthalpy_j_per_kg;
    }
  }
  for (const sample of conductivity) {
    for (const [t, k] of sample.samples) {
      const state = evaluate(sources[sample.glycol], sample.glycol_mass_fraction, t, sample.pressure_pa);
      check("conductivity", state.thermal_conductivity_w_per_m_k, k, limits.conductivity_relative);
    }
  }
  console.log("Independent literature comparison, maximum errors (relative except freezing):", worst);
  console.log("Excluded EG concentration, maximum errors (relative except freezing):", outside);
  assert.equal(failures.length, 0, failures.join("\n"));
}

const option = process.argv[2];
assert([undefined, "--verify-upstream", "--write-reproduction"].includes(option));
const sources = option === "--write-reproduction" ? await extractSource() : readJson(sourceFile);
const reproduction = generateReproduction(sources);
if (option === "--write-reproduction") {
  writeJson(sourceFile, sources);
  writeJson(reproductionFile, reproduction);
} else {
  assert.deepEqual(reproduction, readJson(reproductionFile));
}
if (option === "--verify-upstream") {
  assert.deepEqual(sources, await extractSource());
}
console.log(`Matched-source check: ${reproduction.states.length} TP states, ${reproduction.freezing.length} freezing points.`);
qualify(sources);
