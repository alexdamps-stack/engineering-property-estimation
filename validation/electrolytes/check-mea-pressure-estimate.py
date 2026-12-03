#!/usr/bin/env python3
"""Replay the MEA pressure estimate on construction and withheld simulator points."""

import argparse
import hashlib
import json
import math
import re
import statistics
import sys
from pathlib import Path

import mea_pressure_estimate as model


HERE = Path(__file__).resolve().parent
FIXTURE = HERE.parent / "fixtures/mea-pressure-estimate-v1.json"
CCSI_TUTORIAL_SHA256 = "8deee4ea38fb0f2166dda79d2f2b40a98018c4b171e7ff8c469760f065a220b9"
HYSYS_PDF_SHA256 = "8888065c16547b9652a93f1f5145672e6ff613a5097ea6fd45842f4b95b21622"
GRAPH_READING_LOG10 = 0.05
TOLERANCES = {
    "relative_replay": 1e-12,
    "absolute_replay": 1e-12,
    "relative_knot_continuity": 1e-12,
    "nominal_screening_factor": model.SCREENING_FACTOR,
    "hysys_graph_reading_log10": GRAPH_READING_LOG10,
}
# Independent-of-construction reads from the same vendor curves, Pa.
HYSYS_CHECK_PA = {0.35: (53.0, 2600.0, 67000.0), 0.45: (440.0, 17000.0, 300000.0)}
# CCSI Table 1, CO₂ feed in mol/h and partial pressure in kPa.
CCSI_ROWS = {5: (0.013611, 0.02339), 6: (0.016889, 0.06171),
             7: (0.020167, 0.21295), 8: (0.023444, 1.47244)}


def xu_rochelle_pa(temperature_k, loading):
    # Xu and Rochelle, Table 2 for MEA.
    alpha = loading
    return math.exp(39.3 - 19*alpha**2 + (-12155 + 1105*alpha + 12800*alpha**2)/temperature_k)


def verify_ccsi_tutorial(path):
    source = path.read_bytes()
    if hashlib.sha256(source).hexdigest() != CCSI_TUTORIAL_SHA256:
        raise ValueError("CCSI tutorial does not match the pinned source")
    tutorial = source.decode("utf-8")
    table = tutorial.split("**Table 1: Results of VLE Sensitivity Block**", 1)[1]
    table = table.split("4. From this example", 1)[0]
    observations = {
        int(row): (float(carbon), float(pressure))
        for row, carbon, pressure in re.findall(r"^\| (\d+)\s+\| OK\s+\| (\S+)\s+\| (\S+) \|$", table, re.M)
        if int(row) in (5, 6, 7, 8)
    }
    assert observations == CCSI_ROWS


def hysys_rows():
    for i, t in enumerate(model.T_K):
        for a, pressure in zip(model.LOADING, model.HYSYS_ANCHORS_PA[i]):
            yield t, a, pressure, "construction"
        yield t, 0.35, HYSYS_CHECK_PA[0.35][i], "withheld_same_curve"
        yield t, 0.45, HYSYS_CHECK_PA[0.45][i], "reserved_extrapolation_diagnostic"


def verify_hysys_pdf(path, wheel):
    """Optionally reproduce the approximate reads from the existing public PDF."""
    if hashlib.sha256(path.read_bytes()).hexdigest() != HYSYS_PDF_SHA256:
        raise ValueError("HYSYS PDF does not match the previously audited source")
    if wheel is not None:
        sys.path.insert(0, str(wheel))
    from pypdf import PdfReader

    page = PdfReader(path).pages[6]
    operations = page.get_contents().operations
    x_axis = statistics.linear_regression(
        [0.0, 0.2, 0.4, 0.6, 0.8, 1.0, 1.2],
        [325.1342, 353.3371, 381.8881, 410.0911, 438.6421, 466.8451, 495.3961],
    )
    y_axis = statistics.linear_regression([192.8318, 163.5844, 134.3374, 105.4374, 76.1904], [-3, -1, 1, 3, 5])

    def pressure(op_index, loading):
        transform, translation = operations[op_index-1]
        assert translation == b"cm" and transform[:4] == [1, 0, 0, 1]
        dx, dy = map(float, transform[-2:])
        xy, move = operations[op_index]
        assert move == b"m"
        point = tuple(map(float, xy))
        x = x_axis.intercept + x_axis.slope*loading - dx
        for args, op in operations[op_index+1:]:
            if op != b"c":
                break
            a = tuple(map(float, args))
            if a[-2] >= x:
                def bezier(t, coord):
                    s = 1-t
                    return s**3*point[coord] + 3*s**2*t*a[coord] + 3*s*t*t*a[coord+2] + t**3*a[coord+4]

                lo, hi = 0.0, 1.0
                for _ in range(40):
                    mid = (lo + hi)/2
                    if bezier(mid, 0) < x:
                        lo = mid
                    else:
                        hi = mid
                y_top = float(page.mediabox.height) - dy - bezier((lo + hi)/2, 1)
                return 1000*10**(y_axis.intercept + y_axis.slope*y_top)
            point = a[-2:]
        raise ValueError(f"Vendor trace has no pressure at loading {loading:g}")

    path_indices = dict(zip(model.T_K, (161, 191, 222), strict=True))
    for t, loading, reported, _ in hysys_rows():
        read = pressure(path_indices[t], loading)
        assert abs(math.log10(read/reported)) <= GRAPH_READING_LOG10


def check_domain():
    tl, tm, th = model.T_K
    alo, ahi = model.LOADING
    grid_t = [tl + i*(th-tl)/40 for i in range(41)]
    grid_a = [alo + i*(ahi-alo)/40 for i in range(41)]

    def p(t, a):
        return model.estimate_co2_pressure(t, a).pressure_pa

    def increases(values):
        return all(0 < a < b for a, b in zip(values, values[1:]))

    assert all(increases([p(t, a) for t in grid_t]) for a in grid_a)
    assert all(increases([p(t, a) for a in grid_a]) for t in grid_t)
    for t, a in ((tl, alo), (tl, ahi), (th, alo), (th, ahi)):
        estimate = model.estimate_co2_pressure(t, a)
        assert 0 < estimate.screening_lower_pa < estimate.pressure_pa < estimate.screening_upper_pa < math.inf
    assert all(math.isclose(p(t, a), desired, rel_tol=1e-12) for t, anchors in zip(
        model.T_K[1:], model.HYSYS_ANCHORS_PA[1:],
    ) for a, desired in zip(model.LOADING, anchors))
    for a in grid_a:
        mid = p(tm, a)
        for adjacent in (math.nextafter(tm, -math.inf), math.nextafter(tm, math.inf)):
            assert math.isclose(mid, p(adjacent, a), rel_tol=TOLERANCES["relative_knot_continuity"])
    for args in (
        (math.nextafter(tl, -math.inf), alo), (math.nextafter(th, math.inf), ahi),
        (tl, math.nextafter(alo, -math.inf)), (th, math.nextafter(ahi, math.inf)),
        (tm, 0.45), (float("nan"), alo), (tm, float("inf")),
    ):
        try:
            model.estimate_co2_pressure(*args)
        except ValueError:
            continue
        raise AssertionError(f"Out-of-domain query accepted: {args}")


def case(source, t, a, observed, role):
    inside = model.LOADING[0] <= a <= model.LOADING[1]
    estimate = model.estimate_co2_pressure(t, a).pressure_pa if inside else math.exp(model._log_pressure_pa(t, a))
    baseline = xu_rochelle_pa(t, a)
    return {
        "source": source, "role": role, "temperature_k_nominal": t, "loading_mol_per_mol": a,
        "inside_callable_domain": inside, "reported_pressure_pa": observed,
        "estimate_pa": estimate, "xu_rochelle_pa": baseline,
        "estimate_signed_error_percent": 100*(estimate/observed-1),
        "xu_rochelle_signed_error_percent": 100*(baseline/observed-1),
    }


def worst_factor(rows, field):
    return max(max(row[field]/row["reported_pressure_pa"], row["reported_pressure_pa"]/row[field]) for row in rows)


def audit():
    check_domain()
    assert tuple(CCSI_ROWS[i] for i in (5, 7)) == model.CCSI_COLD_SUPPORT
    roles = {5: "construction_bracket", 6: "withheld_cold_row", 7: "construction_bracket",
             8: "reserved_extrapolation_diagnostic"}
    rows = [
        case(f"CCSI Table 1 row {i}", model.T_K[0], model._ccsi_loading(flow), 1000*p, roles[i])
        for i, (flow, p) in CCSI_ROWS.items()
    ]
    rows.extend(case("HYSYS Figure 4 curve read", *row) for row in hysys_rows())
    inside = [row for row in rows if row["inside_callable_domain"]]
    checks = [row for row in inside if row["role"] != "construction"]
    outside = [row for row in rows if row["role"] == "reserved_extrapolation_diagnostic"]
    return {
        "schema": "mea-pressure-estimate-1",
        "inputs_sha256": {"ccsi_tutorial": CCSI_TUTORIAL_SHA256, "hysys_pdf": HYSYS_PDF_SHA256},
        "tolerances": TOLERANCES,
        "basis": {"unloaded_mea_mass_fraction_nominal": 0.30, "temperature_range_k": [model.T_K[0], model.T_K[-1]],
                  "apparent_loading_range_mol_per_mol": list(model.LOADING)},
        "nominal_allowance_applied_to_supported_queries": True,
        "nominal_withheld_checks_meet_screening_factor": worst_factor(checks, "estimate_pa") <= model.SCREENING_FACTOR,
        "max_symmetric_error_factor": {
            group: {field: worst_factor(subset, field) for field in ("estimate_pa", "xu_rochelle_pa")}
            for group, subset in (("all_inside", inside), ("withheld_inside", checks), ("reserved_outside", outside))
        },
        "worked_example_353_15_k_0_35": model.estimate_co2_pressure(353.15, 0.35)._asdict(),
        "comparisons": rows,
    }


def compare(actual, expected):
    if isinstance(expected, dict):
        return actual.keys() == expected.keys() and all(compare(actual[k], v) for k, v in expected.items())
    if isinstance(expected, list):
        return len(actual) == len(expected) and all(compare(a, b) for a, b in zip(actual, expected))
    if isinstance(expected, float):
        return math.isclose(actual, expected, abs_tol=TOLERANCES["absolute_replay"], rel_tol=TOLERANCES["relative_replay"])
    return actual == expected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ccsi-tutorial", type=Path, help="optionally verify the pinned CCSI rows")
    parser.add_argument("--hysys-pdf", type=Path, help="optionally verify the existing plot reads with pypdf")
    parser.add_argument("--pypdf-wheel", type=Path, help="use an existing pypdf wheel without installation")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    result = audit()
    if args.ccsi_tutorial:
        verify_ccsi_tutorial(args.ccsi_tutorial)
    if args.hysys_pdf:
        verify_hysys_pdf(args.hysys_pdf, args.pypdf_wheel)
    if args.check:
        expected = json.loads(FIXTURE.read_text(encoding="utf-8"))
        if not compare(result, expected):
            raise SystemExit("MEA pressure-only comparison differs from the frozen replay")
        print("PASS: MEA pressure estimate endpoints, monotonicity, bounds and comparison")
    else:
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
