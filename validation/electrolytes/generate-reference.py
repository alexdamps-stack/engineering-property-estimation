#!/usr/bin/env python3
"""Reproduce the #285 fixture using only Python's standard library."""

import argparse
import hashlib
import json
from decimal import Decimal as D, localcontext
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INPUT = ROOT / "validation/electrolytes/inputs-v1.json"
FIXTURE = ROOT / "validation/fixtures/aqueous-electrolytes-v1.json"
PRECISION = 50

CHARGES = {"hydrogen-ion": 1, "hydroxide": -1, "carbonate": -2,
           "bicarbonate": -1, "sodium-ion": 1, "chloride": -1}
ATOMS = {
    "water": {"H": 2, "O": 1},
    "hydrogen-ion": {"H": 1},
    "hydroxide": {"H": 1, "O": 1},
    "carbon-dioxide": {"C": 1, "O": 2},
    "bicarbonate": {"H": 1, "C": 1, "O": 3},
    "carbonate": {"C": 1, "O": 3},
    "sodium-ion": {"Na": 1},
    "chloride": {"Cl": 1},
    "sodium-bicarbonate": {"Na": 1, "H": 1, "C": 1, "O": 3},
    "sodium-carbonate": {"Na": 2, "C": 1, "O": 3},
    "sodium-chloride": {"Na": 1, "Cl": 1},
}
REACTIONS = {
    "water-dissociation": {"water": -1, "hydrogen-ion": 1, "hydroxide": 1},
    "bicarbonate-association": {"carbonate": -1, "hydrogen-ion": -1, "bicarbonate": 1},
    "carbon-dioxide-association": {
        "carbonate": -1, "hydrogen-ion": -2, "carbon-dioxide": 1, "water": 1,
    },
}


def water_a_phi(model):
    """Evaluate the molal Debye–Hückel slope in Chen et al. (1982), Eq. 29."""
    t, t0 = model["temperature_k"], model["water_a_phi_reference_temperature_k"]
    a, b, c, d, e, f = model["water_a_phi_coefficients"]
    dt = t - t0
    ratio = t / t0
    return (a * (ratio - 1).exp() + b * (2 * (ratio - 1)).exp() + c * ratio.ln()
            + dt * (d + e * (t + t0)) + f / ratio)


def nacl(molality, mw, model):
    """Differentiate the scalar binary potential along the electroneutral line."""
    s = molality * mw / (1 + 2 * molality * mw)
    if s == 0:
        return {
            "ge_over_rt": 0, "ln_water_activity": 0, "water_activity": 1,
            "ln_mean_ionic_activity_coefficient_molal": 0,
            "mean_ionic_activity_coefficient_molal": 1, "osmotic_coefficient": None,
        }

    alpha = model["alpha"]
    tau_sw, tau_ws = model["tau_salt_to_water"], model["tau_water_to_salt"]
    g_sw, g_ws = (-alpha * tau_sw).exp(), (-alpha * tau_ws).exp()
    rho = model["rho"]
    ax = water_a_phi(model) / mw.sqrt()

    def potential(ion_fraction):
        xw = 1 - 2 * ion_fraction
        # Two ionic neighbors per solvent cell, one counterion per ion cell.
        water_cell = xw * 2 * ion_fraction * g_sw * tau_sw / (xw + 2 * ion_fraction * g_sw)
        ion_cells = 2 * ion_fraction * xw * g_ws * tau_ws / (ion_fraction + xw * g_ws)
        dilution_shift = 2 * ion_fraction * (g_sw * tau_sw + tau_ws)
        pdh = -4 * ax * ion_fraction / rho * (1 + rho * ion_fraction.sqrt()).ln()
        return water_cell + ion_cells - dilution_shift + pdh

    h = min(D("1e-8"), s / 10000)
    slope = (potential(s - 2*h) - 8*potential(s - h) +
             8*potential(s + h) - potential(s + 2*h)) / (12*h)
    ge = potential(s)
    ln_xw = (1 - 2*s).ln()
    ln_aw = ln_xw + ge - s*slope
    ln_gamma_m = ln_xw + ge + (D("0.5") - s)*slope
    return {
        "ge_over_rt": ge,
        "ln_water_activity": ln_aw,
        "water_activity": ln_aw.exp(),
        "ln_mean_ionic_activity_coefficient_molal": ln_gamma_m,
        "mean_ionic_activity_coefficient_molal": ln_gamma_m.exp(),
        "osmotic_coefficient": -ln_aw / (2 * mw * molality),
    }


def elements(amounts):
    return {
        element: sum(amount * ATOMS[name].get(element, 0) for name, amount in amounts.items())
        for element in ("H", "O", "C", "Na", "Cl")
    }


def carbonate(case, model, mw):
    """Eliminate carbon and water balances before bisecting in activity pH."""
    feed = {"water": model["initial_water_kg"] / mw, **case["feed_mol"]}
    totals = elements(feed)
    ct = totals["C"]
    alkalinity = totals["Na"] - totals["Cl"]
    aw = D(model["water_activity"])
    equilibrium = {name: D(10) ** value for name, value in model["log10_k"].items()}

    def state(ph):
        hydrogen = D(10) ** -ph
        hydroxide = equilibrium["water-dissociation"] * aw / hydrogen
        weight_bicarbonate = equilibrium["bicarbonate-association"] * hydrogen
        weight_co2 = equilibrium["carbon-dioxide-association"] * hydrogen**2 / aw
        carbonate_moles = ct / (1 + weight_bicarbonate + weight_co2)
        bicarbonate_moles = weight_bicarbonate * carbonate_moles
        dissolved_co2 = weight_co2 * carbonate_moles
        # Oxygen conservation with n(OH-) = m(OH-) * n(water) * M_w.
        water = (feed["water"] - feed.get("carbon-dioxide", 0) + dissolved_co2) / (1 + hydroxide * mw)
        water_kg = water * mw
        return {
            "water": water, "hydrogen-ion": hydrogen * water_kg,
            "hydroxide": hydroxide * water_kg, "carbon-dioxide": dissolved_co2,
            "bicarbonate": bicarbonate_moles, "carbonate": carbonate_moles,
            "sodium-ion": totals["Na"], "chloride": totals["Cl"],
        }

    def charge(amounts):
        return sum(z * amounts[name] for name, z in CHARGES.items())

    lo, hi = D(-2), D(16)
    if not charge(state(lo)) > 0 > charge(state(hi)):
        raise ValueError(f"{case['id']}: pH bracket does not enclose electroneutrality")
    for _ in range(145):
        middle = (lo + hi) / 2
        if charge(state(middle)) > 0:
            lo = middle
        else:
            hi = middle

    ph = (lo + hi) / 2
    species = state(ph)
    water_kg = species["water"] * mw
    molalities = {name: amount / water_kg for name, amount in species.items() if name != "water"}
    activities = {"water": aw, **molalities}
    material = elements(species)
    residuals = [material[element] - target for element, target in totals.items()]
    residuals.append(charge(species))
    for name, stoichiometry in REACTIONS.items():
        ln_q = sum(nu * activities[species_id].ln() for species_id, nu in stoichiometry.items())
        residuals.append(ln_q - equilibrium[name].ln())
    if any(abs(residual) > D("1e-35") for residual in residuals):
        raise ValueError(f"{case['id']}: independent reference failed its closure check")
    return {
        **case, "initial_water_kg": model["initial_water_kg"],
        "element_feed_totals_mol": totals, "total_inorganic_carbon_mol": ct,
        "total_alkalinity_equivalents": alkalinity,
        "expected": {
            "species_mol": species, "solvent_water_kg": water_kg, "ph": ph,
            "solute_molality_mol_per_kg_water": molalities,
        },
    }


def fixture(inputs):
    mw = inputs["water_molar_mass_kg_per_mol"]
    salt = inputs["matched_nacl"]
    carbonate_model = inputs["matched_carbonate"]
    return {
        "schema": "aqueous-electrolytes-v1",
        "generator": {
            "method": "Python stdlib Decimal, binary excess Gibbs differentiation and scalar pH bisection",
            "python_version_tested": "3.14.4",
            "decimal_precision": PRECISION,
        },
        "input_sha256": {
            path.relative_to(ROOT).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in (INPUT, Path(__file__).resolve())
        },
        "water_molar_mass_kg_per_mol": mw,
        "tolerances": inputs["tolerances"],
        "matched_nacl": {
            "formulation": "chen-evans-1986-binary-pdh-local-composition",
            "parameters": {
                **{k: v for k, v in salt.items() if k != "molality_mol_per_kg_water"},
                "a_phi_molal": water_a_phi(salt),
            },
            "cases": [
                {"molality_mol_per_kg_water": m, "expected": nacl(m, mw, salt)}
                for m in salt["molality_mol_per_kg_water"]
            ],
        },
        "matched_carbonate": {
            "formulation": "closed-carbonate-ideal-dilute-unit-water-activity",
            "temperature_k": carbonate_model["temperature_k"],
            "pressure_pa": carbonate_model["pressure_pa"],
            "water_activity": carbonate_model["water_activity"],
            "reactions": {
                name: {"stoichiometry": nu, "log10_k": carbonate_model["log10_k"][name]}
                for name, nu in REACTIONS.items()
            },
            "cases": [carbonate(case, carbonate_model, mw) for case in carbonate_model["cases"]],
        },
        "observed_nacl": inputs["observed_nacl"],
    }


def compare_observations(inputs):
    """Compare the frozen independent binary model with each held-out series."""
    failed = False
    for name, series in inputs["observed_nacl"]["source_series"].items():
        prop = series["columns"][1]
        atol, rtol = inputs["tolerances"][f"observed_nacl_{prop}"]
        rows = []
        for molality, observed, *_uncertainty in series["rows"]:
            predicted = nacl(molality, inputs["water_molar_mass_kg_per_mol"], inputs["matched_nacl"])[prop]
            error = abs(predicted - observed)
            rows.append((error, molality, error <= atol + rtol * abs(observed)))
            if not rows[-1][-1]:
                print(f"FAIL {name} m={molality}: observed={observed}, predicted={predicted:.8g}")
        count = sum(passed for _, _, passed in rows)
        max_error, max_error_m, _ = max(rows)
        print(f"{name}: {count}/{len(rows)} passed, max absolute error {max_error:.6g} at m={max_error_m}")
        failed |= count != len(rows)
    return int(failed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--check", action="store_true", help="verify the committed fixture")
    action.add_argument("--output", type=Path, help="write a proposed fixture")
    action.add_argument("--compare-observations", action="store_true",
                        help="assess the frozen independent NaCl model against observations")
    args = parser.parse_args()
    inputs = json.loads(INPUT.read_text(encoding="utf-8"), parse_float=D)
    with localcontext() as context:
        context.prec = PRECISION
        if args.compare_observations:
            return compare_observations(inputs)
        candidate = fixture(inputs)
    result = (json.dumps(candidate, default=float, indent=2, allow_nan=False) + "\n").encode()
    if args.check:
        if result != FIXTURE.read_bytes():
            raise SystemExit(f"{FIXTURE.relative_to(ROOT)} differs from the independent calculation")
        print("PASS: 7 matched NaCl, 5 matched carbonate and 14 measured NaCl rows reproduced")
    else:
        args.output.write_bytes(result)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
