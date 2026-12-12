#!/usr/bin/env python3
"""Reproduce the bounded reactive CO2-water PH implementation reference."""

import argparse
import hashlib
import json
from decimal import Decimal as D, localcontext
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / "validation/fixtures/reactive-co2-water-ph-v1.json"
COMPONENTS = ROOT / "data/source-extracts/components.provisional.json"
SATURATION = ROOT / "data/source-extracts/liquid-nrtl.provisional.json"
PRECISION = 60
ROOT_ATOL = D("1e-37")
CHECK_ATOL = D("1e-28")
PRESSURE = D(101325)
T_MIN, T_MAX, T_REF = D(288), D(313), D("298.15")
R = D("8.31446261815324")
HENRY_CONCENTRATION = D("0.00033")
REFERENCE_WATER_DENSITY = D("997.0474")
HENRY_SLOPE = D(2300)
WATER, CO2 = "water", "carbon-dioxide"
H, OH, BICARBONATE, CARBONATE = "hydrogen-ion", "hydroxide", "bicarbonate", "carbonate"
APPARENT = (WATER, CO2)
TRUE = (WATER, CO2, H, OH, BICARBONATE, CARBONATE)

# PHREEQC database reaction directions and A1..A6 coefficients. The database
# omits the zero A6 terms. Use the analytical fits directly, including at T_REF.
REACTIONS = {
    "water-dissociation": (
        {WATER: -1, H: 1, OH: 1},
        "-283.971 -0.05069842 13323.0 102.24447 -1119669.0 0",
    ),
    "bicarbonate-association": (
        {CARBONATE: -1, H: -1, BICARBONATE: 1},
        "107.8871 0.03252849 -5151.79 -38.92561 563713.9 0",
    ),
    "carbon-dioxide-association": (
        {CARBONATE: -1, H: -2, CO2: 1, WATER: 1},
        "464.1965 0.09344813 -26986.16 -165.75951 2248628.9 0",
    ),
}

# Declared before any Rust comparison. The resolved split cases have minor
# phase fractions about 1e-8. These budgets resolve them on a one-mol basis.
BUDGETS = {
    "temperature_k": {"atol": 2e-7, "rtol": 0, "unit": "K"},
    "vapor_fraction_apparent_molar": {"atol": 1e-9, "rtol": 0, "unit": "1"},
    "apparent_phase_amount": {"atol": 1e-9, "rtol": 1e-8, "unit": "mol"},
    "liquid_true_water_mol": {"atol": 1e-9, "rtol": 2e-7, "unit": "mol"},
    "liquid_true_species_mol": {"atol": 1e-12, "rtol": 2e-7, "unit": "mol"},
    "liquid_ph": {"atol": 2e-7, "rtol": 0, "unit": "1"},
    "phase_enthalpy_j": {"atol": 2e-5, "rtol": 1e-8, "unit": "J"},
    "total_enthalpy_j_per_mol_apparent_feed": {"atol": 2e-5, "rtol": 1e-8, "unit": "J/mol"},
    "element_balance": {"atol": 1e-9, "rtol": 1e-9, "unit": "mol"},
    "charge_balance": {"atol": 1e-12, "rtol": 0, "unit": "equivalents"},
    "ln_mass_action_residual": {"atol": 1e-8, "rtol": 0, "unit": "1"},
}


def load_input(path):
    data = path.read_bytes()
    parsed = json.loads(data, parse_float=D)
    return parsed, {
        "path": path.relative_to(ROOT).as_posix(),
        "version": parsed["version"],
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def bracketed_root(residual, low, high):
    """Solve an increasing scalar residual by the safeguarded Illinois method."""
    left, right = residual(low), residual(high)
    if not left <= 0 <= right:
        raise ValueError(f"unbracketed reference root: {left}, {right}")
    if left == 0:
        return low
    if right == 0:
        return high
    previous_side = None
    for iteration in range(240):
        middle = (low * right - high * left) / (right - left)
        if iteration % 8 == 7 or not low < middle < high:
            middle = (low + high) / 2
        at_middle = residual(middle)
        if at_middle == 0 or high - low <= ROOT_ATOL:
            return middle
        if at_middle < 0:
            low, left = middle, at_middle
            if previous_side == "low":
                right /= 2
            previous_side = "low"
        else:
            high, right = middle, at_middle
            if previous_side == "high":
                left /= 2
            previous_side = "high"
    raise ValueError("reference root did not converge")


def nasa_sensible_enthalpy(temperature, coefficients):
    return R * sum(
        coefficient * (temperature**power - T_REF**power) / power
        for power, coefficient in enumerate(coefficients[:5], start=1)
    )


def water_saturation(temperature, ancillary):
    tc = ancillary["reducing_temperature_K"]
    theta = 1 - temperature / tc
    terms = list(zip(ancillary["n"], ancillary["t"], strict=True))
    theta_sum = sum(n * theta**exponent for n, exponent in terms)
    derivative = -sum(n * exponent * theta ** (exponent - 1) for n, exponent in terms) / tc
    ln_p_ratio = tc * theta_sum / temperature
    d_ln_p_dt = tc / temperature * (derivative - theta_sum / temperature)
    return ancillary["reducing_value"] * ln_p_ratio.exp(), d_ln_p_dt


def reaction_constant_and_enthalpy(temperature, coefficients):
    a1, a2, a3, a4, a5, a6 = map(D, coefficients.split())
    log_k = a1 + a2 * temperature + a3 / temperature + a4 * temperature.log10()
    log_k += a5 / temperature**2 + a6 * temperature**2
    derivative = a2 - a3 / temperature**2 + a4 / (temperature * D(10).ln())
    derivative += -2 * a5 / temperature**3 + 2 * a6 * temperature
    return D(10) ** log_k, R * temperature**2 * D(10).ln() * derivative


def aqueous_state(molecular_co2, constants, water_mass):
    """Close charge per kg of true solvent at prescribed molecular CO2 molality."""
    kw, kb, kc = constants

    def at_hydrogen(hydrogen):
        # All three anions from mass action are proportional to a_w at fixed
        # hydrogen and CO2. Infer a_w from electroneutrality first.
        unscaled_carbonate = molecular_co2 / (kc * hydrogen**2)
        unscaled_bicarbonate = kb * hydrogen * unscaled_carbonate
        unscaled_hydroxide = kw / hydrogen
        aw = hydrogen / (unscaled_hydroxide + unscaled_bicarbonate + 2 * unscaled_carbonate)
        solutes = {
            CO2: molecular_co2,
            H: hydrogen,
            OH: aw * unscaled_hydroxide,
            BICARBONATE: aw * unscaled_bicarbonate,
            CARBONATE: aw * unscaled_carbonate,
        }
        return solutes, aw

    def solvent_activity_balance(hydrogen):
        solutes, aw = at_hydrogen(hydrogen)
        return aw.ln() + water_mass * sum(solutes.values())

    hydrogen = bracketed_root(solvent_activity_balance, D("1e-12"), D("0.01"))
    solutes, aw = at_hydrogen(hydrogen)
    true = {WATER: 1 / water_mass, **solutes}
    apparent = {
        WATER: true[WATER] + true[OH] + true[BICARBONATE] + true[CARBONATE],
        CO2: true[CO2] + true[BICARBONATE] + true[CARBONATE],
    }
    return true, apparent, aw


class Isotherm:
    """Saturation endpoints and caloric standards at one T and the fixed P."""

    def __init__(self, temperature, water_mass, ancillary, nasa):
        self.temperature = temperature
        self.water_mass = water_mass
        self.p_sat, d_ln_p_sat_dt = water_saturation(temperature, ancillary)
        self.solubility = (HENRY_CONCENTRATION / REFERENCE_WATER_DENSITY) * (
            HENRY_SLOPE * (1 / temperature - 1 / T_REF)
        ).exp()
        reaction_data = [
            reaction_constant_and_enthalpy(temperature, coeff) for _, coeff in REACTIONS.values()
        ]
        self.constants, reaction_enthalpy = zip(*reaction_data, strict=True)
        self.gas_standard = {
            species: nasa_sensible_enthalpy(temperature, nasa[species]) for species in APPARENT
        }
        self.liquid_standard = {
            WATER: self.gas_standard[WATER] - R * temperature**2 * d_ln_p_sat_dt,
            CO2: self.gas_standard[CO2] - R * HENRY_SLOPE,
            H: D(0),
        }
        water_dissociation, bicarbonate_association, co2_association = reaction_enthalpy
        self.liquid_standard[OH] = self.liquid_standard[WATER] + water_dissociation
        self.liquid_standard[CARBONATE] = (
            self.liquid_standard[CO2] + self.liquid_standard[WATER] - co2_association
        )
        self.liquid_standard[BICARBONATE] = self.liquid_standard[CARBONATE] + bicarbonate_association

        def pressure_balance(molecular_co2):
            _, _, aw = self.aqueous(molecular_co2)
            return molecular_co2 / self.solubility + aw * self.p_sat - PRESSURE

        self.saturated_molecular_co2 = bracketed_root(pressure_balance, D(0), PRESSURE * self.solubility)
        self.saturated = self.aqueous(self.saturated_molecular_co2)
        _, liquid, aw = self.saturated
        self.bubble = liquid[CO2] / sum(liquid.values())
        self.dew_water = aw * self.p_sat / PRESSURE
        self.dew = 1 - self.dew_water

    def aqueous(self, molecular_co2):
        return aqueous_state(molecular_co2, self.constants, self.water_mass)

    def state(self, feed):
        total = sum(feed.values())
        z_co2 = feed[CO2] / total
        vapor, liquid_apparent = {key: D(0) for key in APPARENT}, {key: D(0) for key in APPARENT}
        liquid_true = {key: D(0) for key in TRUE}
        aw, ph = None, None
        if z_co2 >= self.dew:
            phase = "vapor-only"
            vapor = feed.copy()
        else:
            if z_co2 <= self.bubble:
                phase = "liquid-only"

                def inventory_balance(molecular_co2):
                    _, apparent, _ = self.aqueous(molecular_co2)
                    return apparent[CO2] - apparent[WATER] * feed[CO2] / feed[WATER]

                molecular_co2 = bracketed_root(
                    inventory_balance, D(0), self.saturated_molecular_co2 * D("1.01")
                )
                true_per_kg, apparent_per_kg, aw = self.aqueous(molecular_co2)
                water_kg = feed[WATER] / apparent_per_kg[WATER]
            else:
                phase = "two-phase"
                vapor_total = total * (z_co2 - self.bubble) / (self.dew - self.bubble)
                liquid_total = total * (self.dew - z_co2) / (self.dew - self.bubble)
                vapor = {WATER: vapor_total * self.dew_water, CO2: vapor_total * self.dew}
                true_per_kg, apparent_per_kg, aw = self.saturated
                water_kg = liquid_total / sum(apparent_per_kg.values())
            liquid_apparent = {species: amount * water_kg for species, amount in apparent_per_kg.items()}
            liquid_true = {species: amount * water_kg for species, amount in true_per_kg.items()}
            ph = -true_per_kg[H].log10()

        liquid_h = sum(amount * self.liquid_standard[species] for species, amount in liquid_true.items())
        vapor_h = sum(amount * self.gas_standard[species] for species, amount in vapor.items())
        self.verify(feed, phase, vapor, liquid_apparent, liquid_true, aw)
        return {
            "temperature_k": self.temperature,
            "phase": phase,
            "vapor_fraction_apparent_molar": sum(vapor.values()) / total,
            "liquid_apparent_mol": liquid_apparent,
            "vapor_apparent_mol": vapor,
            "liquid_true_species_mol": {"aqueous:" + species: amount for species, amount in liquid_true.items()},
            "liquid_ph": ph,
            "liquid_enthalpy_j": liquid_h,
            "vapor_enthalpy_j": vapor_h,
            "total_enthalpy_j_per_mol_apparent_feed": (liquid_h + vapor_h) / total,
        }

    def verify(self, feed, phase, vapor, apparent, true, aw):
        d_vapor = sum(vapor.values())
        residuals = [apparent[s] + vapor[s] - feed[s] for s in APPARENT]
        if aw is not None:
            water_kg = true[WATER] * self.water_mass
            m = {species: true[species] / water_kg for species in TRUE if species != WATER}
            residuals.extend((
                true[CO2] + true[BICARBONATE] + true[CARBONATE] + vapor[CO2] - feed[CO2],
                true[WATER] + true[OH] + 2 * true[CO2] + 3 * (true[BICARBONATE] + true[CARBONATE])
                + vapor[WATER] + 2 * vapor[CO2] - feed[WATER] - 2 * feed[CO2],
                2 * true[WATER] + true[H] + true[OH] + true[BICARBONATE]
                + 2 * vapor[WATER] - 2 * feed[WATER],
                true[H] - true[OH] - true[BICARBONATE] - 2 * true[CARBONATE],
                aw.ln() + self.water_mass * sum(m.values()),
            ))
            for (stoichiometry, _), k in zip(REACTIONS.values(), self.constants, strict=True):
                activities = {WATER: aw, **m}
                if all(activities[species] > 0 for species in stoichiometry):
                    residuals.append(
                        sum(nu * activities[species].ln() for species, nu in stoichiometry.items()) - k.ln()
                    )
            inferred_p_co2 = m[CO2] / self.solubility
            inferred_p_water = aw * self.p_sat
            if phase == "two-phase":
                residuals.extend((
                    inferred_p_co2 - PRESSURE * vapor[CO2] / d_vapor,
                    inferred_p_water - PRESSURE * vapor[WATER] / d_vapor,
                ))
            elif inferred_p_co2 + inferred_p_water > PRESSURE + CHECK_ATOL:
                raise ValueError("homogeneous liquid fails bubble check")
        elif PRESSURE * vapor[WATER] / d_vapor > PRESSURE * self.dew_water + CHECK_ATOL:
            raise ValueError("homogeneous vapor fails dew check")
        if any(abs(residual) > CHECK_ATOL for residual in residuals):
            raise ValueError(f"reference closure failure: {residuals}")
        if min(*vapor.values(), *apparent.values(), *true.values()) < 0:
            raise ValueError("negative species inventory")


def build_fixture():
    components, component_input = load_input(COMPONENTS)
    saturation, saturation_input = load_input(SATURATION)
    component_input["upstream_sources"] = components["sources"]
    water_input = next(row for row in saturation["pure_liquid"] if row["id"] == WATER)
    ancillary = water_input["vapor_pressure"]
    saturation_input["upstream_source"] = next(
        row for row in saturation["sources"] if row["id"] == water_input["source"]
    )
    if (
        ancillary["form"] != "pV"
        or not ancillary["using_tau_r"]
        or not ancillary["temperature_range_K"][0] <= T_MIN <= T_MAX <= ancillary["temperature_range_K"][1]
    ):
        raise ValueError("unexpected saturation ancillary")
    selected = {row["id"]: row for row in components["components"] if row["id"] in APPARENT}
    water_mass = selected[WATER]["constants"]["molar_mass_kg_per_mol"]
    nasa = {}
    for species, row in selected.items():
        gas = row["ideal_gas"]
        low, high, _ = gas["temperature_breaks_K"]
        if gas["correlation"] != "NASA7" or not low <= T_MIN <= T_REF <= T_MAX <= high:
            raise ValueError(f"{species}: unexpected NASA7 interval")
        nasa[species] = gas["coefficients"][0]

    def isotherm(temperature):
        return Isotherm(temperature, water_mass, ancillary, nasa)

    def make_feed(z_co2, total):
        return {WATER: total * (1 - z_co2), CO2: total * z_co2}

    lower, upper = isotherm(T_MIN), isotherm(T_MAX)
    near_bubble, near_dew = isotherm(D("292.4")), isotherm(D("308.8"))
    edge_offset = D("1e-8")
    feed_resolution = D("1e-15")
    enthalpy_key = "total_enthalpy_j_per_mol_apparent_feed"

    def shifted(edge, shift):
        return (edge + shift).quantize(feed_resolution)

    rows = (
        ("pure-water-lower-temperature", lower, D(0), D(1), "liquid-only"),
        ("liquid-interior", isotherm(D("303.25")), D("0.0002"), D(1), "liquid-only"),
        ("bubble-incipient-vapor", lower, lower.bubble, D(1), "liquid-only"),
        ("bubble-liquid-side", near_bubble, shifted(near_bubble.bubble, -edge_offset), D(1), "liquid-only"),
        ("bubble-two-phase-side", near_bubble, shifted(near_bubble.bubble, edge_offset), D(1), "two-phase"),
        ("two-phase-interior", isotherm(D("298.15")), D("0.62"), D("4.25"), "two-phase"),
        ("dew-two-phase-side", near_dew, shifted(near_dew.dew, -edge_offset), D(1), "two-phase"),
        ("dew-vapor-side", near_dew, shifted(near_dew.dew, edge_offset), D(1), "vapor-only"),
        ("dew-incipient-liquid", upper, upper.dew, D(1), "vapor-only"),
        ("vapor-interior", isotherm(D("296.6")), D("0.99"), D(1), "vapor-only"),
        ("pure-co2-upper-temperature", upper, D(1), D(1), "vapor-only"),
    )
    cases = []
    for case_id, prescribed, z_co2, total, expected_phase in rows:
        feed = make_feed(z_co2, total)
        target = prescribed.state(feed)[enthalpy_key]

        def thermal_balance(temperature):
            return isotherm(temperature).state(feed)[enthalpy_key] - target

        temperature = bracketed_root(thermal_balance, T_MIN, T_MAX)
        expected = isotherm(temperature).state(feed)
        if abs(temperature - prescribed.temperature) > CHECK_ATOL or abs(expected[enthalpy_key] - target) > CHECK_ATOL:
            raise ValueError(f"{case_id}: PH inversion did not recover the independent TP point")
        if expected["phase"] != expected_phase:
            raise ValueError(f"{case_id}: phase classification changed")
        cases.append({
            "id": case_id,
            "pressure_pa": PRESSURE,
            "feed_apparent_mol": feed,
            "target_enthalpy_j_per_mol_apparent_feed": target,
            "expected": expected,
        })

    failure_feed = make_feed(D("0.62"), D(1))
    bracket = [isotherm_at_end.state(failure_feed)[enthalpy_key] for isotherm_at_end in (lower, upper)]
    failure_cases = [
        {
            "id": case_id,
            "pressure_pa": PRESSURE,
            "feed_apparent_mol": failure_feed,
            "target_enthalpy_j_per_mol_apparent_feed": target,
            "equilibrium_enthalpy_bracket_j_per_mol_apparent_feed": bracket,
            "expected_error": "outside-enthalpy-bracket",
        }
        for case_id, target in (
            ("enthalpy-below-bracket", bracket[0] - 100),
            ("enthalpy-above-bracket", bracket[1] + 100),
        )
    ]
    return {
        "schema": "reactive-co2-water-ph-v1",
        "qualification_scope": "Formulation-matched numerical implementation verification for the bounded salt-free CO2-water model.",
        "limitations": "Experimental accuracy, general electrolyte systems and MEA chemistry are outside scope.",
        "generator": {
            "path": Path(__file__).resolve().relative_to(ROOT).as_posix(),
            "sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
            "python_version_used": "3.14.4",
            "decimal_precision": PRECISION,
            "method": "Python standard-library Decimal. Charge balance at fixed molecular CO2 molality and unit true solvent mass, followed by scalar saturation and apparent-inventory roots, an apparent-mole lever rule, and bracketed thermal inversion.",
        },
        "inputs": {
            "components": component_input,
            "water_saturation": saturation_input,
            "phreeqc_analytical": {
                "source_url": "https://raw.githubusercontent.com/phreeqc-dev/phreeqc/f62e3c2a2fc9422b7403083cfd47be27dd0a28fe/database/phreeqc.dat",
                "sha256": "0592c844d546bb076c842b31d9b31ef0b8d30d09f1712738cbe4258269c756e5",
                "source_terms": "USGS PHREEQC database. The fixture retains factual numerical parameters and reaction stoichiometry.",
                "analytic_rows_verified_at_lines": [168, 182, 189],
                "log10_k": "A1 + A2*T + A3/T + A4*log10(T) + A5/T^2 + A6*T^2, T in K. Source rows omit the final zero. Use the analytical value at every temperature.",
                "reactions": {
                    name: {
                        "stoichiometry": {"aqueous:" + species: coefficient for species, coefficient in nu.items()},
                        "coefficients_a1_through_a6": [D(coefficient) for coefficient in coefficients.split()],
                    }
                    for name, (nu, coefficients) in REACTIONS.items()
                },
            },
        },
        "formulation": {
            "temperature_interval_k_inclusive": [T_MIN, T_MAX],
            "pressure_pa_exact": PRESSURE,
            "molar_gas_constant_j_per_mol_k": R,
            "water_molar_mass_kg_per_mol": water_mass,
            "caloric_reference_temperature_k": T_REF,
            "volumetric_co2_solubility_at_reference_mol_per_m3_pa": HENRY_CONCENTRATION,
            "reference_water_density_kg_per_m3": REFERENCE_WATER_DENSITY,
            "co2_solubility_inverse_temperature_coefficient_k": HENRY_SLOPE,
            "co2_solubility_provenance": "Bounded milestone #286 formulation specification. The 298.15 K volumetric coefficient and density carry over from the fixed-water-activity TP reference.",
            "solubility": "S_m=(0.00033/997.0474)*exp(2300*(1/T-1/298.15)) mol/kg/Pa for CO2*. The model uses the effective molecular pool and omits pressure corrections and separate hydration.",
            "activities": "Solute activities are molality divided by 1 mol/kg. ln(a_w)=-M_w*sum(m_i) over all solutes. Molalities use current true solvent mass.",
            "phase_equilibrium": "Molecular ideal vapor with p_w=a_w*p_sat and p_CO2=m_CO2/S_m. The water ancillary and its slope are evaluated from the pinned CoolProp pV equation.",
            "enthalpy": "Vapor ideal sensible enthalpy from NASA7 heat capacity integrated from 298.15 K. Liquid H2O and CO2* standards derive from their transfer relations and the ionic standards from RT^2*d(ln K)/dT, with h_H+=0. Activity terms contribute zero at fixed true composition.",
            "amounts": "All feed and phase amounts are extensive mol. Liquid apparent water is O-2C and apparent CO2 is total C, in mol of atoms. Vapor apparent amounts are molecular. An incipient phase has zero amounts and zero enthalpy.",
            "enthalpy_units": "Phase enthalpies are extensive J. The total and PH target are J per mol of apparent feed.",
            "ph": "Negative log10 of the dimensionless H+ activity. Null with absent liquid.",
        },
        "case_design": {
            "target_construction": "Each PH target is an independently calculated equilibrium enthalpy at the specified reference temperature. The inverse then recovers the expected state on [288, 313] K.",
            "incipient_cases": "The bubble case uses the exact Decimal bubble composition at 288 K and the dew case the exact Decimal dew composition at 313 K. These ideal endpoints omit the zero phase. Composition and enthalpy serialize as binary64 JSON numbers, so phase and thermal endpoint comparisons need to account for roundoff.",
            "near_edge_feed_co2_mole_fraction_offset": edge_offset,
            "near_edge_feed_co2_mole_fraction_rounding": feed_resolution,
            "outside_bracket_cases": "Targets are 100 J/mol beyond the two endpoint enthalpies of the same two-phase feed.",
        },
        "comparison_budget_rule": "abs(actual - expected) <= atol + rtol*abs(expected). Labels and null pH match exactly.",
        "comparison_budget_basis": "Fixed before the Rust comparison. Apparent amounts, true water and phase enthalpies allow propagation of temperature-root error while resolving roughly 1e-8 minor-phase fractions. True solute and pH budgets follow the existing carbonate benchmark, with distinct elemental and reaction closure budgets.",
        "comparison_budgets": BUDGETS,
        "cases": cases,
        "failure_cases": failure_cases,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--check", action="store_true", help="verify the fixture byte for byte")
    action.add_argument("--output", type=Path, help="write a proposed fixture")
    args = parser.parse_args()
    with localcontext() as context:
        context.prec = PRECISION
        fixture = build_fixture()
    result = (json.dumps(fixture, default=float, indent=2, allow_nan=False) + "\n").encode("utf-8")
    if args.check:
        if result != FIXTURE.read_bytes():
            raise SystemExit(f"{FIXTURE.relative_to(ROOT)} differs from the independent calculation")
        print(f"PASS: {len(fixture['cases'])} PH states and {len(fixture['failure_cases'])} out-of-bracket cases reproduced")
    else:
        args.output.write_bytes(result)


if __name__ == "__main__":
    main()
