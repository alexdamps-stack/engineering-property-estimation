"""Compare two release desktop_stress_cases binaries from the repository root."""

import argparse
import csv
import os
from pathlib import Path
from statistics import median
import subprocess
import sys


def measure(binary):
    run = subprocess.run(
        [binary.resolve(), "--exact", "hydrogen", "condensate", "methanol",
         "--nocapture", "--test-threads=1"],
        env=dict(os.environ, FLOW_BENCHMARK_DEFAULTS="1"),
        stdout=subprocess.PIPE, text=True,
    )
    if run.returncode:
        print(run.stdout, file=sys.stderr)
        run.check_returncode()
    cases = {}
    for line in run.stdout.splitlines():
        _, marker, row = line.partition("DEFAULT,")
        if marker:
            train, recipe, scale, upset, _, passes, _, units, _, us = row.split(",")
            key = train, recipe, scale, upset
            if key in cases:
                raise ValueError(f"duplicate stress point {key}")
            cases[key] = int(passes), int(units), int(us)
    if len(cases) != 24:
        raise ValueError(f"expected 24 stress points, got {len(cases)}")
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    binaries = args.before, args.after
    runs = [[], []]
    for i in range(6):
        for index in (i % 2, 1 - i % 2):
            sample = measure(binaries[index])
            if runs[0] and sample.keys() != runs[0][0].keys():
                raise ValueError("stress points differ between runs")
            runs[index].append(sample)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["train", "recipe", "scale", "upset", "before_passes", "after_passes",
                     "before_units", "after_units", "before_us", "after_us"])
    for key in sorted(runs[0][0]):
        row = list(key)
        for field in range(3):
            for group in runs:
                values = [run[key][field] for run in group]
                if field < 2 and len(set(values)) != 1:
                    raise ValueError(f"inconsistent work counts for {key}")
                row.append(values[0] if field < 2 else median(values))
        writer.writerow(row)


if __name__ == "__main__":
    main()
