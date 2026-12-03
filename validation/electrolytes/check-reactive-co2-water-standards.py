#!/usr/bin/env python3
"""Reproduce the IF97 liquid standard, humid-gas and dew-point screens."""

import argparse
import hashlib
import json
import math
import runpy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INPUT = "validation/electrolytes/reactive-co2-water-standards-inputs-v1.json"
IF97 = "data/source-extracts/co2-water-if97-v1.json"
EOS = "data/eos-cg-2021.json"
AUDIT = "validation/electrolytes/audit-reactive-co2-water-calorics.py"
FIXTURE = ROOT / "validation/fixtures/reactive-co2-water-standards-v1.json"
R = 8.31446261815324
T0 = 298.15
P0 = 100_000.0
ATM = 101_325.0


def read(name):
    return json.loads((ROOT / name).read_bytes())


def differ(fn, x, dx):
    a, b, c, d, e = (fn(x+i*dx) for i in (-2, -1, 0, 1, 2))
    return (a-8*b+8*d-e)/(12*dx), (16*(b+d-2*c)-(a+e-2*c))/(12*dx**2)


class Water:
    def __init__(self, source, component):
        self.source = source
        self.mw = component["constants"]["molar_mass_kg_per_mol"]
        self.nasa = component["ideal_gas"]["coefficients"][0][:5]
        self.r_mass = source["specific_gas_constant_j_kg_k"]

    def raw_g(self, t, p):
        return self.r_mass*t*math.fsum(n*(7.1-p/16.53e6)**i*(1386/t-1.222)**j
                                       for i, j, n in self.source["region1"])

    def transfer_g(self, t, p):
        ideal_gamma = math.log(P0/1e6) + math.fsum(n*(540/t)**j
                                                  for j, n in self.source["region2_ideal"])
        return (self.raw_g(t, p) - self.r_mass*t*ideal_gamma)*self.mw

    def g(self, t, p):
        h = R*math.fsum(a*(t**(i+1)-T0**(i+1))/(i+1) for i, a in enumerate(self.nasa))
        s = R*(self.nasa[0]*math.log(t/T0)
               + math.fsum(a*(t**i-T0**i)/i for i, a in enumerate(self.nasa) if i))
        return h-t*s+self.transfer_g(t, p)


def eos_block(block, delta, tau):
    """Scalar EOS-CG source terms for the two selected components and departure."""
    for i, n in enumerate(block["n"]):
        name = block["type"]
        if name == "ResidualHelmholtzNonAnalytic":
            density = (delta-1)**2
            temperature = (tau-1)**2
            theta = 1-tau+block["A"][i]*density**(0.5/block["beta"][i])
            shape = theta**2+block["B"][i]*density**block["a"][i]
            yield n*delta*shape**block["b"][i]*math.exp(-block["C"][i]*density
                                                       -block["D"][i]*temperature)
            continue
        if name == "ResidualHelmholtzPower":
            l = block["l"][i]
            decay = -delta**l if l else 0
        elif name == "ResidualHelmholtzGaussian":
            decay = (-block["eta"][i]*(delta-block["epsilon"][i])**2
                     -block["beta"][i]*(tau-block["gamma"][i])**2)
        else:
            raise ValueError(f"Unexpected EOS-CG term {name}")
        yield n*delta**block["d"][i]*tau**block["t"][i]*math.exp(decay)


class HumidEos:
    def __init__(self, source, zero):
        self.co2, self.water = source["components"][:2]
        self.pair = next(pair for pair in source["pairs"] if (pair["first"], pair["second"]) == (0, 1))
        self.zero = zero

    def pressure_residual_g(self, t, p, y_water):
        y = y_water
        x = 1-y
        tc, tw = (c["critical_temperature"] for c in (self.co2, self.water))
        vc, vw = (1/c["critical_density"] for c in (self.co2, self.water))
        pair = self.pair

        def cross(key, geometric):
            beta = pair[f"beta_{key}"]
            return 2*x*y*beta*pair[f"gamma_{key}"]*geometric/(x*beta**2+y)

        vr = x*x*vc+y*y*vw+cross("volume", ((vc**(1/3)+vw**(1/3))/2)**3)
        tr = x*x*tc+y*y*tw+cross("temperature", math.sqrt(tc*tw))
        groups = ((x, self.co2["residual"]), (y, self.water["residual"]),
                  (x*y*pair["departure_scale"], pair["departure"]))

        def ar(log_rho):
            return math.fsum(weight*value for weight, blocks in groups for block in blocks
                             for value in eos_block(block, math.exp(log_rho)*vr, tr/t))

        ideal_rho = p/(R*t)
        def pressure_difference(log_rho):
            return math.exp(log_rho)*(1+differ(ar, log_rho, 0.0002)[0])/ideal_rho-1

        log_rho = self.zero(pressure_difference, math.log(0.8*ideal_rho), math.log(1.2*ideal_rho))
        z = ideal_rho/math.exp(log_rho)
        # A^R at the gas root -> G^R at the requested pressure.
        return R*t*(ar(log_rho) + z-1-math.log(z)), math.exp(-log_rho)

    def properties(self, t, p, y):
        g, volume = self.pressure_residual_g(t, p, y)
        dt, dtt = differ(lambda temp: self.pressure_residual_g(temp, p, y)[0], t, 0.05)
        dy, _ = differ(lambda fraction: self.pressure_residual_g(t, p, fraction)[0], y, 0.0002)
        return [(g+(1-y)*dy)/(R*t), (g-y*dy)/(R*t)], g-t*dt, -t*dtt, volume


def virial(t, p, y, inputs, source, water):
    def b_terms(temp):
        cc = 1e-6*math.fsum(a*temp**k for k, a in enumerate(source["weiss_pure_co2_second_virial_cm3_mol"]))
        cw = 1e-6*math.fsum(a*(temp/100)**k for k, a in inputs["hellmann_b12_terms_cm3_mol"])
        ww = water.r_mass*water.mw*temp/1e6*math.fsum(
            n*(540/temp-0.5)**j for j, n in inputs["if97_region2_pressure_linear_terms"])
        return ww, cw, cc

    def b_mix(temp):
        ww, cw, cc = b_terms(temp)
        return y*y*ww+2*y*(1-y)*cw+(1-y)**2*cc

    ww, cw, cc = b_terms(t)
    b = b_mix(t)
    d1, d2 = differ(b_mix, t, 0.05)
    phi = [p*(2*value-b)/(R*t) for value in (y*ww+(1-y)*cw, y*cw+(1-y)*cc)]
    return phi, p*(b-t*d1), -p*t*d2, R*t/p+b


def generate():
    audit = runpy.run_path(str(ROOT / AUDIT))
    tp_path = audit["TP_GENERATOR"]
    tp = runpy.run_path(str(ROOT / tp_path))
    inputs = read(INPUT)
    budgets = inputs["tolerances"]
    audit_inputs = read(audit["INPUT"])
    source = audit_inputs["source_parameters"]
    water_record = next(c for c in read(audit["COMPONENTS"])["components"] if c["id"] == "water")
    water = Water(read(IF97), water_record)
    sample = inputs["if97_region1_release_sample"]
    t, p = sample["t_k"], sample["p_pa"]
    g = water.raw_g(t, p)
    gt, gtt = differ(lambda temp: water.raw_g(temp, p), t, 0.1)
    v, _ = differ(lambda pressure: water.raw_g(t, pressure), p, 1000)
    for key, actual in (("h_j_kg", g-t*gt), ("s_j_kg_k", -gt), ("cp_j_kg_k", -t*gtt), ("v_m3_kg", v)):
        assert abs(actual/sample[key]-1) <= budgets["if97_release_sample_relative"], key

    water_cases = []
    for t, p in inputs["water_cases"]:
        g = water.g(t, p)
        gt, gtt = differ(lambda temp: water.g(temp, p), t, 0.1)
        v, _ = differ(lambda pressure: water.g(t, pressure), p, 1000)
        water_cases.append({"t_k": t, "p_pa": p, "gibbs_j_mol": g, "enthalpy_j_mol": g-t*gt,
                            "entropy_j_mol_k": -gt, "heat_capacity_j_mol_k": -t*gtt,
                            "volume_m3_mol": v, "fugacity_pa": P0*math.exp(water.transfer_g(t, p)/(R*t))})
    webbook = audit_inputs["nist_webbook_selected_eos_results"]["water"]
    ends = [next(c for c in water_cases if c["t_k"] == row["temperature_k"] and c["p_pa"] == 600_000)
            for row in webbook]
    sensible_error = (ends[1]["enthalpy_j_mol"]-ends[0]["enthalpy_j_mol"]
                      - (webbook[1]["h_600_kpa_j_mol"]-webbook[0]["h_600_kpa_j_mol"]))
    volume_error = max(abs(c["volume_m3_mol"]*r["density_600_kpa_kg_m3"]/water.mw-1)
                       for c, r in zip(ends, webbook))
    cp_error = max(abs(c["heat_capacity_j_mol_k"]-r["cp_600_kpa_j_mol_k"]) for c, r in zip(ends, webbook))
    assert abs(sensible_error) <= budgets["water_eos_sensible_j_mol"]
    assert volume_error <= budgets["water_eos_volume_relative"]
    assert cp_error <= budgets["water_eos_cp_j_mol_k"]

    eos = HumidEos(read(EOS), tp["zero"])
    gas_cases = []
    for t, p, y in inputs["gas_cases"]:
        candidate = virial(t, p, y, inputs, source, water)
        comparison = eos.properties(t, p, y)
        phi, h, cp, volume = candidate
        eos_phi, eos_h, eos_cp, eos_volume = comparison
        errors = {"humid_eos_ln_phi": max(abs(a-b) for a, b in zip(phi, eos_phi)),
                  "humid_eos_residual_h_j_mol": abs(h-eos_h),
                  "humid_eos_residual_cp_j_mol_k": abs(cp-eos_cp),
                  "humid_eos_volume_relative": abs(volume/eos_volume-1)}
        gas_cases.append({"t_k": t, "p_pa": p, "y_water": y, "virial": list(candidate),
                          "eos_cg": list(comparison), "errors": errors,
                          "pass": all(error <= budgets[key] for key, error in errors.items())})

    # One empirical point; solve both volatile-component equality conditions.
    # The independent closed-liquid equations give x_water at fixed neutral x_CO2.
    observed = inputs["dewpoint"]
    t, p = observed["t_k"], observed["p_pa"]
    aqueous = tp["Reference"](t, p, read(tp["CATALOG"]), read(tp["PARAMETERS"]))
    a, b, c = source["weiss_ln_k0_mol_kg_atm"]
    vc = source["neutral_co2_infinite_dilution_volume_cm3_mol"]*1e-6
    log_k0 = a+b*100/t+c*math.log(t/100)
    henry = ATM/aqueous.mw*math.exp(-log_k0+vc*(p-ATM)/(R*t))
    f_water = P0*math.exp(water.transfer_g(t, p)/(R*t))

    def dew_residual(y):
        phi, *_ = virial(t, p, y, inputs, source, water)
        neutral = (1-y)*p*math.exp(phi[1])/henry
        return y*p*math.exp(phi[0])-f_water*aqueous.liquid(neutral)[0]

    y = tp["zero"](dew_residual, 0.005, 0.012)
    dew_error = y/observed["y_water"]-1
    files = (INPUT, IF97, EOS, AUDIT, audit["INPUT"], audit["COMPONENTS"],
             tp_path, tp["CATALOG"], tp["PARAMETERS"], Path(__file__).resolve().relative_to(ROOT).as_posix())
    return tp["rounded"]({
        "schema": "reactive-co2-water-standards-1",
        "tolerances": budgets,
        "input_sha256": {file: hashlib.sha256((ROOT / file).read_bytes()).hexdigest() for file in files},
        "matched_liquid_water": water_cases,
        "liquid_water_vs_iapws95": {"sensible_error_j_mol": sensible_error,
                                  "max_volume_relative_error": volume_error, "max_cp_error_j_mol_k": cp_error},
        "humid_virial_vs_eos_cg": gas_cases,
        "observed_dewpoint": {"t_k": t, "p_pa": p, "measured_y_water": observed["y_water"],
                              "candidate_y_water": y, "relative_error": dew_error,
                              "pass": abs(dew_error) <= budgets["dewpoint_water_mole_fraction_relative"]},
    })


def compare(actual, expected, path="fixture"):
    """Keep provenance exact and allow finite-difference roundoff across platforms."""
    assert type(actual) is type(expected), path
    if isinstance(expected, dict):
        assert actual.keys() == expected.keys(), path
        for key in expected:
            compare(actual[key], expected[key], f"{path}.{key}")
    elif isinstance(expected, list):
        assert len(actual) == len(expected), path
        for index, (candidate, committed) in enumerate(zip(actual, expected)):
            compare(candidate, committed, f"{path}[{index}]")
    elif isinstance(expected, float):
        assert math.isclose(actual, expected, rel_tol=5e-7, abs_tol=1e-8), path
    else:
        assert actual == expected, path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--output", type=Path)
    args = parser.parse_args()
    result = generate()
    if args.check:
        compare(result, read(FIXTURE.relative_to(ROOT)))
        print("PASS: reproduced liquid-water, humid EOS and measured dew-point screens")
    else:
        args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
