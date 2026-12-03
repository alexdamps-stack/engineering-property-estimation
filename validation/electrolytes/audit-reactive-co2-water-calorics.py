#!/usr/bin/env python3
"""Reproduce the CO2-water standard-state derivative and caloric audit."""

import argparse
import hashlib
import json
import math
import runpy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INPUT = "validation/electrolytes/reactive-co2-water-caloric-inputs-v1.json"
COMPONENTS = "data/source-extracts/components.provisional.json"
TP_GENERATOR = "validation/electrolytes/generate-reactive-co2-water-reference.py"
FIXTURE = ROOT / "validation/fixtures/reactive-co2-water-caloric-audit-v1.json"
T0 = 298.15
P0 = 100_000.0
ATM = 101_325.0
CAL_TH = 4.184
R = 8.31446261815324


def read(path):
    return json.loads((ROOT / path).read_bytes())


def term(u, a, b, c):
    """Value and first two u derivatives of u^a (1-u)^b exp(c(1-u))."""
    tau = 1 - u
    value = u**a * tau**b * math.exp(c * tau)
    slope = a/u - b/tau - c
    return value, value * slope, value * (slope**2 - a/u**2 - b/tau**2)


def g7(t, parameters):
    tc = parameters["water_critical_temperature_k"]
    u = t / tc
    terms = [term(u, -1, power, 0) for _, power in parameters["water_vapor_pressure_terms"]]
    weights = [coefficient for coefficient, _ in parameters["water_vapor_pressure_terms"]]
    log_water = tuple(math.fsum(weight * value for weight, value in zip(weights, column))
                      for column in zip(*terms))
    co2_terms = [term(u, -1, 0, 0), term(u, -1, 0.355, 0), term(u, -0.41, 0, 1)]
    log_co2 = tuple(w + math.fsum(k*v for k, v in zip(parameters["co2_henry_terms"], column))
                    for w, column in zip(log_water, zip(*co2_terms)))
    intercept = math.log(parameters["water_critical_pressure_pa"] / P0)
    return tuple((value + intercept, d1/tc, d2/tc**2) for value, d1, d2 in (log_water, log_co2))


def transfer(t, log_standard):
    """RT ln(f°/p°), its Gibbs–Helmholtz enthalpy and heat capacity."""
    value, d1, d2 = log_standard
    return R*t*value, -R*t*t*d1, -R*(2*t*d1 + t*t*d2)


def pressure_adjust(t, p, source_p, volume, properties):
    """Add V(p-p_ref(T)) to standard Gibbs energy with V constant."""
    pref, d1, d2 = source_p
    g, h, cp = properties
    return g + volume*(p-pref), h + volume*(p-pref+t*d1), cp + volume*t*d2


def temperature_difference(fn, t, step=0.1):
    values = [fn(t + step*i) for i in (-2, -1, 0, 1, 2)]
    a, b, c, d, e = values
    return (a - 8*b + 8*d - e)/(12*step), (-a+16*b-30*c+16*d-e)/(12*step**2)


def ideal_gas(component, t):
    coefficients = component["ideal_gas"]["coefficients"][0][:5]
    h = R * math.fsum(a*(t**(i+1)-T0**(i+1))/(i+1) for i, a in enumerate(coefficients))
    cp = R * math.fsum(a*t**i for i, a in enumerate(coefficients))
    return h, cp


def evaluate(inputs, tp, parameters, catalog, components):
    source = inputs["source_parameters"]
    references = inputs["nist_webbook_selected_eos_results"]
    budgets = inputs["tolerances"]
    mw = catalog["water_molar_mass_kg_per_mol"]
    vw = mw / source["water_density_298_15_k_100_kpa_kg_m3"]
    vc = source["neutral_co2_infinite_dilution_volume_cm3_mol"] * 1e-6
    berg = source["berg_vanderzee_h_cal_th_mol"] * CAL_TH
    barbero = source["barbero_aqueous_co2_cp_j_mol_k"]

    def standards(t, p):
        lw, lc = g7(t, parameters)
        ps = P0*math.exp(lw[0])
        path = (ps, ps*lw[1], ps*(lw[2]+lw[1]**2))
        water = transfer(t, lw)
        co2 = transfer(t, lc)
        ww = pressure_adjust(t, p, path, vw, water)
        cc = pressure_adjust(t, p, path, vc, co2)
        a, b, c, d = source["carroll_ln_h_over_mpa"]
        carroll = transfer(t, (math.log(1e6/P0)+a+b/t+c/t**2+d/t**3,
                               -b/t**2-2*c/t**3-3*d/t**4, 2*b/t**3+6*c/t**4+12*d/t**5))
        a, b, c = source["weiss_ln_k0_mol_kg_atm"]
        # K0 is solubility per atm. H_x=1 atm/(M_water K0) in the dilute limit.
        weiss = transfer(t, (math.log(ATM/(P0*mw))-a-b*100/t-c*math.log(t/100),
                             b*100/t**2-c/t, -2*b*100/t**3+c/t**2))
        return water, ww, co2, cc, carroll, pressure_adjust(t, p, (ATM, 0, 0), vc, weiss)

    # Independent finite differences of the previously qualified TP implementation.
    derivative = []
    for t in (T0, 300.0, 303.2):
        def direct(t):
            return tp["Reference"](t, P0, catalog, parameters)

        water, _, co2, *_ = standards(t, P0)
        for field, triple in (("psat", water), ("henry", co2)):
            d1, d2 = temperature_difference(lambda temp: math.log(getattr(direct(temp), field)/P0), t)
            _, h, cp = transfer(t, (0.0, d1, d2))
            assert abs(h-triple[1]) <= budgets["finite_difference_enthalpy_j_mol"], field
            assert abs(cp-triple[2]) <= budgets["finite_difference_cp_j_mol_k"], field
            derivative.append({"temperature_k": t, "standard": field,
                               "enthalpy_j_mol": triple[1], "cp_j_mol_k": triple[2]})

    _, _, g7_path, g7_isobar, carroll, weiss = standards(T0, ATM)
    hydration_ratio = source["aqueous_co2_hydration_ratio_298_15_k"]
    hydration_h = source["aqueous_co2_hydration_enthalpy_j_mol"] * hydration_ratio / (1 + hydration_ratio)
    scope_top = parameters["temperature_range_k"][1]
    corrected_gap = g7_isobar[1] - hydration_h - berg
    _, cp_gas = ideal_gas(components["carbon-dioxide"], T0)
    comparisons = {}
    for name, (g, h, cp) in (("g7_saturation_path", g7_path), ("g7_at_1_atm", g7_isobar),
                            ("carroll_no_pressure_correction", carroll), ("weiss_at_1_atm", weiss)):
        comparisons[name] = {
            "henry_pa": P0*math.exp(g/(R*T0)),
            "transfer_gibbs_on_molal_basis_j_mol": g+R*T0*math.log(mw),
            "dissolution_h_j_mol": h, "h_minus_berg_j_mol": h-berg,
            "aqueous_co2_cp_j_mol_k": cp+cp_gas,
            "within_h_budget": abs(h-berg) <= budgets["co2_dissolution_enthalpy_j_mol"],
            "within_cp_budget": abs(cp+cp_gas-barbero) <= budgets["aqueous_co2_cp_j_mol_k"],
        }

    changes = []
    for t in (T0, 303.2):
        for p in (P0, 600_000.0):
            _, _, path, isobar, _, weiss = standards(t, p)
            changes.append({"temperature_k": t, "pressure_pa": p,
                            "g7_pressure_adjustment_ln_h": (isobar[0]-path[0])/(R*t),
                            "g7_pressure_adjustment_h_j_mol": isobar[1]-path[1],
                            "weiss_relative_henry_change_from_tp": math.expm1((weiss[0]-path[0])/(R*t))})

    water_checks = []
    for row in references["water"]:
        t = row["temperature_k"]
        path, isobar, *_ = standards(t, 600_000.0)
        h_gas, cp_gas = ideal_gas(components["water"], t)
        water_checks.append({
            "temperature_k": t,
            "volume_relative_error": vw*row["density_600_kpa_kg_m3"]/mw-1,
            "cp_error_j_mol_k": cp_gas+isobar[2]-row["cp_600_kpa_j_mol_k"],
            "saturation_h_vap_error_j_mol": -path[1]-row["saturation_h_vap_j_mol"],
            "model_liquid_h_j_mol": h_gas+isobar[1],
        })
    first, last = water_checks
    lo, hi = references["water"]
    sensible_error = (last["model_liquid_h_j_mol"]-first["model_liquid_h_j_mol"]
                      - (hi["h_600_kpa_j_mol"]-lo["h_600_kpa_j_mol"]))
    for check in water_checks:
        check["within_volume_budget"] = abs(check["volume_relative_error"]) <= budgets["pure_water_volume_relative"]
        check["within_cp_budget"] = abs(check["cp_error_j_mol_k"]) <= budgets["pure_water_cp_j_mol_k"]
        check["within_vaporization_budget"] = abs(check["saturation_h_vap_error_j_mol"]) <= budgets["pure_water_vaporization_enthalpy_j_mol"]

    vapor_checks = []
    for row in references["co2"]:
        t = row["temperature_k"]
        coefficients = source["weiss_pure_co2_second_virial_cm3_mol"]
        b = 1e-6 * math.fsum(a*t**i for i, a in enumerate(coefficients))
        db = 1e-6 * math.fsum(i*a*t**(i-1) for i, a in enumerate(coefficients) if i)
        for model, (v_excess, delta_h) in (("ideal", (0.0, 0.0)),
                                         ("pure_co2_pressure_virial", (b, (b-t*db)*500_000))):
            volume_error = max(abs((R*t/p + v_excess)/row[f"v_{p//1000}_kpa_m3_mol"]-1)
                               for p in (100_000, 600_000))
            h_error = delta_h - row["h_600_minus_100_kpa_j_mol"]
            vapor_checks.append({
                "temperature_k": t, "model": model, "max_volume_relative_error": volume_error,
                "isothermal_h_error_j_mol": h_error,
                "within_volume_budget": volume_error <= budgets["pure_co2_vapor_volume_relative"],
                "within_h_budget": abs(h_error) <= budgets["pure_co2_vapor_isothermal_enthalpy_j_mol"],
            })

    holdout = []
    tp_inputs = read(tp["INPUT"])
    for row in tp_inputs["observations"]:
        t, p = row["temperature_k"], row["total_pressure_kpa"]*1000
        _, water, _, _, _, weiss = standards(t, p)
        ref = tp["Reference"](t, p, catalog, parameters)
        ref.psat, ref.henry = (P0*math.exp(g/(R*t)) for g, _, _ in (water, weiss))
        x = ref.tie_line()[1]
        error = abs(x*100-row["x_co2_times_100"])/row["u_x_co2_times_100"]
        assert error <= tp_inputs["tolerances"]["observed_apparent_x_co2_in_standard_uncertainties"][0]
        holdout.append({"id": row["id"], "candidate_apparent_x_co2": x, "error_in_reported_uncertainties": error})

    return {
        "derivatives": derivative, "co2_298_15_k_standard_comparisons": comparisons,
        "state_and_fit_sensitivity": {
            "hydrated_pool_minus_molecular_h_j_mol": hydration_h,
            "g7_minus_berg_after_pressure_and_hydration_sensitivity_j_mol": corrected_gap,
            "ln_h_change_to_match_fixed_slope_gap_over_envelope": -corrected_gap/R*(1/scope_top-1/T0),
            "reported_low_temperature_ln_h_rmsd": source["fernandez_prini_low_temperature_ln_h_rmsd"],
        },
        "pressure_sensitivity": changes,
        "constant_volume_water_screen": water_checks,
        "water_sensible_error_j_mol": sensible_error,
        "water_within_sensible_budget": abs(sensible_error) <= budgets["pure_water_sensible_enthalpy_j_mol"],
        "pure_co2_vapor_screen": vapor_checks, "weiss_poynting_ideal_vapor_tp_screen": holdout,
    }


def generate():
    tp = runpy.run_path(str(ROOT / TP_GENERATOR))
    inputs = read(INPUT)
    catalog, parameters = read(tp["CATALOG"]), read(tp["PARAMETERS"])
    components = {component["id"]: component for component in read(COMPONENTS)["components"]}
    files = (INPUT, COMPONENTS, TP_GENERATOR, tp["INPUT"], tp["CATALOG"], tp["PARAMETERS"],
             Path(__file__).resolve().relative_to(ROOT).as_posix())
    return tp["rounded"]({
        "schema": "reactive-co2-water-caloric-audit-1",
        "tolerances": inputs["tolerances"],
        "input_sha256": {file: hashlib.sha256((ROOT / file).read_bytes()).hexdigest() for file in files},
        "results": evaluate(inputs, tp, parameters, catalog, components),
    }), tp["compare"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--output", type=Path)
    args = parser.parse_args()
    result, compare = generate()
    if args.check:
        compare(result, json.loads(FIXTURE.read_bytes()))
        print("PASS: reproduced derivative, WebBook EOS, and transfer-caloric screening results")
    else:
        args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
