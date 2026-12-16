#!/usr/bin/env python3
"""Screen a six-species reduction of the documented DWSIM Plus eNRTL model.

Run from the repository root. This independent calculation uses the manual's
equations with numerical composition derivatives. It checks both the original
uncorrected CO2 fugacity proxy and pressure-corrected ideal vapor bubble points.
"""

import json
import math
from pathlib import Path

M_WATER = 0.01801528
T_REF = 298.15


def interaction(t, a, b):
    return a + b * (1 / t - 1 / T_REF)


def thermochemistry(t):
    water_mea = interaction(t, 0.8270, 1616.5)
    mea_water = interaction(t, -1.6974, -1422.8)
    ln_gamma_mea = water_mea + mea_water * math.exp(-0.2 * mea_water)
    ln_k_dissociation = -(2677.91 / t + 0.3869 + 0.0004277 * t) * math.log(10)
    ln_k_bicarbonate = 235.482 - 12092.1 / t - 36.7816 * math.log(t)
    ln_k_hydrolysis = 2.8898 - 3635.09 / t
    ln_k_net = ln_k_bicarbonate - ln_k_dissociation - ln_gamma_mea
    return [ln_k_net - ln_k_hydrolysis, ln_k_net]


def excess(t, amounts):
    molecules = amounts[:3]
    cation, *anions = amounts[3:]
    shares = [amount / sum(anions) for amount in anions]
    tau = [[0.0, interaction(t, 0.8270, 1616.5), 0.0],
           [interaction(t, -1.6974, -1422.8), 0.0, 0.0], [0.0, 0.0, 0.0]]
    toward_pair = [[interaction(t, 8.6390, 4330.6), 8.0, 8.0],
                   [interaction(t, 6.6966, -3457.6), 8.0, 8.0]]
    from_pair = [[interaction(t, -4.3474, -1619.4), -4.0, -4.0],
                 [interaction(t, -3.2317, 1691.2), -4.0, -4.0]]
    local = 0.0
    reference = 0.0

    def average_from_pair(molecule, weights):
        mean = sum(share * math.exp(-0.2 * pair[molecule])
                   for share, pair in zip(weights, from_pair))
        return -math.log(mean) / 0.2

    for m, amount in enumerate(molecules):
        neighboring = list(zip(molecules, (row[m] for row in tau)))
        neighboring += [(cation, average_from_pair(m, shares))]
        neighboring += list(zip(anions, (pair[m] for pair in from_pair)))
        weights = [n * math.exp(-0.2 * term) for n, term in neighboring]
        local += amount * sum(w * term for w, (_, term) in zip(weights, neighboring)) / sum(weights)
    for ion_amount, weights, opposite in (
        (cation, shares, sum(anions)), (anions[0], [1, 0], cation), (anions[1], [0, 1], cation)
    ):
        for pair, share in enumerate(weights):
            if share == 0:
                continue
            local_tau = [average_from_pair(m, weights) - from_pair[pair][m] + toward_pair[pair][m]
                         for m in range(3)]
            nearby = [n * math.exp(-0.2 * term) for n, term in zip(molecules, local_tau)]
            local += ion_amount * share * sum(w * term for w, term in zip(nearby, local_tau)) / (opposite + sum(nearby))
            reference += ion_amount * share * local_tau[0]
    cation_tau = average_from_pair(0, shares)
    reference += cation * math.exp(-0.2 * cation_tau) * cation_tau
    for anion, pair in zip(anions, from_pair):
        reference += anion * math.exp(-0.2 * pair[0]) * pair[0]

    theta = t - T_REF
    density = 997.0474 - 0.25647 * theta - 0.00379 * theta**2
    dielectric = 78.54 + 31989.38 * (1 / t - 1 / T_REF)
    length = 1.602e-19**2 / (4 * math.pi * 8.854e-12 * 1.381e-23 * t * dielectric)
    a_x = math.sqrt(2 * math.pi * 6.022137e23 * density / M_WATER * length) * length / 3
    charge = cation + sum(anions)
    ionic_strength = 0.5 * charge / sum(amounts)
    pdh = -2 * a_x * charge * math.log1p(14.9 * math.sqrt(ionic_strength)) / 14.9
    return local - reference + pdh


def coefficients(t, amounts):
    for index, value in enumerate(amounts):
        step = 1e-6 if index < 3 else min(1e-6, value * 0.001)
        plus, minus = amounts[:], amounts[:]
        plus[index] += step
        minus[index] -= step
        yield (excess(t, plus) - excess(t, minus)) / (2 * step)


def bisect(low, high, residual):
    for _ in range(50):
        mid = (low + high) / 2
        if mid in (low, high):
            break
        if residual(mid) < 0:
            low = mid
        else:
            high = mid
    return (low + high) / 2


def speciate_ideal(feed, ln_k):
    water, amine, carbon = feed
    log = lambda value: math.log(max(value, 1e-300))

    def carbamate_at(bound):
        def residual(carbamate):
            return (log(carbamate) + log(water - bound + carbamate) - log(bound - carbamate)
                    - log(amine - bound - carbamate) - ln_k[0] + ln_k[1])
        return bisect(0.0, min(bound, amine - bound), residual)

    def residual(bound):
        carbamate = carbamate_at(bound)
        return (log(bound) + log(bound - carbamate) + log(sum(feed) - bound)
                - log(carbon - bound) - log(amine - bound - carbamate)
                - log(water - bound + carbamate) - ln_k[1])

    bound = bisect(0.0, min(carbon, amine), residual)
    carbamate = carbamate_at(bound)
    bicarbonate = bound - carbamate
    return [water - bicarbonate, amine - bound - carbamate, carbon - bound,
            bound, carbamate, bicarbonate]


def liquid_state(t, loading, mea_weight, ln_k_shift=(0.0, 0.0)):
    """True mole fractions and molecular activities in water, MEA, CO2 order first."""
    amine = mea_weight / 0.061083
    feed = [(1 - mea_weight) / M_WATER, amine, amine * loading]
    feed = [n / sum(feed) for n in feed]
    ln_k = [term + shift for term, shift in zip(thermochemistry(t), ln_k_shift, strict=True)]
    effective = ln_k[:]
    for _ in range(100):
        amounts = speciate_ideal(feed, effective)
        water, amine, co2, meah, carbamate, bicarbonate = coefficients(t, amounts)
        revised = [ln_k[0] - meah - carbamate + 2 * amine + co2,
                   ln_k[1] - meah - bicarbonate + water + amine + co2]
        if max(abs(x - y) for x, y in zip(revised, effective)) < 1e-6:
            fractions = [n / sum(amounts) for n in amounts]
            activities = [x * math.exp(ln_gamma)
                          for x, ln_gamma in zip(fractions, (water, amine, co2))]
            return fractions, activities
        effective = [0.5 * (x + y) for x, y in zip(effective, revised)]
    raise ArithmeticError("activity iteration")


def volatility(t, water_pv):
    henry = math.exp(-6.8346 + 1.2817e4 / t - 3.7668e6 / t**2 + 2.997e8 / t**3) * 1e6
    tc = water_pv["reducing_temperature_K"]
    series = sum(n * (1 - t / tc)**e for n, e in zip(water_pv["n"], water_pv["t"]))
    psat = water_pv["reducing_value"] * math.exp(tc / t * series)
    mea_sat = 133.322 * 10**(7.44237 - 1560.9667 / (t - 273.15 + 171.2))
    return psat, mea_sat, henry


def pressures(t, loading, mea_weight, water_pv, ln_k_shift=(0.0, 0.0)):
    _, (water, amine, co2) = liquid_state(t, loading, mea_weight, ln_k_shift)
    psat, mea_sat, henry = volatility(t, water_pv)
    proxy = henry * co2
    solvent = water * psat + amine * mea_sat

    def corrected(p):
        return proxy * math.exp(34e-6 * (p - psat) / (8.31446261815324 * t))

    def residual(p):
        return p - solvent - corrected(p)

    low, high = 7000, 210000
    if residual(low) > 0 or residual(high) < 0:
        return proxy, None
    p = bisect(low, high, residual)
    return proxy, (p, corrected(p))


def water_vapor_pressure_data():
    data = json.loads(Path("data/source-extracts/liquid-nrtl.provisional.json").read_bytes())
    return next(x["vapor_pressure"] for x in data["pure_liquid"] if x["id"] == "water")


def moioli_fixture():
    return json.loads(Path("validation/fixtures/aqueous-mea-moioli-v1.json").read_bytes())


def main():
    water_pv = water_vapor_pressure_data()
    print("DWSIM Plus public comparison at 313.15 K and 30 wt% unloaded MEA")
    for loading, expected in [(0.2, 7.91), (0.4, 169.0), (0.5, 3330.0)]:
        predicted, _ = pressures(313.15, loading, 0.3, water_pv)
        print(f"loading {loading:.2f}  model {predicted:.4f} Pa  DWSIM {expected:g} Pa")
    print("Moioli held-out comparison")
    fixture = moioli_fixture()
    within_budget = 0
    compared = 0
    bubbles = passed = 0
    atol, rtol = fixture["tolerances"]["co2_partial_pressure_pa"]
    wt = fixture["basis"]["unloaded_mea_mass_fraction"]
    for series in fixture["series"]:
        table = series["source_table"]
        row_min, row_max = fixture["comparison"]["source_rows"][str(table)]
        for row, loading, _, measured in series["rows"]:
            if row_min <= row <= row_max:
                predicted, bubble = pressures(series["temperature_k"], loading, wt, water_pv)
                allowance = atol + rtol * measured
                error = (predicted - measured) / allowance
                within_budget += abs(error) <= 1
                compared += 1
                result = "bubble outside pressure range"
                if bubble is not None:
                    total, partial = bubble
                    bubbles += 1
                    passed += abs(partial - measured) <= allowance
                    result = f"total {total:.5f} Pa  pCO2 {partial:.5f} Pa  budget {(partial-measured)/allowance:+.3f}"
                print(f"table {table} row {row:2d}  proxy {predicted:8.1f} Pa  observed {measured:6d} Pa  {result}")
    print(f"Proxy: {within_budget}/{compared} within the predeclared engineering budget")
    print(f"Bubble: {passed}/{bubbles} within budget, {compared-bubbles}/{compared} outside pressure range")


if __name__ == "__main__":
    main()
