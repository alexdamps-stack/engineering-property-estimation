#!/usr/bin/env python3
"""Reproduce the fixed-state ideal reactive CO2-water TP reference fixture."""

import argparse
import hashlib
import json
from decimal import Decimal as D, localcontext
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
CATALOG = ROOT / "data/source-extracts/aqueous-speciation-v1.json"
FIXTURE = ROOT / "validation/fixtures/reactive-co2-water-v1.json"
PRECISION = 60
CHECK_ATOL = D("1e-48")
TEMPERATURE = D("298.15")
PRESSURE = D("101325")
WATER_SATURATION = D("3169.8")
CO2_CONCENTRATION_PER_PA = D("0.00033")  # mol/m³ per Pa
REFERENCE_WATER_DENSITY = D("997.0474")  # kg/m³
WATER = "water"
CO2 = "carbon-dioxide"
H = "hydrogen-ion"
OH = "hydroxide"
BICARBONATE = "bicarbonate"
CARBONATE = "carbonate"
SOLUTES = (CO2, H, OH, BICARBONATE, CARBONATE)


def bisect(residual, low, high):
    """Find a zero of a strictly increasing residual."""
    at_low, at_high = residual(low), residual(high)
    if not at_low <= 0 <= at_high:
        raise ValueError(f"unbracketed reference root: {at_low}, {at_high}")
    if at_low == 0:
        return low
    if at_high == 0:
        return high
    while True:
        middle = (low + high) / 2
        if middle in (low, high):
            return min((low, high), key=lambda point: abs(residual(point)))
        if residual(middle) < 0:
            low = middle
        else:
            high = middle


def aqueous_molalities(hydrogen, molecular_co2, kw, kb, kc):
    """Apply the catalog's three mass-action equations with water activity 1."""
    carbonate = molecular_co2 / (kc * hydrogen**2)
    return {
        CO2: molecular_co2,
        H: hydrogen,
        OH: kw / hydrogen,
        BICARBONATE: kb * hydrogen * carbonate,
        CARBONATE: carbonate,
    }


def apparent_per_kg(molalities, water_molar_mass):
    """Use C for apparent CO2 and O - 2 C for apparent water."""
    return {
        WATER: 1 / water_molar_mass + sum(molalities[s] for s in (OH, BICARBONATE, CARBONATE)),
        CO2: sum(molalities[s] for s in (CO2, BICARBONATE, CARBONATE)),
    }


def verify(feed, liquid, gas, molalities, catalog, water_molar_mass, reactions, k):
    """Check all closed inventories against the catalog and active reactions."""
    species = {row["id"]: row for row in catalog["species"]}
    mappings = {row["id"]: row for row in catalog["feed_mappings"]}
    residuals = {}
    for element in ("C", "H", "O"):
        inlet = sum(feed[s] * mappings[s]["elements"].get(element, 0) for s in feed)
        outlet = sum(gas[s] * mappings[s]["elements"].get(element, 0) for s in gas)
        outlet += sum(n * species[s]["elements"].get(element, 0) for s, n in liquid.items())
        residuals[f"{element}_mol"] = outlet - inlet
    residuals["charge_equivalents"] = sum(n * species[s]["charge"] for s, n in liquid.items())
    if molalities is not None:
        activities = {"aqueous:water": D(1)}
        for solute, molality in molalities.items():
            activities["aqueous:" + solute] = molality
            residuals[f"{solute}_molality_mol_per_kg_water"] = (
                liquid["aqueous:" + solute] / (liquid["aqueous:water"] * water_molar_mass)
                - molality
            )
        for name, reaction in reactions.items():
            if any(activities[s] == 0 for s in reaction["stoichiometry"]):
                if feed[CO2] == 0 and name != "water-dissociation":
                    continue
                raise ValueError(f"zero activity in active reaction {name}")
            ln_q = sum(nu * activities[s].ln() for s, nu in reaction["stoichiometry"].items())
            residuals[f"{name}_ln_q_over_k"] = ln_q - k[name].ln()
    return residuals


def fixture(catalog):
    water_molar_mass = catalog["water_molar_mass_kg_per_mol"]
    if catalog["temperature_k"] != TEMPERATURE or catalog["pressure_pa"] != PRESSURE:
        raise ValueError("the catalog reference state has changed")
    reactions = {row["id"]: row for row in catalog["reactions"]}
    k = {name: D(10) ** row["log10_k"] for name, row in reactions.items()}
    kw = k["water-dissociation"]
    kb = k["bicarbonate-association"]
    kc = k["carbon-dioxide-association"]
    henry = CO2_CONCENTRATION_PER_PA / REFERENCE_WATER_DENSITY
    max_apparent_solute = catalog["max_apparent_solute_mol_per_kg_water"]
    neutral_hydrogen = kw.sqrt()
    saturated_co2 = henry * (PRESSURE - WATER_SATURATION)

    def saturation_charge(hydrogen):
        m = aqueous_molalities(hydrogen, saturated_co2, kw, kb, kc)
        return m[H] - m[OH] - m[BICARBONATE] - 2 * m[CARBONATE]

    saturated_hydrogen = bisect(saturation_charge, neutral_hydrogen, D(1))
    saturated_molalities = aqueous_molalities(saturated_hydrogen, saturated_co2, kw, kb, kc)
    saturated_apparent = apparent_per_kg(saturated_molalities, water_molar_mass)
    saturated_apparent_solute = saturated_apparent[CO2] / (saturated_apparent[WATER] * water_molar_mass)
    liquid_boundary = saturated_apparent[CO2] / sum(saturated_apparent.values())
    vapor_boundary = 1 - WATER_SATURATION / PRESSURE

    def at_hydrogen(hydrogen):
        # Electrically neutral liquid: h - Kw/h = m_CO2 (Kb/(Kc h) + 2/(Kc h²)).
        molecular_co2 = (hydrogen - kw / hydrogen) * kc * hydrogen**2 / (kb * hydrogen + 2)
        return aqueous_molalities(hydrogen, molecular_co2, kw, kb, kc)

    def build_case(case_id, co2_feed, phase):
        feed = {WATER: 1 - co2_feed, CO2: co2_feed}
        if phase == "liquid-only":
            def liquid_carbon_balance(hydrogen):
                apparent = apparent_per_kg(at_hydrogen(hydrogen), water_molar_mass)
                return apparent[CO2] - apparent[WATER] * feed[CO2] / feed[WATER]

            hydrogen = bisect(liquid_carbon_balance, neutral_hydrogen, saturated_hydrogen)
            molalities = at_hydrogen(hydrogen)
            vapor_moles = D(0)
        elif phase == "two-phase":
            molalities = saturated_molalities
            vapor_moles = (co2_feed - liquid_boundary) / (vapor_boundary - liquid_boundary)
        else:
            molalities = None
            vapor_moles = D(1)

        if phase == "two-phase":
            gas = {WATER: vapor_moles * (1 - vapor_boundary), CO2: vapor_moles * vapor_boundary}
        else:
            gas = {s: vapor_moles * n for s, n in feed.items()}
        liquid_apparent = {s: n - gas[s] for s, n in feed.items()}
        liquid = {"aqueous:" + s: D(0) for s in (WATER, *SOLUTES)}
        water_kg = D(0)
        incipient_vapor_excess_pa = None
        vapor_water_excess_pa = None
        partial_pressures = None
        if molalities is not None:
            apparent = apparent_per_kg(molalities, water_molar_mass)
            water_kg = liquid_apparent[WATER] / apparent[WATER]
            apparent_water_kg = liquid_apparent[WATER] * water_molar_mass
            if liquid_apparent[CO2] > max_apparent_solute * apparent_water_kg:
                raise ValueError(f"{case_id}: liquid exceeds the catalog apparent-solute limit")
            liquid["aqueous:water"] = water_kg / water_molar_mass
            liquid.update({"aqueous:" + s: m * water_kg for s, m in molalities.items()})
            incipient_vapor_excess_pa = WATER_SATURATION + molalities[CO2] / henry - PRESSURE
        if vapor_moles > 0:
            partial_pressures = {s: PRESSURE * n / vapor_moles for s, n in gas.items()}
            vapor_water_excess_pa = partial_pressures[WATER] - WATER_SATURATION

        residuals = verify(feed, liquid, gas, molalities, catalog, water_molar_mass, reactions, k)
        if partial_pressures is not None:
            residuals["vapor_pressure_sum_pa"] = sum(partial_pressures.values()) - PRESSURE
        if phase == "two-phase":
            if not (0 < vapor_moles < 1 and water_kg > 0):
                raise ValueError(f"{case_id}: both phases must have positive amounts")
            residuals["vapor_water_equilibrium_pa"] = vapor_water_excess_pa
            residuals["molecular_co2_equilibrium_mol_per_kg_water"] = (
                molalities[CO2] - henry * partial_pressures[CO2]
            )
        if phase == "liquid-only" and not incipient_vapor_excess_pa < 0:
            raise ValueError(f"{case_id}: liquid fails the homogeneous bubble check")
        if phase == "vapor-only" and not vapor_water_excess_pa < 0:
            raise ValueError(f"{case_id}: vapor fails the homogeneous dew check")
        if any(n < 0 for n in (*liquid.values(), *gas.values(), *liquid_apparent.values())):
            raise ValueError(f"{case_id}: negative inventory")
        if any(abs(value) > CHECK_ATOL for value in residuals.values()):
            raise ValueError(f"{case_id}: closure check failed: {residuals}")
        return {
            "id": case_id,
            "feed_apparent_mol": feed,
            "expected": {
                "phase": phase,
                "vapor_fraction_apparent_molar": vapor_moles / sum(feed.values()),
                "liquid_apparent_mol": liquid_apparent,
                "vapor_apparent_mol": gas,
                "liquid_true_species_mol": liquid,
                "liquid_solvent_water_kg": water_kg,
                "liquid_solute_molality_mol_per_kg_water": (
                    {"aqueous:" + s: m for s, m in molalities.items()} if molalities is not None else None
                ),
                "liquid_ph": -molalities[H].log10() if molalities is not None else None,
                "vapor_partial_pressure_pa": partial_pressures,
                "liquid_incipient_vapor_pressure_excess_pa": incipient_vapor_excess_pa,
                "vapor_water_saturation_pressure_excess_pa": vapor_water_excess_pa,
            },
        }

    offset = D("0.000001")
    feed_resolution = D("0.000000000001")
    rows = (
        ("pure-water", D(0), "liquid-only"),
        ("liquid-interior", D("0.0001"), "liquid-only"),
        ("bubble-liquid-side", (liquid_boundary - offset).quantize(feed_resolution), "liquid-only"),
        ("bubble-two-phase-side", (liquid_boundary + offset).quantize(feed_resolution), "two-phase"),
        ("two-phase-interior", D("0.5"), "two-phase"),
        ("dew-two-phase-side", (vapor_boundary - offset).quantize(feed_resolution), "two-phase"),
        ("dew-vapor-side", (vapor_boundary + offset).quantize(feed_resolution), "vapor-only"),
        ("vapor-interior", D("0.99"), "vapor-only"),
        ("pure-co2", D(1), "vapor-only"),
    )
    return {
        "schema": "reactive-co2-water-v1",
        "status": "candidate-formulation-matched-implementation-reference",
        "qualification_scope": "Numerical comparison for the declared model only. Experimental validation is outside scope.",
        "catalog_scope_note": "Each liquid case is checked against the catalog's apparent solute limit on the apparent water mass basis.",
        "generator": {
            "path": Path(__file__).resolve().relative_to(ROOT).as_posix(),
            "method": "Python standard-library Decimal. Direct charge and apparent inventory equations with scalar bisection and an apparent-mole lever rule.",
            "decimal_precision": PRECISION,
        },
        "aqueous_chemistry_input": {
            "path": CATALOG.relative_to(ROOT).as_posix(),
            "sha256": hashlib.sha256(CATALOG.read_bytes()).hexdigest(),
            "version": catalog["version"],
            "source": catalog["source"],
            "source_url": catalog["source_url"],
            "equilibrium_constant_basis": catalog["equilibrium_constant_basis"],
            "single_liquid_max_apparent_solute_mol_per_kg_feed_water": catalog[
                "max_apparent_solute_mol_per_kg_water"
            ],
            "feed_mappings": [row for row in catalog["feed_mappings"] if row["id"] in (WATER, CO2)],
            "reactions": list(reactions.values()),
        },
        "formulation": {
            "temperature_k": TEMPERATURE,
            "pressure_pa": PRESSURE,
            "vapor": "ideal gas, molecular water and carbon dioxide only",
            "solute_activities": "molality divided by the 1 mol/kg water standard",
            "water_activity": 1,
            "water_molar_mass_kg_per_mol": water_molar_mass,
            "water_saturation_pressure_pa": WATER_SATURATION,
            "molecular_co2_molality_relation": "m_CO2 = (0.00033 / 997.0474) * p_CO2",
            "molecular_co2_concentration_coefficient_mol_per_m3_per_pa": CO2_CONCENTRATION_PER_PA,
            "reference_water_density_kg_per_m3": REFERENCE_WATER_DENSITY,
            "molecular_co2_molality_basis": "Divide the specified volumetric Henry coefficient by the reference water density to convert mol/m³/Pa to mol/kg water/Pa. Multiply by CO2 partial pressure in Pa.",
            "molecular_co2_molality_coefficient_mol_per_kg_water_per_pa": henry,
        },
        "phase_boundaries": {
            "basis": "Apparent liquid inventories use C as CO2 and O - 2 C as water. Vapor fraction uses the sum of apparent feed moles.",
            "bubble_feed_co2_mole_fraction": liquid_boundary,
            "dew_feed_co2_mole_fraction": vapor_boundary,
            "saturated_liquid_molecular_co2_mol_per_kg_water": saturated_co2,
            "saturated_liquid_apparent_solute_mol_per_kg_apparent_water": saturated_apparent_solute,
            "near_boundary_feed_co2_mole_fraction_offset": offset,
        },
        "comparison_budget_rule": "Candidate budgets use abs(actual - expected) <= atol + rtol * abs(expected). Phase labels and null fields match exactly.",
        "comparison_budget_basis": "Chemistry comparisons follow the closed-carbonate reference budgets. Phase amount and pressure budgets resolve the selected near-boundary split and homogeneous stability signals.",
        "comparison_budgets": {
            "vapor_fraction_apparent_molar": {"atol": 1e-9, "rtol": 0, "unit": "1"},
            "apparent_phase_amount": {"atol": 1e-9, "rtol": 1e-8, "unit": "mol"},
            "liquid_true_species_mol": {"atol": 1e-12, "rtol": 2e-7, "unit": "mol"},
            "liquid_solvent_water_kg": {"atol": 1e-11, "rtol": 2e-7, "unit": "kg"},
            "liquid_solute_molality_mol_per_kg_water": {"atol": 1e-12, "rtol": 2e-7, "unit": "mol/kg water"},
            "liquid_ph": {"atol": 2e-7, "rtol": 0, "unit": "1"},
            "pressure": {"atol": 1e-3, "rtol": 0, "unit": "Pa"},
            "element_balance": {"atol": 1e-9, "rtol": 0, "unit": "mol"},
            "charge_balance": {"atol": 1e-12, "rtol": 0, "unit": "equivalents"},
            "ln_mass_action_residual": {"atol": 1e-8, "rtol": 0, "unit": "1"},
        },
        "cases": [build_case(*row) for row in rows],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--check", action="store_true", help="verify the fixture byte for byte")
    action.add_argument("--output", type=Path, help="write a proposed fixture")
    args = parser.parse_args()
    catalog = json.loads(CATALOG.read_text(encoding="utf-8"), parse_float=D)
    with localcontext() as context:
        context.prec = PRECISION
        candidate = fixture(catalog)
    result = (json.dumps(candidate, default=float, indent=2, allow_nan=False) + "\n").encode("utf-8")
    if args.check:
        if result != FIXTURE.read_bytes():
            raise SystemExit(f"{FIXTURE.relative_to(ROOT)} differs from the independent calculation")
        print(f"PASS: {len(candidate['cases'])} reactive CO2-water TP cases reproduced")
    else:
        args.output.write_bytes(result)


if __name__ == "__main__":
    main()
