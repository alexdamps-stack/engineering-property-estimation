#!/usr/bin/env python3
"""Screen the frozen Wagner trials against calorimetry and plotted NMR data.

Run from the repository root. Supply Sadegh's PDF for the optional NMR check.
See mea-heat-species.md for sources, experimental bases and limitations.
"""

import argparse
from functools import cache
import hashlib
import math
from pathlib import Path
import runpy
from statistics import mean


MODEL = runpy.run_path(str(Path(__file__).with_name("check-reduced-mea-capture.py")))
R = 8.31446261815324
WATER_PER_MEA = 0.70 * 0.061083 / (0.30 * MODEL["M_WATER"])
P_MAX = 210000.0
TRIALS = {
    "base": (0.0, 0.0),
    "common": (-0.03499606, -0.03499606),
    "separate": (0.05861058, -0.07387015),
}
# Selected consecutive dose endpoints, 30 wt% unloaded MEA. Kim, Hoff and
# Mejdell (2014), Table A1-1, doi:10.1016/j.egypro.2014.11.154.
# K, previous loading, final loading, kJ released/mol CO2, reported end pCO2 (kPa).
# Retain negative pressure differences as printed. They are not absolute pressures.
DOSES = [
    (313.15, 0.15, 0.23, 85.44, -0.98),
    (313.15, 0.31, 0.39, 85.76, -1.41),
    (313.15, 0.44, 0.51, 71.30, 3.80),
    (313.15, 0.51, 0.56, 48.60, 28.54),
    (353.15, 0.14, 0.20, 88.52, -1.62),
    (353.15, 0.28, 0.36, 88.27, 1.62),
    (353.15, 0.36, 0.45, 85.55, 18.14),
    (353.15, 0.45, 0.50, 73.71, 61.19),
    (393.15, 0.07, 0.16, 96.95, 7.65),
    (393.15, 0.16, 0.25, 100.77, 21.32),
    (393.15, 0.25, 0.33, 99.28, 54.28),
]


def nmr_markers(path):
    """Read only the marker paths in Figure 5-41, excluding all model curves."""
    import pypdfium2 as pdf

    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != "48b22f485976b3a6d4d0d7b489d5a8e294191e762ef1ddcbf130fc81c4c5b86c":
        raise ValueError("Check Sadegh PDF revision and Figure 5-41 before use")
    with pdf.PdfDocument(raw) as document:
        page = document[140]
        objects = list(page.get_objects())
        left, bottom, right, top = objects[47].get_bounds()
        if abs(right - left - 286.691) > 0.01 or abs(top - bottom - 165.288) > 0.01:
            raise ValueError("Unexpected Figure 5-41 plot bounds")
        for i in range(13):
            xs, ys = [], []
            for start in (57, 70, 83, 96):
                obj = objects[start + i]
                x0, y0, x1, y1 = obj.get_bounds()
                if obj.type != 2 or not (4 < x1 - x0 < 6 and 4 < y1 - y0 < 6):
                    raise ValueError("Unexpected marker geometry")
                xs.append(0.9 * ((x0 + x1) / 2 - left) / (right - left))
                ys.append(0.12 * ((y0 + y1) / 2 - bottom) / (top - bottom))
            if max(xs) - min(xs) > 0.001:
                raise ValueError("Misaligned markers")
            yield mean(xs), ys


def grouped_species(x):
    _, free, molecular, protonated, bound, hco3 = x
    return free + protonated, bound, hco3, molecular


def audit(shifts, water_pv, markers):
    @cache
    def state(t, loading):
        x, activities = MODEL["liquid_state"](t, loading, 0.30, shifts)
        water, mea, henry = MODEL["volatility"](t, water_pv)
        corrected = henry * math.exp(34e-6 * (P_MAX - water) / (R * t))
        fugacities = [a * standard for a, standard in zip(activities, (water, mea, corrected))]
        return x, fugacities

    def departure(t, loading):
        # Per mole of initial MEA. The temperature-independent terms in
        # G_departure/(RT) vanish when differentiating at fixed composition.
        def potential(temp):
            _, fugacities = state(temp, loading)
            return sum(n * math.log(f / P_MAX)
                       for n, f in zip((WATER_PER_MEA, 1, loading), fugacities))

        h = 0.1
        return -R * t**2 * (potential(t + h) - potential(t - h)) / (2 * h)

    errors = []
    for t, lo, hi, measured, partial in DOSES:
        print(f"{t:.2f} K {lo:.2f}-{hi:.2f} end pCO2 {partial:g} kPa measured {measured:.2f}", end=" ")
        if any(sum(state(t, a)[1]) > P_MAX for a in (lo, hi)):
            print("outside pressure range")
            continue
        released = (departure(t, lo) - departure(t, hi)) / (1000 * (hi - lo))
        errors.append(released - measured)
        print(f"predicted {released:.4f} kJ/mol")
    print(f"Heat MAE {mean(map(abs, errors)):.3f} kJ/mol on {len(errors)}/{len(DOSES)} doses")

    if not markers:
        return
    residuals = []
    carbamate_share_errors = []
    balance_errors = []
    for loading, observed in markers:
        amine, carb, bicarbonate, co2 = observed
        reconstructed = (carb + bicarbonate + co2) / (amine + carb)
        print(f"loading {loading:.5f} marker balance {reconstructed - loading:+.4f}", end=" ")
        x, fugacities = state(313.15, loading)
        if sum(fugacities) > P_MAX:
            print("outside pressure range")
            continue
        predicted = grouped_species(x)
        delta = [p - o for p, o in zip(predicted, observed)]
        residuals.append(delta)
        balance_errors.append(reconstructed - loading)
        grouped, bound, _, _ = predicted
        carbamate_share_errors.append(bound / (grouped + bound) - carb / (amine + carb))
        print("delta x", *(f"{v:+.6f}" for v in delta))
    print(f"NMR MAE on {len(residuals)}/{len(markers)} rows (MEA+MEAH+, carbamate, HCO3-, CO2)",
          *(f"{mean(map(abs, col)):.6f}" for col in zip(*residuals)))
    print(f"Max apparent loading mismatch {max(map(abs, balance_errors)):.4f}")
    print(f"MAE in fraction of total MEA as carbamate {mean(map(abs, carbamate_share_errors)):.3%}")
    # Sensitivity to reading the ordinate of the square symbols. This is
    # a deterministic perturbation, not an experimental uncertainty.
    for offset in (-0.0005, 0.0005):
        error = mean(abs(row[1] - offset) for row in residuals)
        print(f"Carbamate MAE with marker offset {offset:+.4f}: {error:.6f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sadegh", type=Path)
    args = parser.parse_args()
    markers = list(nmr_markers(args.sadegh)) if args.sadegh else []
    water_pv = MODEL["water_vapor_pressure_data"]()
    print("313.15 K numerical replay (MEA+MEAH+, carbamate, HCO3-, CO2)")
    for loading in (0.20, 0.46, 0.50, 0.66):
        x, _ = MODEL["liquid_state"](313.15, loading, 0.30)
        print(f"loading {loading:.2f}", *(f"{v:.9g}" for v in grouped_species(x)))
    for name, shifts in TRIALS.items():
        print(name)
        audit(shifts, water_pv, markers)


if __name__ == "__main__":
    main()
