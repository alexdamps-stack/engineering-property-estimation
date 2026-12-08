#!/usr/bin/env python3
"""Reproduce the KCl–water caloric and seeded-growth comparisons offline."""

import argparse
import json
import math
from pathlib import Path


HERE = Path(__file__).resolve().parent
DATA = json.loads((HERE / "observations.json").read_text(encoding="utf-8"))
WATER = json.loads((HERE / "water.json").read_text(encoding="utf-8"))["rows"]
ARCHER = DATA["archer_1999"]
T_REF = 298.15
R = 8.314462618
M_KCL = 0.074551
M_ANCHOR = 5.0
DEBYE_B = 1.2
WATER_H_REF = next(h for t, h, _ in WATER if t == T_REF)


def interpolate(rows, x):
    for (x0, y0), (x1, y1) in zip(rows, rows[1:]):
        if x0 <= x <= x1:
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0)
    raise ValueError(f"{x} outside the source table")


def a_phi(temperature):
    points = [(row[0], row[1]) for row in ARCHER["temperature_parameters"]]
    return sum(
        y * math.prod(
            (temperature - other_x) / (x - other_x)
            for other_x, _ in points if x != other_x
        )
        for x, y in points
    )


def ion_parameters(temperature):
    tau = temperature - T_REF
    theta = temperature - 225.0
    terms = [1.0, 0.01 * tau, 1e-5 * tau**2, 100 / theta,
             1000 / temperature, 1e6 / theta**3]
    return tuple(
        sum(c * term for c, term in zip(ARCHER[name], terms))
        for name in ("beta0", "beta1", "c")
    )


def excess_gibbs_over_rt(temperature, molality):
    """Archer Eq. 4 divided by RT and kg water, for a 1:1 salt."""
    root = math.sqrt(molality)
    x = 2 * root
    beta0, beta1, c = ion_parameters(temperature)
    g = 2 * (1 - (1 + x) * math.exp(-x)) / x**2
    return (-4 * molality * a_phi(temperature) * math.log1p(DEBYE_B * root)
            / DEBYE_B + 2 * molality**2 * (beta0 + beta1 * g + molality * c))


def derivative(function, x, step):
    return (function(x + step) - function(x - step)) / (2 * step)


def relative_apparent_h(temperature, molality):
    """Gibbs–Helmholtz derivative in J/mol, equivalent to Archer Eq. 8."""
    slope = derivative(lambda t: excess_gibbs_over_rt(t, molality), temperature, 0.01)
    return -R * temperature**2 * slope / molality


def anchor_cp(temperature):
    b41, b42, b43 = ARCHER["cp5"]
    return 1000 * M_ANCHOR * (b41 + 0.01 * b42 * temperature
                               + 1e-5 * b43 * temperature**2)


def anchor_h_increment(temperature):
    # Simpson integration is exact for Archer's quadratic heat capacity.
    average_cp = (anchor_cp(T_REF) + 4 * anchor_cp((temperature + T_REF) / 2)
                  + anchor_cp(temperature)) / 6
    return average_cp * (temperature - T_REF)


def water_h_increment(temperature):
    """Hermite interpolation through NIST liquid-water H and Cp."""
    for (t0, h0, cp0), (t1, h1, cp1) in zip(WATER, WATER[1:]):
        if t0 <= temperature <= t1:
            t = (temperature - t0) / (t1 - t0)
            fraction = t * t * (3 - 2 * t)
            slopes = (t1 - t0) * t * (1 - t) * ((1 - t) * cp0 - t * cp1)
            return 1000 * (h0 + fraction * (h1 - h0) + slopes - WATER_H_REF)
    raise ValueError(f"{temperature} K outside the water table")


def aqueous_standard_h(temperature):
    return (ARCHER["solution_enthalpy_at_infinite_dilution"]
            + relative_apparent_h(T_REF, M_ANCHOR)
            + (anchor_h_increment(temperature) - water_h_increment(temperature))
            / M_ANCHOR - relative_apparent_h(temperature, M_ANCHOR))


def liquid_h(temperature, molality):
    """J/kg water relative to pure water and crystalline KCl at 298.15 K."""
    return (water_h_increment(temperature)
            + molality * (aqueous_standard_h(temperature)
                          + relative_apparent_h(temperature, molality)))


def solid_h(temperature):
    """J/mol anhydrous KCl relative to the crystal at 298.15 K."""
    return 1000 * (interpolate(ARCHER["solid_enthalpy"], temperature)
                   - interpolate(ARCHER["solid_enthalpy"], T_REF))


def cooling_comparisons():
    for temperature, _, beta0, beta1, c_1000 in ARCHER["temperature_parameters"]:
        values = ion_parameters(temperature)
        for index, (value, printed) in enumerate(zip(values, (beta0, beta1, c_1000 / 1000))):
            # One printed beta1 differs from the Table 4 coefficient evaluation.
            if temperature == 323.15 and index == 1:
                require_close("Archer Table 5 printed beta1 discrepancy",
                              value - printed, -2.05e-5, 6e-8)
            else:
                require_close("Archer Table 5", value, printed, 6e-7, report=False)
    for temperature, known_increment in ARCHER["standard_aqueous_enthalpy"]:
        if 298.15 <= temperature <= 348.15:
            computed = aqueous_standard_h(temperature) - aqueous_standard_h(T_REF)
            require_close(f"Archer Table 6 at {temperature} K",
                          computed, 1000 * known_increment, 20)
    for temperature, molality, observed in DATA["toner_catling_2017"]["rows"]:
        cp = derivative(lambda t: liquid_h(t, molality), temperature, 0.02) / (
            1000 * (1 + M_KCL * molality))
        require_close(f"Toner and Catling Cp at {temperature} K, {molality} m",
                      cp, observed, 0.022 * observed)
    for molality, observed, uncertainty in DATA["vikegard_2021"]["rows"]:
        heat_of_solution = liquid_h(T_REF, molality) / (1000 * M_KCL * molality)
        require_close(f"Vikegård heat of solution at {molality} m",
                      heat_of_solution, observed, 2 * uncertainty + 1.8)
    for temperature, molality, published in DATA["pabalan_pitzer_1988"]["rows"]:
        if temperature > 348.15:
            continue
        cp_phi = derivative(
            lambda t: aqueous_standard_h(t) + relative_apparent_h(t, molality),
            temperature, 0.02)
        require_close(f"Pabalan and Pitzer Cp,phi at {temperature} K, {molality} m",
                      cp_phi, published, 10.0)

    cases = {}
    for name, ti, mi, to, mo, seeds in DATA["cooling_cases"]["rows"]:
        duty = (liquid_h(to, mo) + (seeds + mi - mo) * solid_h(to)
                - liquid_h(ti, mi) - seeds * solid_h(ti))
        # Equivalent Hess path through liquid and solid at the reference temperature.
        inlet_sensible = liquid_h(T_REF, mi) - liquid_h(ti, mi) - seeds * solid_h(ti)
        isothermal = liquid_h(T_REF, mo) - liquid_h(T_REF, mi)
        outlet_sensible = (liquid_h(to, mo) - liquid_h(T_REF, mo)
                           + (seeds + mi - mo) * solid_h(to))
        require_close(f"{name} Hess path", duty,
                      inlet_sensible + isothermal + outlet_sensible, 1e-8, report=False)
        cases[name] = {
            "duty_j_per_kg_water": duty,
            "new_crystals_kg_per_kg_water": (mi - mo) * M_KCL,
            "solid_sensible_j_per_kg_water": ((seeds + mi - mo) * solid_h(to)
                                              - seeds * solid_h(ti)),
        }
    return cases


def log_gamma(temperature, molality):
    # The 1:1 mean activity coefficient follows from differentiating G^E / RT.
    return 0.5 * derivative(
        lambda m: excess_gibbs_over_rt(temperature, m), molality, 0.0001)


def affinity(temperature, bulk_m, saturated_m):
    return (math.log(bulk_m / saturated_m) + log_gamma(temperature, bulk_m)
            - log_gamma(temperature, saturated_m))


def bulk_molality(temperature, saturation_m, target_affinity):
    low, high = saturation_m, saturation_m + 0.2
    for _ in range(32):
        trial = (low + high) / 2
        if affinity(temperature, trial, saturation_m) < target_affinity:
            low = trial
        else:
            high = trial
    return (low + high) / 2


def require_close(label, value, reference, tolerance, *, report=True):
    if report:
        print(f"{label}: {value:.8g} vs {reference:.8g}; "
              f"difference {value - reference:+.5g}, tolerance {tolerance:.5g}")
    if abs(value - reference) > tolerance:
        raise ValueError(f"{label} exceeds tolerance")


def growth_comparisons():
    data = DATA["lopes_farelo_2006"]
    coefficients = {
        (void, temperature, size, minutes): published / 100
        for void, temperature, size, minutes, published, _, _ in data["rows"]
    }

    def coefficient(temperature, minutes):
        return coefficients[0.93, temperature, 519, minutes]

    # Fit on the 3, 5 and 20 minute observations at 303 K and withhold 12.5 min.
    exposure = [(minutes, minutes * coefficient(303, minutes)) for minutes in (3, 5, 20)]
    estimate = interpolate(exposure, 12.5) / 12.5
    require_close("Lopes 2006 held-out 12.5 min coefficient", estimate,
                  coefficient(303, 12.5), 0.30 * coefficient(303, 12.5))
    for minutes in (5, 20):
        # Arrhenius interpolation linear in reciprocal absolute temperature.
        calibration = [(1 / t, math.log(coefficient(t, minutes))) for t in (313, 303)]
        estimate = math.exp(interpolate(calibration, 1 / 308))
        require_close(f"Lopes 2006 held-out 308 K, {minutes} min coefficient",
                      estimate, coefficient(308, minutes), 0.15 * coefficient(308, minutes))

    points = DATA["lopes_et_al_1999"]["rows"]
    calibration = [(x, y) for x, y, role in points if role == "calibration"]
    slope = sum(x * y for x, y in calibration) / sum(x**2 for x, _ in calibration)
    for x, observed, role in points:
        if role == "holdout":
            require_close(f"Lopes 1999 held-out affinity {x}", slope * x,
                          observed, 0.32 * observed + 0.5e-6)

    examples = []
    for temperature, saturation_m in [(303, 4.97), (308, 5.16), (313, 5.36)]:
        for minutes in (5, 20):
            for target in (0.001, 0.006):
                molality = bulk_molality(temperature, saturation_m, target)
                rate = coefficient(temperature, minutes) * target
                delta_um = 1e6 * data["shape_factor_by_seed_um"]["519"] * rate * minutes * 60 / (
                    data["crystal_density_kg_m3"])
                mass_ratio = (1 + delta_um / 519)**3
                examples.append({
                    "temperature_k": temperature,
                    "saturated_mol_kg_water": saturation_m,
                    "bulk_mol_kg_water": molality,
                    "activity_log_ratio": target,
                    "minutes": minutes,
                    "mass_rate_kg_m2_s": rate,
                    "size_increment_um": delta_um,
                    "final_to_initial_mass_ratio": mass_ratio,
                })
    return examples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write-expected", action="store_true",
                        help="replace expected.json after reviewing source changes")
    args = parser.parse_args()
    result = {"cooling_cases": cooling_comparisons(), "growth_cases": growth_comparisons()}
    expected_path = HERE / "expected.json"
    if args.write_expected:
        expected_path.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    else:
        expected = json.loads(expected_path.read_text(encoding="utf-8"))
        for case, values in result["cooling_cases"].items():
            for key, value in values.items():
                require_close(f"{case} {key}", value, expected["cooling_cases"][case][key],
                              1e-5 if key.startswith("duty") else 1e-9, report=False)
        if len(result["growth_cases"]) != len(expected["growth_cases"]):
            raise ValueError("Growth fixture row count changed")
        for index, row in enumerate(result["growth_cases"]):
            for key, value in row.items():
                require_close(f"growth row {index} {key}", value,
                              expected["growth_cases"][index][key], 1e-8, report=False)
    print(json.dumps(result["cooling_cases"], indent=2))


if __name__ == "__main__":
    main()
