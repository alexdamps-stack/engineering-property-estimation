#!/usr/bin/env python3
"""Reproduce the binary TP fixture with a direct true mole-fraction solve."""

import argparse
import hashlib
import json
import math
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INPUT = "validation/electrolytes/reactive-co2-water-inputs-v1.json"
CATALOG = "data/source-extracts/aqueous-speciation-v1.json"
PARAMETERS = "data/source-extracts/reactive-co2-water-v1.json"
FIXTURE = ROOT / "validation/fixtures/reactive-co2-water-v1.json"
R = 8.31446261815324
IDS = tuple("aqueous:" + name for name in
            ("water", "carbon-dioxide", "hydrogen-ion", "hydroxide", "bicarbonate", "carbonate"))


def zero(fn, lo, hi):
    """Solve an increasing scalar residual on a verified sign bracket."""
    left, right = fn(lo), fn(hi)
    assert left <= 0 <= right, (lo, hi)
    if left == 0:
        return lo
    if right == 0:
        return hi
    for _ in range(64):
        middle = (lo + hi) / 2
        if middle == lo or middle == hi:
            break
        if fn(middle) < 0:
            lo = middle
        else:
            hi = middle
    return (lo + hi) / 2


def dot(left, right):
    return math.fsum(a * b for a, b in zip(left, right))


class Reference:
    def __init__(self, t, p, catalog, params):
        self.p = p
        reduced = t / params["water_critical_temperature_k"]
        tau = 1 - reduced
        psat_exponent = math.fsum(a * tau**b for a, b in params["water_vapor_pressure_terms"])
        self.psat = params["water_critical_pressure_pa"] * math.exp(psat_exponent / reduced)
        a, b, c = params["co2_henry_terms"]
        self.henry = self.psat * math.exp((a + b * tau**0.355) / reduced +
                                         c * math.exp(tau) / reduced**0.41)
        self.mw = catalog["water_molar_mass_kg_per_mol"]
        k = {
            entry["id"]: 10**entry["log10_k"] * math.exp(
                params["reaction_enthalpies_kcal_per_mol"][entry["id"]] * 4184 / R *
                (t - catalog["temperature_k"]) / (t * catalog["temperature_k"]))
            for entry in catalog["reactions"]
        }
        self.kw = k["water-dissociation"]
        self.k1 = k["bicarbonate-association"] / k["carbon-dioxide-association"]
        self.k2 = 1 / k["bicarbonate-association"]

    def liquid(self, neutral):
        # Solve the charge cubic MS*h^3 - (u+b)*h - 2*k2*b = 0 for
        # hydrogen activity h, where x(OH)=u/h and x(HCO3)=b/h.
        def all_fractions(water):
            if water == 0:
                return (0, neutral, 0, 0, 0, 0)
            u = self.mw * self.kw * water
            b = self.k1 * neutral * water
            d = self.k2 * b
            lower = 0.9 * math.sqrt((u + b) / self.mw)
            h = zero(lambda h: self.mw * h - (u + b + 2*d/h)/h, lower, 0.01)
            return (water, neutral, self.mw*h, u/h, b/h, d/h**2)

        water = zero(lambda w: math.fsum(all_fractions(w)) - 1, 0.0, 1.0)
        return all_fractions(water)

    @staticmethod
    def inventory(fractions):
        water, neutral, _, oh, bicarbonate, carbonate = fractions
        return (math.fsum((water, oh, bicarbonate, carbonate)),
                math.fsum((neutral, bicarbonate, carbonate)))

    def tie_line(self):
        neutral = zero(lambda c: self.henry * c + self.psat * self.liquid(c)[0] - self.p,
                       0.0, self.p / self.henry)
        true_x = self.liquid(neutral)
        liquid = self.inventory(true_x)
        x_co2 = liquid[1] / math.fsum(liquid)
        y_co2 = self.henry * neutral / self.p
        return true_x, x_co2, y_co2

    def flash(self, feed):
        true_x, x_co2, y_co2 = self.tie_line()
        total = math.fsum(feed)
        z_co2 = feed[1] / total
        if z_co2 <= x_co2:
            vapor = None
            neutral = zero(lambda c: dot(self.inventory(self.liquid(c)), (-z_co2, 1-z_co2)),
                           0.0, max(true_x[1] * 1.001, z_co2))
            true_x = self.liquid(neutral)
            liquid_moles = feed
        elif z_co2 >= y_co2:
            return {"liquid": None, "vapor": {"apparent_moles": feed,
                                             "fugacities_pa": [n / total * self.p for n in feed]}}
        else:
            vapor_moles = total * (z_co2 - x_co2) / (y_co2 - x_co2)
            liquid_total = total - vapor_moles
            vapor = {"apparent_moles": [vapor_moles * (1-y_co2), vapor_moles * y_co2],
                     "fugacities_pa": [(1-y_co2) * self.p, y_co2 * self.p]}
            liquid_moles = [liquid_total * (1-x_co2), liquid_total * x_co2]
        scale = liquid_moles[0] / self.inventory(true_x)[0]
        liquid = {
            "apparent_moles": liquid_moles,
            "species_moles": {name: x * scale for name, x in zip(IDS, true_x) if x},
            "fugacities_pa": [self.psat * true_x[0], self.henry * true_x[1]],
        }
        return {"liquid": liquid, "vapor": vapor}


def rounded(value):
    # Keep binary64 libm differences below the serialized precision.
    if isinstance(value, float):
        return float(f"{value:.12g}")
    if isinstance(value, list):
        return [rounded(v) for v in value]
    if isinstance(value, dict):
        return {key: rounded(v) for key, v in value.items()}
    return value


def generate():
    inputs, catalog, params = [json.loads((ROOT / path).read_bytes())
                               for path in (INPUT, CATALOG, PARAMETERS)]
    matched = []
    for case in inputs["matched_states"]:
        case = dict(case)
        ref = Reference(case["temperature_k"], case["pressure_pa"], catalog, params)
        if "vapor_fraction_on_tie_line" in case:
            _, x, y = ref.tie_line()
            z = x + case.pop("vapor_fraction_on_tie_line") * (y - x)
            case["feed_moles"] = rounded([1-z, z])
        case.update(ref.flash(case["feed_moles"]))
        matched.append(case)

    observed = []
    for row in inputs["observations"]:
        pressure = row["total_pressure_kpa"] * 1000
        ref = Reference(row["temperature_k"], pressure, catalog, params)
        _, predicted, _ = ref.tie_line()
        measured = row["x_co2_times_100"] / 100
        uncertainty = row["u_x_co2_times_100"] / 100
        error = abs(predicted - measured) / uncertainty
        assert error <= inputs["tolerances"]["observed_apparent_x_co2_in_standard_uncertainties"][0]
        observed.append({"id": row["id"], "temperature_k": row["temperature_k"],
                         "pressure_pa": pressure, "feed_moles": [1.0, 1.0],
                         "measured_apparent_x_co2": measured, "u_measured_apparent_x_co2": uncertainty,
                         "equation_apparent_x_co2": predicted})

    files = (INPUT, CATALOG, PARAMETERS, Path(__file__).resolve().relative_to(ROOT).as_posix())
    return rounded({
        "schema": "reactive-co2-water-reference-1",
        "generator": "Python stdlib 3.10+; direct mole fractions and charge cubic",
        "input_sha256": {file: hashlib.sha256((ROOT / file).read_bytes()).hexdigest() for file in files},
        "tolerances": inputs["tolerances"],
        "observed_source": inputs["observed_source"],
        "matched": matched,
        "observed": observed,
    })


def compare(actual, expected, path="fixture"):
    """Verify provenance exactly and allow rounding from the platform libm."""
    assert type(actual) is type(expected), path
    if isinstance(expected, dict):
        assert actual.keys() == expected.keys(), path
        for key in expected:
            compare(actual[key], expected[key], f"{path}.{key}")
    elif isinstance(expected, list):
        assert len(actual) == len(expected), path
        for index, (candidate, committed) in enumerate(zip(actual, expected)):
            compare(candidate, committed, f"{path}[{index}]")
    elif isinstance(expected, float) and expected != 0:
        assert actual != 0 and math.isclose(actual, expected, rel_tol=1e-11, abs_tol=2e-15), path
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
        compare(result, json.loads(FIXTURE.read_bytes()))
        print(f"PASS: {len(result['matched'])} equation and {len(result['observed'])} measured cases")
    else:
        args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
