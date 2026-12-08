#!/usr/bin/env python3
"""Reproduce the solids reference fixtures with the Python standard library."""

import argparse
from fractions import Fraction
import json
import math
from pathlib import Path


ROOT = Path(__file__).resolve().parent


def read_json(name):
    return json.loads((ROOT / name).read_text(encoding="utf-8"))


def per_second(rates_kg_h):
    return [rate / 3600 for rate in rates_kg_h]


def fractions(values):
    return [Fraction(str(value)) for value in values]


def split_fixture(config):
    feed_total = Fraction(config["feed_total_kg_h"])

    def split(feed_fractions, collection_fractions):
        feed = [feed_total * share for share in fractions(feed_fractions)]
        coarse = [flow * efficiency for flow, efficiency in
                  zip(feed, fractions(collection_fractions), strict=True)]
        fines = [flow - recovered for flow, recovered in zip(feed, coarse, strict=True)]
        coarse_total = sum(coarse)
        fines_total = sum(fines)
        return {
            "feed_kg_s": per_second(feed),
            "coarse_kg_s": per_second(coarse),
            "fines_kg_s": per_second(fines),
            "coarse_total_kg_s": coarse_total / 3600,
            "fines_total_kg_s": fines_total / 3600,
            "coarse_recovery_fraction": coarse_total / feed_total,
            "coarse_psd_mass_fraction": [flow / coarse_total for flow in coarse]
            if coarse_total else None,
            "fines_psd_mass_fraction": [flow / fines_total for flow in fines]
            if fines_total else None,
        }

    return {
        "report": split(config["feed_mass_fraction"], config["coarse_collection_fraction"]),
        "changed_feed": split(config["changed_feed_mass_fraction"],
                              config["coarse_collection_fraction"]),
        "zero_coarse": split(config["feed_mass_fraction"], [0, 0, 0]),
    }


def recycle_fixture(config, tolerance):
    previous = fractions(config["previous_kg_h"])
    candidate = fractions(config["candidate_kg_h"])
    residual = per_second([new - old for old, new in zip(previous, candidate, strict=True)])
    max_residual = max(map(abs, residual))
    bulk_residual = (sum(candidate) - sum(previous)) / 3600

    # M = F + R, R = r M. The only external material outlet is (1 - r) M.
    recycle_fraction = Fraction(str(config["bulk_recycle_split_fraction"]))
    fresh = fractions(config["closed_loop_fresh_feed_kg_h"])
    mixed = [flow / (1 - recycle_fraction) for flow in fresh]
    recycled = [flow * recycle_fraction for flow in mixed]
    product = [flow * (1 - recycle_fraction) for flow in mixed]
    return {
        "equal_total_different_bins": {
            "previous_kg_s": per_second(previous),
            "candidate_kg_s": per_second(candidate),
            "previous_total_kg_s": sum(previous) / 3600,
            "candidate_total_kg_s": sum(candidate) / 3600,
            "signed_bulk_residual_kg_s": bulk_residual,
            "signed_bin_residuals_kg_s": residual,
            "max_absolute_bin_residual_kg_s": max_residual,
            "bulk_only_would_converge": abs(bulk_residual) <= tolerance,
            "size_resolved_converged": max_residual <= tolerance,
        },
        "mixer_bulk_splitter_fixed_point": {
            "fresh_kg_s": per_second(fresh),
            "mixed_kg_s": per_second(mixed),
            "recycled_kg_s": per_second(recycled),
            "product_kg_s": per_second(product),
            "tear_bin_residuals_kg_s": per_second(
                [recycle_fraction * (feed + recycle) - recycle
                 for feed, recycle in zip(fresh, recycled, strict=True)]
            ),
            "external_bin_balance_kg_s": per_second(
                [feed - out for feed, out in zip(fresh, product, strict=True)]
            ),
        },
    }


def shepherd_lapple_heads(inlet_area, outlet_diameter):
    return 16 * inlet_area / outlet_diameter ** 2


def pressure_drop_pa(velocity, gas_density, pressure_heads):
    return pressure_heads * gas_density * velocity ** 2 / 2


def cyclone_fixture(config, measured, tolerances):
    geometry = measured["apparatus"]["geometry_m"]
    body = geometry["D"]
    outlet = geometry["De"]
    inlet_height = geometry["a"]
    inlet_width = geometry["b"]
    immersion = geometry["S"]
    height = geometry["H"]
    cylinder = geometry["h"]
    spigot = geometry["B"]
    area = inlet_height * inlet_width
    outlet_ratio = outlet / body
    raw_length = 2.3 * outlet * (body ** 2 / area) ** (1 / 3)
    length = min(raw_length, height - immersion)
    cone_penetration = immersion + length - cylinder
    cone_diameter = body - (body - spigot) * cone_penetration / (height - cylinder)
    cone_ratio = cone_diameter / body
    geometry_factor = math.pi * body ** 2 / area * (
        2 * (1 - outlet_ratio ** 2) * (immersion - inlet_height / 2) / body
        + cone_penetration / (3 * body) * (1 + cone_ratio + cone_ratio ** 2)
        + (cylinder - outlet_ratio ** 2 * length - immersion) / body
    )
    temperature = config["nominal_air_temperature_k"]
    vortex_exponent = 1 - (1 - 0.67 * body ** 0.14) * (temperature / 283) ** 0.3
    gas_density = config["nominal_air_density_kg_m3"]
    particle_density = measured["apparatus"]["particle_density_kg_m3"]
    viscosity = config["nominal_air_dynamic_viscosity_pa_s"]
    pressure_heads = shepherd_lapple_heads(area, outlet)
    effective_turns = config["comparison_grade_lapple_effective_turns"]

    def leith_licht(velocity, diameter):
        inertia = (particle_density * diameter ** 2 * velocity * (vortex_exponent + 1)
                   / (18 * viscosity * body))
        return -math.expm1(-2 * (geometry_factor * inertia) ** (1 / (2 * vortex_exponent + 2)))

    def lapple_cut_diameter(velocity):
        return math.sqrt(9 * viscosity * inlet_width / (
            2 * math.pi * effective_turns * velocity * (particle_density - gas_density)
        ))

    def pressure_drop(velocity):
        return pressure_drop_pa(velocity, gas_density, pressure_heads)

    grade_data = measured["grade_efficiency"]
    grade_velocity = grade_data["inlet_velocity_m_s"]
    cut_diameter = lapple_cut_diameter(grade_velocity)
    grade_comparison = []
    for row in grade_data["rows"]:
        diameter = row["nominal_midpoint_um"] * 1e-6
        observed = row["efficiency_fraction"]
        leith = leith_licht(grade_velocity, diameter)
        lapple = 1 / (1 + (cut_diameter / diameter) ** 2)
        grade_comparison.append({
            "diameter_m": diameter,
            "leith_licht_fraction": leith,
            "leith_licht_minus_observed": leith - observed,
            "lapple_fraction": lapple,
            "lapple_minus_observed": lapple - observed,
        })

    pressure_comparison = []
    for row in measured["pressure_drop"]["rows"]:
        velocity = row["inlet_velocity_m_s"]
        observed = row["pressure_drop_pa"]
        predicted = pressure_drop(velocity)
        pressure_comparison.append({
            "velocity_m_s": velocity,
            "gas_volume_flow_m3_s": area * velocity,
            "shepherd_lapple_pa": predicted,
            "predicted_minus_observed_pa": predicted - observed,
            "relative_error": (predicted - observed) / observed,
        })

    max_leith_error = max(abs(row["leith_licht_minus_observed"]) for row in grade_comparison)
    max_lapple_error = max(abs(row["lapple_minus_observed"]) for row in grade_comparison)
    max_pressure_error = max(abs(row["relative_error"]) for row in pressure_comparison)
    grade_screen = tolerances["experimental_grade_screen_absolute_fraction"]
    pressure_screen = tolerances["experimental_pressure_screen_relative"]

    diameters = config["synthetic_representative_diameters_m"]
    loading = config["synthetic_loading_kg_m3"]
    synthetic = {}
    for case in config["synthetic_case_inputs"]:
        velocity = case["velocity_m_s"]
        gas_flow = area * velocity
        grade = [leith_licht(velocity, diameter) for diameter in diameters]
        feed = [loading * gas_flow * share for share in case["mass_fractions"]]
        captured = [mass * fraction for mass, fraction in zip(feed, grade, strict=True)]
        escaped = [mass - caught for mass, caught in zip(feed, captured, strict=True)]
        synthetic[case["id"]] = {
            "gas_volume_flow_m3_s": gas_flow,
            "pressure_drop_pa": pressure_drop(velocity),
            "grade_fraction": grade,
            "particle_feed_kg_s": feed,
            "captured_kg_s": captured,
            "outlet_fines_kg_s": escaped,
            "outlet_fines_total_kg_s": sum(escaped),
            "outlet_fines_concentration_kg_m3": sum(escaped) / gas_flow,
            "overall_mass_collection_fraction": sum(captured) / sum(feed),
        }

    return {
        "inlet_area_m2": area,
        "natural_vortex_length_m": raw_length,
        "effective_vortex_length_m": length,
        "cone_diameter_at_vortex_end_m": cone_diameter,
        "leith_licht_geometry_factor": geometry_factor,
        "vortex_exponent": vortex_exponent,
        "lapple_cut_diameter_at_15_m_s_m": cut_diameter,
        "shepherd_lapple_pressure_heads": pressure_heads,
        "grade_comparison": grade_comparison,
        "pressure_comparison": pressure_comparison,
        "experimental_screen": {
            "leith_licht_max_absolute_grade_error_fraction": max_leith_error,
            "leith_licht_pass": max_leith_error <= grade_screen,
            "lapple_max_absolute_grade_error_fraction": max_lapple_error,
            "lapple_pass": max_lapple_error <= grade_screen,
            "shepherd_lapple_max_absolute_relative_pressure_error": max_pressure_error,
            "shepherd_lapple_pass": max_pressure_error <= pressure_screen,
        },
        "synthetic_gas_rate_and_psd_sweep": synthetic,
    }


def loading_sweep(config, pilot, tolerances):
    gas_flow = pilot["ambient_air_volume_flow_m3_h"] / 3600
    fines_tolerance = tolerances["dry_outlet_fines_screen_relative"]
    recovery_tolerance = tolerances["dry_bulk_collection_screen_absolute_fraction"]
    published_exponent = config["smolik_published_exponent"]
    results = {}
    for label, sample in pilot["samples"].items():
        anchor, *targets = sample["runs"]
        rows = []
        for target in targets:
            loading = target["inlet_mg_m3"]
            measured_fines = target["outlet_fines_mg_m3"]
            measured_collection = target["observed_bulk_collection_fraction"]
            concentration_ratio = anchor["inlet_mg_m3"] / loading
            anchor_penetration = 1 - anchor["observed_bulk_collection_fraction"]
            penetration = anchor_penetration * concentration_ratio ** published_exponent
            calculated_fines = loading * penetration
            fines_error = (calculated_fines - measured_fines) / measured_fines
            recovery_error = 1 - penetration - measured_collection
            fitted_penetration = (
                anchor_penetration * concentration_ratio ** sample["author_fitted_smolik_exponent"]
            )
            rows.append({
                "holdout_run_id": target["run_id"],
                "inlet_loading_kg_m3": loading * 1e-6,
                "observed_fines_concentration_kg_m3": measured_fines * 1e-6,
                "estimated_observed_fines_kg_s_at_nominal_gas_flow": measured_fines * 1e-6 * gas_flow,
                "held_out_published_exponent": {
                    "bulk_collection_fraction": 1 - penetration,
                    "bulk_collection_error_fraction": recovery_error,
                    "bulk_collection_screen_pass": abs(recovery_error) <= recovery_tolerance,
                    "fines_concentration_kg_m3": calculated_fines * 1e-6,
                    "relative_fines_error": fines_error,
                    "fines_screen_pass": abs(fines_error) <= fines_tolerance,
                },
                "descriptive_author_fitted_exponent": {
                    "bulk_collection_fraction": 1 - fitted_penetration,
                    "fines_concentration_kg_m3": loading * fitted_penetration * 1e-6,
                },
            })
        results[label] = {"measured_anchor_run_id": anchor["run_id"], "comparisons": rows}
    return {"nominal_gas_volume_flow_m3_s": gas_flow, "samples": results}


def dry_cyclone_fixture(config, observations, tolerances):
    stairmand = observations["stairmand_fly_ash"]
    geometry = stairmand["geometry_m"]
    area = geometry["inlet_height"] * geometry["inlet_width"]
    heads = shepherd_lapple_heads(area, geometry["vortex_finder_diameter"])
    gas_density = config["stairmand_nominal_air_density_kg_m3"]
    pressure_tolerance = tolerances["experimental_pressure_screen_relative"]
    pressure_rows = []
    for row in stairmand["rows"]:
        velocity = row["velocity_m_s"]
        measured_drop = row["measured_pressure_drop_pa"]
        calculated_drop = pressure_drop_pa(velocity, gas_density, heads)
        relative_error = (calculated_drop - measured_drop) / measured_drop
        gas_flow = area * velocity
        feed_mass = gas_flow * stairmand["nominal_average_inlet_loading_kg_m3"]
        pressure_rows.append({
            "inlet_velocity_m_s": velocity,
            "gas_volume_flow_m3_s_from_geometry": gas_flow,
            "nominal_feed_dust_kg_s": feed_mass,
            "unrecovered_feed_kg_s_by_difference": feed_mass * (
                1 - row["observed_bulk_collection_fraction"]
            ),
            "measured_pressure_drop_pa": measured_drop,
            "untuned_shepherd_lapple_pressure_drop_pa": calculated_drop,
            "relative_pressure_error": relative_error,
            "pressure_screen_pass": abs(relative_error) <= pressure_tolerance,
        })
    return {
        "hurricane_mk_loading_sweep": loading_sweep(config, observations["hurricane_mk_pilot"],
                                                   tolerances),
        "stairmand_fly_ash": {"shepherd_lapple_pressure_heads": heads, "comparisons": pressure_rows},
    }


def compare(actual, expected, tolerances, path="root"):
    if isinstance(actual, dict) and isinstance(expected, dict) and actual.keys() == expected.keys():
        for key in actual:
            compare(actual[key], expected[key], tolerances, f"{path}.{key}")
        return
    if isinstance(actual, list) and isinstance(expected, list) and len(actual) == len(expected):
        for index, (value, wanted) in enumerate(zip(actual, expected, strict=True)):
            compare(value, wanted, tolerances, f"{path}[{index}]")
        return
    if type(actual) in (float, int, Fraction) and type(expected) in (float, int):
        if math.isclose(actual, expected, rel_tol=tolerances["computed_fixture_relative"],
                        abs_tol=tolerances["computed_fixture_absolute"]):
            return
    elif type(actual) is type(expected) and actual == expected:
        return
    raise SystemExit(f"{path}: computed {actual!r}, expected {expected!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--write", action="store_true", help="regenerate the computed fixture")
    mode.add_argument("--check", action="store_true", help="check the locked computed fixture")
    args = parser.parse_args()

    config = read_json("manifest.json")
    tolerances = config["tolerances"]
    observations = read_json(config["published_cyclone_observations"])
    result = {
        "split": split_fixture(config["split"]),
        "recycle": recycle_fixture(config["recycle"], tolerances["recycle_acceptance_kg_s_per_bin"]),
        "cyclone": cyclone_fixture(config["cyclone"], observations, tolerances),
    }
    dry_observations = read_json(config["published_dry_cyclone_observations"])
    dry_result = dry_cyclone_fixture(config["dry_cyclone"], dry_observations, tolerances)
    for output, fixture in (
        (config["computed_fixture"], result),
        (config["computed_dry_cyclone_fixture"], dry_result),
    ):
        if args.write:
            payload = json.dumps(fixture, indent=2, allow_nan=False, default=float)
            (ROOT / output).write_text(payload + "\n", encoding="utf-8", newline="\n")
            print(f"Wrote {output}")
        else:
            compare(fixture, read_json(output), tolerances, path=output)
            print(f"Matched {output}")


if __name__ == "__main__":
    main()
