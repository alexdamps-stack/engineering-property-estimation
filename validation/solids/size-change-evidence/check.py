"""Reproduce the observed-data comparisons using only Python's standard library."""

import csv
import math
import sys
from itertools import accumulate, pairwise
from pathlib import Path

HERE = Path(__file__).resolve().parent
SIEVES_MM = (1, 2, 4, 6.3, 8, 10)
CRUSHER_PASSING_TOL = 0.03
GRANULATOR_MEAN_TOL_UM = 25.0
GRANULATOR_STDDEV_TOL_UM = 30.0
SEED_VOLUME_MM3 = 0.01008


def read_csv(name):
    with (HERE / name).open(newline="", encoding="utf-8") as file:
        reader = csv.reader(file)
        next(reader)
        return list(reader)


def crusher_check():
    rows = read_csv("dolomite-figure-4.csv")
    curves = [
        (float(css), role, [(1537 - float(y)) / (1537 - 170) for y in pixels])
        for css, role, *pixels in rows
    ]
    calibration = [(css, passing) for css, role, passing in curves if role == "calibration"]
    table = read_csv("dolomite-table-2.csv")
    table_first = list(accumulate(float(row[1]) / 100 for row in table))[1:-1]
    plotted_first_error = max(abs(a - b) for a, b in zip(table_first, curves[-1][2], strict=True))
    print(f"8.5 mm Figure 4 vs. Table 2 Test 1 max difference: {100 * plotted_first_error:.3f} pp")
    # This is a digitization cross-check on a calibration setting, not a held-out result.
    if plotted_first_error > 0.002:
        raise ValueError("Figure 4 digitization disagrees with the tabulated Test 1")
    maximum_error = 0.0
    for css, role, observed in curves:
        if role != "holdout":
            continue
        low, high = next((lo, hi) for lo, hi in pairwise(calibration) if lo[0] < css < hi[0])
        fraction = (css - low[0]) / (high[0] - low[0])
        prediction = [a + fraction * (b - a) for a, b in zip(low[1], high[1], strict=True)]
        for sieve, measured, predicted in zip(SIEVES_MM, observed, prediction, strict=True):
            maximum_error = max(maximum_error, abs(predicted - measured))
            print(f"Crusher {css:3.1f} mm, sieve {sieve:4g} mm: "
                  f"observed {measured:.4f}, predicted {predicted:.4f}")
    passed = maximum_error <= CRUSHER_PASSING_TOL
    print(f"Crusher held-out maximum passing error: {100 * maximum_error:.2f} pp "
          f"({'PASS' if passed else 'FAIL'}, limit {100 * CRUSHER_PASSING_TOL:g} pp)")
    return passed


def number_moments(count_ratio, seed_um):
    """Conditional number distribution of a k-seed cluster, given a surviving cluster."""
    decay = math.log1p(-count_ratio)
    last = math.ceil(math.log(1e-16) / decay)
    sizes_and_weights = [
        (seed_um * k ** (1 / 3), count_ratio * math.exp((k - 1) * decay))
        for k in range(1, last + 1)
    ]
    mean = math.fsum(size * weight for size, weight in sizes_and_weights)
    variance = math.fsum(weight * (size - mean) ** 2 for size, weight in sizes_and_weights)
    return mean, math.sqrt(variance)


def fit_count_ratio(seed_um, observed_mean_um):
    low, high = 0.001, 0.999
    if not number_moments(high, seed_um)[0] < observed_mean_um < number_moments(low, seed_um)[0]:
        raise ValueError("Calibration mean is outside the numerical inversion bracket")
    for _ in range(50):
        middle = (low + high) / 2
        if number_moments(middle, seed_um)[0] > observed_mean_um:
            low = middle
        else:
            high = middle
    return (low + high) / 2


def granulator_check():
    rows = [
        (int(time), role, (507 - float(mean_y)) * 900 / (507 - 165),
         (590.5 - float(sd_y)) * 250 / (590.5 - 165))
        for time, role, mean_y, sd_y in read_csv("glass-beads-figures-2a-3a.csv")
    ]
    seed_um = (6 * SEED_VOLUME_MM3 / math.pi) ** (1 / 3) * 1000
    time, _, mean, _ = next(row for row in rows if row[1] == "calibration")
    ratio = fit_count_ratio(seed_um, mean)
    rate = (1 / ratio - 1) / time
    print(f"Granulator seed {seed_um:.2f} µm, inferred r({time} s) {ratio:.7f}, "
          f"effective exposure rate {rate:.7f} s^-1")
    mean_max, stddev_max = 0.0, 0.0
    for time, role, observed_mean, observed_stddev in rows:
        if role == "initial":
            continue
        mean, stddev = number_moments(1 / (1 + rate * time), seed_um)
        if role == "holdout":
            mean_max = max(mean_max, abs(mean - observed_mean))
        stddev_max = max(stddev_max, abs(stddev - observed_stddev))
        print(f"Granulator {time:4d} s: mean {observed_mean:.1f} -> {mean:.1f} µm, "
              f"stddev {observed_stddev:.1f} -> {stddev:.1f} µm (observed -> predicted)")
    passed = mean_max <= GRANULATOR_MEAN_TOL_UM and stddev_max <= GRANULATOR_STDDEV_TOL_UM
    print(f"Granulator maximum mean error {mean_max:.1f} µm (limit {GRANULATOR_MEAN_TOL_UM:g}), "
          f"stddev error {stddev_max:.1f} µm (limit {GRANULATOR_STDDEV_TOL_UM:g}): "
          f"{'PASS' if passed else 'FAIL'}")
    return passed


if __name__ == "__main__":
    crusher_passed = crusher_check()
    granulator_passed = granulator_check()
    sys.exit(0 if crusher_passed and granulator_passed else 1)
