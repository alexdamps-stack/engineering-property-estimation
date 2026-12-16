#!/usr/bin/env python3
"""Fit ln K offsets to Wagner 30 wt% and check transfer to other series.

Run from the repository root with the pinned NIST ThermoML JSON as argument.
This is an offline parameter study. The engine does not load fitted values.
"""

import argparse
from dataclasses import dataclass
import hashlib
import json
import math
from pathlib import Path
import runpy
from statistics import mean


SOURCE = "https://trc.nist.gov/ThermoML/10.1021/je301030z.json"
SHA256 = "1c9185d33df8d5af0291b5f173761adf7c03e60349fb2a7677fcc7ce5a709642"
MODEL = runpy.run_path(str(Path(__file__).with_name("check-reduced-mea-capture.py")))


@dataclass(frozen=True)
class Point:
    source: str
    temperature: float
    wt: float
    loading: float
    measured_pa: float


def wagner(path):
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != SHA256:
        raise ValueError(f"Unexpected ThermoML content. Check {SOURCE} before use")
    static, gc, _ = json.loads(raw)["PureOrMixtureData"]
    # Dataset 2 repeats the 54 high-pressure rows of dataset 1 with
    # pressure and molality interchanged as independent/dependent values.
    def values(row):
        variables = {v["nVarNumber"]: v["nVarValue"] for v in row["VariableValue"]}
        return variables[1], variables[2], variables[3], row["PropertyValue"][0]["nPropValue"]

    rows = gc["NumValues"]
    overlap = [(t, m, p, c) for t, m, c, p in map(values, static["NumValues"])]
    if len(overlap) != 54 or list(map(values, rows[:54])) != overlap:
        raise ValueError("Unexpected overlap between ThermoML datasets")
    for i, row in enumerate(rows[54:], 55):
        t, mea, pressure_kpa, carbon = values(row)
        # Both solute molalities use one kg of water. Do not round the
        # solvent to the campaign's nominal mass fraction.
        mass = mea * 0.061083
        yield Point(f"Wagner-{i}", t, mass / (1 + mass), carbon / mea, pressure_kpa * 1000)


def moioli(fixture):
    wt = fixture["basis"]["unloaded_mea_mass_fraction"]
    for series in fixture["series"]:
        table = series["source_table"]
        first, last = fixture["comparison"]["source_rows"][str(table)]
        for i, loading, _, pa in series["rows"]:
            if first <= i <= last:
                yield Point(f"Moioli-{table}-{i}", series["temperature_k"], wt, loading, pa)


def evaluate(points, water_pv, shifts=(0.0, 0.0)):
    result = {}
    for point in points:
        _, bubble = MODEL["pressures"](point.temperature, point.loading, point.wt, water_pv, shifts)
        if bubble is not None:
            result[point] = bubble[1]
    return result


def common_fit(baseline, water_pv):
    # Set mean log pressure error to zero. The first step assumes pCO2
    # scales as 1/K, then secant steps re-solve the full liquid equilibrium.
    def bias(predictions):
        return mean(math.log(p / row.measured_pa) for row, p in predictions.items())

    previous, error = 0.0, bias(baseline)
    if abs(error) < 1e-6:
        return previous
    shift = error
    for _ in range(8):
        trial = evaluate(baseline, water_pv, (shift, shift))
        if trial.keys() != baseline.keys():
            raise ValueError("Fit lost a supported training point")
        residual = bias(trial)
        if abs(residual) < 1e-6:
            return shift
        previous, shift = shift, shift - residual * (shift - previous) / (residual - error)
        error = residual
    raise ArithmeticError("Common ln K shift did not converge")


def separate_fit(baseline, water_pv):
    """Gauss–Newton for two constant shifts with equal log-pressure weights."""
    def errors(shifts):
        trial = evaluate(baseline, water_pv, shifts)
        if trial.keys() != baseline.keys():
            raise ValueError("Fit lost a supported training point")
        return [math.log(p / row.measured_pa) for row, p in trial.items()]

    def dot(a, b):
        return math.fsum(x * y for x, y in zip(a, b))

    a = b = 0.0
    step = 1e-4
    for _ in range(10):
        base = errors((a, b))
        da, db = [[(y - x) / step for x, y in zip(base, errors(trial))]
                  for trial in ((a + step, b), (a, b + step))]
        aa, ab, bb = dot(da, da), dot(da, db), dot(db, db)
        ar, br = dot(da, base), dot(db, base)
        det = aa * bb - ab * ab
        if det <= 1e-8 * aa * bb:
            raise ArithmeticError("Reaction shifts not identifiable")
        dx, dy = (ab * br - bb * ar) / det, (ab * ar - aa * br) / det
        if max(abs(dx), abs(dy)) < 1e-5:
            return a, b
        a += dx
        b += dy
    raise ArithmeticError("Separate shifts did not converge")


def absorption_heat(water_pv, shifts, loading):
    """Differential heat released from ideal CO2, kJ/mol, at fixed T,P,loading."""
    t, p, gas_constant = 353.15, 102300, 8.31446261815324
    step = 0.1

    def log_fugacity(temp):
        # Back out the bubble pressure dependence, retaining the water
        # saturation reference in the Poynting correction.
        _, (bubble, co2) = MODEL["pressures"](temp, loading, 0.30, water_pv, shifts)
        return math.log(co2) + 34e-6 * (p - bubble) / (gas_constant * temp)

    slope = (log_fugacity(t + step) - log_fugacity(t - step)) / (2 * step)
    return gas_constant * t**2 * slope / 1000


def report(label, points, before, after, tolerance=None):
    common = [row for row in points if row in before and row in after]
    print(f"{label}: {len(common)}/{len(points)} common rows")
    for name, result in [("base", before), ("trial", after)]:
        errors = [result[row] / row.measured_pa - 1 for row in common]
        print(f"  {name}  supported {len(result)}  mean absolute relative error "
              f"{mean(map(abs, errors)):.2%}  signed {mean(errors):+.2%}")
        if tolerance:
            atol, rtol = tolerance
            passed = sum(abs(p - row.measured_pa) <= atol + rtol * row.measured_pa
                         for row, p in result.items())
            print(f"  {passed}/{len(result)} within experimental budget")
    for row in points:
        def pressure(result):
            return f"{result[row]:.2f}" if row in result else "outside"
        print(f"  {row.source}  {row.temperature:g} K  {100*row.wt:.3f} wt%  "
              f"loading {row.loading:.5f}  observed/base/trial Pa "
              f"{row.measured_pa:g} {pressure(before)} {pressure(after)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("thermoml", type=Path, help=SOURCE)
    rows = list(wagner(parser.parse_args().thermoml))
    water_pv = MODEL["water_vapor_pressure_data"]()
    train = [row for row in rows if row.wt > 0.225]
    test = [row for row in rows if row.wt <= 0.225]
    baseline = evaluate(train, water_pv)
    common = common_fit(baseline, water_pv)
    separate = separate_fit(baseline, water_pv)
    fixture = MODEL["moioli_fixture"]()
    held = list(moioli(fixture))
    transfer = evaluate(test, water_pv)
    holdout = evaluate(held, water_pv)
    for shifts in [(0.0, 0.0), (common, common), separate]:
        print(f"ln K shifts {shifts[0]:+.8f} {shifts[1]:+.8f}")
        for loading in (0.20, 0.40, 0.50):
            heat = absorption_heat(water_pv, shifts, loading)
            print(f"  loading {loading:.2f}  heat released {heat:.3f} kJ/mol CO2")
        if shifts == (0.0, 0.0):
            continue
        report("Wagner 30 wt% fit", train, baseline, evaluate(train, water_pv, shifts))
        report("Wagner 15 wt% transfer", test, transfer, evaluate(test, water_pv, shifts))
        report("Moioli 30 wt% holdout", held, holdout,
               evaluate(held, water_pv, shifts), fixture["tolerances"]["co2_partial_pressure_pa"])


if __name__ == "__main__":
    main()
