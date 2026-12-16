#!/usr/bin/env python3
"""Reproduce the neutral CO₂ screening standard without calling the Rust model."""

import hashlib
import json
from decimal import Decimal as D, localcontext
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
COEFFICIENTS = "data/source-extracts/neutral-co2-standard-v1.json"
COMPONENTS = "data/source-extracts/components.provisional.json"
R = D("8.31446261815324")
STANDARD_PRESSURE_PA = D("100000")
PA_PER_MPA = D("1000000")
DT = D("0.001")
STATES = [("323.1", "2000000"), ("348", "15000000"), ("373.1", "20000000")]


def load(path):
    return json.loads((ROOT / path).read_text(encoding="utf-8"), parse_float=D)


def saturation(t, data):
    reduced_t = t / data["water_critical_temperature_k"]
    tau = 1 - reduced_t
    correlation = sum(
        coefficient * tau**exponent
        for coefficient, exponent in data["water_saturation_terms_coefficient_exponent"]
    )
    pressure = data["water_critical_pressure_pa"] * (correlation / reduced_t).exp()
    a, b, c = data["co2_in_water_abc"]
    henry = pressure * (
        (a + b * tau**D("0.355")) / reduced_t
        + c * reduced_t ** D("-0.41") * tau.exp()
    ).exp()
    return pressure, henry


def volume(t, p_pa, coefficients):
    """Direct Table 6 double sum, returning cm³/mol."""
    return sum(
        coefficient * t**i * (p_pa / PA_PER_MPA)**j
        for j, row in enumerate(coefficients)
        for i, coefficient in enumerate(row)
    )


def potential(t, p_pa, data, water_mass):
    p_sat, henry_x = saturation(t, data["henry"])
    coefficients = data["volume"]["coefficients"]
    # Trapezoidal quadrature is exact because Eq. (16) is affine in pressure.
    poynting = (
        (volume(t, p_sat, coefficients) + volume(t, p_pa, coefficients))
        * (p_pa - p_sat) / (2 * PA_PER_MPA)
    )
    gibbs = R * t * (henry_x * water_mass / STANDARD_PRESSURE_PA).ln() + poynting
    return gibbs, poynting


def state(t, p_pa, data, water_mass):
    g0, correction = potential(t, p_pa, data, water_mass)
    # Five-point centered differences recompute the lower limit at each T.
    gm2, gm1, gp1, gp2 = [
        potential(t + offset * DT, p_pa, data, water_mass)[0]
        for offset in [-2, -1, 1, 2]
    ]
    entropy = -(gm2 - 8 * gm1 + 8 * gp1 - gp2) / (12 * DT)
    cp = -t * (-gm2 + 16 * gm1 - 30 * g0 + 16 * gp1 - gp2) / (12 * DT**2)
    return {
        "temperature_k": t,
        "pressure_pa": p_pa,
        "saturation_pressure_pa": saturation(t, data["henry"])[0],
        "molal_henry_pa": STANDARD_PRESSURE_PA * (g0 / (R * t)).exp(),
        "pressure_correction_j_mol": correction,
        "partial_molar_volume_m3_mol": volume(t, p_pa, data["volume"]["coefficients"]) / PA_PER_MPA,
        "transfer_gibbs_j_mol": g0,
        "transfer_entropy_j_mol_k": entropy,
        "transfer_enthalpy_j_mol": g0 + t * entropy,
        "transfer_cp_j_mol_k": cp,
    }


def main():
    data = load(COEFFICIENTS)
    water = next(row for row in load(COMPONENTS)["components"] if row["id"] == "water")
    generator = str(Path(__file__).resolve().relative_to(ROOT))
    with localcontext() as context:
        context.prec = 70
        states = [
            state(D(t), D(p), data, water["constants"]["molar_mass_kg_per_mol"])
            for t, p in STATES
        ]
    fixture = {
        "schema": "neutral-co2-standard-reference-v1",
        "method": "Python 3 standard-library Decimal (70 digits), direct source formulas, pressure quadrature and five-point T derivatives at fixed total pressure",
        "temperature_step_k": float(DT),
        "sha256": {
            path: hashlib.sha256((ROOT / path).read_bytes()).hexdigest()
            for path in [COEFFICIENTS, COMPONENTS, generator]
        },
        "states": states,
    }
    print(json.dumps(fixture, indent=2, default=float))


if __name__ == "__main__":
    main()
