"""Offline comparison of Takahashi's chart with trace carbon dioxide in nitrogen."""

from bisect import bisect_left
from math import sqrt
from statistics import fmean


ATMOSPHERE_PA = 101_325.0
FULLER_MAX_PRESSURE_PA = 2.0e6
NITROGEN_TC_K = 126.192
NITROGEN_PC_PA = 3_395_800.0

# Takahashi (1974), p. 419, Table 2. Pr, asymptote, A, B, C, E.
# E is immaterial and set to zero where the source gives C = 0 and leaves E blank.
CHART = (
    (0.1, 1.01, 0.038042, 1.52267, 0.0, 0.0),
    (0.2, 1.01, 0.067433, 2.16794, 0.0, 0.0),
    (0.3, 1.01, 0.098317, 2.42910, 0.0, 0.0),
    (0.4, 1.01, 0.137610, 2.77605, 0.0, 0.0),
    (0.5, 1.01, 0.175081, 2.98256, 0.0, 0.0),
    (0.6, 1.01, 0.216376, 3.11384, 0.0, 0.0),
    (0.8, 1.01, 0.314051, 3.50264, 0.0, 0.0),
    (1.0, 1.02, 0.385736, 3.07773, 0.141211, 13.45454),
    (1.2, 1.02, 0.514553, 3.54744, 0.278407, 14.00000),
    (1.4, 1.02, 0.599184, 3.61216, 0.372683, 10.00900),
    (1.6, 1.02, 0.557725, 3.41882, 0.504894, 8.57519),
    (1.8, 1.03, 0.593007, 3.18415, 0.678469, 10.37483),
    (2.0, 1.03, 0.696001, 3.37660, 0.665702, 11.21674),
    (2.5, 1.04, 0.790770, 3.27984, 0.0, 0.0),
    (3.0, 1.05, 0.502100, 2.39031, 0.602907, 6.19043),
    (4.0, 1.06, 0.837452, 3.23513, 0.0, 0.0),
    (5.0, 1.07, 0.890390, 3.13001, 0.0, 0.0),
)
PRESSURE_KNOTS = tuple(row[0] for row in CHART)

# Takahashi (1977), p. 259, Table 1. All unstarred rows at x_N2 = 1.000.
# Pressure in atm absolute and printed D in 10^-3 cm^2/s (= 10^-7 m^2/s).
SERIES = (
    (298.15, (
        (14.41, 12.1), (50.7, 3.36), (88.2, 1.98),
        (152.1, 1.12), (200.4, 0.887), (249.2, 0.720),
    )),
    (323.15, (
        (14.37, 13.6), (50.5, 3.73), (100.8, 1.93),
        (154.3, 1.26), (201.8, 0.975), (253.3, 0.831),
    )),
    (348.15, (
        (102.9, 2.12), (152.0, 1.44), (202.5, 1.09),
        (245.7, 0.933), (250.3, 0.951),
    )),
)


def chart_isotherm(row, reduced_temperature):
    _, asymptote, a, b, c, e = row
    return asymptote * (1 - a * reduced_temperature**-b) * (1 - c * reduced_temperature**-e)


def takahashi_nitrogen_factor(temperature_k, pressure_pa):
    """Return the chart multiplier in the reference's nitrogen-carrier domain."""
    reduced_pressure = pressure_pa / NITROGEN_PC_PA
    if not (
        298.15 <= temperature_k <= 348.15
        and PRESSURE_KNOTS[0] <= reduced_pressure <= PRESSURE_KNOTS[-1]
    ):
        raise ValueError("Outside the trace-in-nitrogen reference domain")

    reduced_temperature = temperature_k / NITROGEN_TC_K
    upper = bisect_left(PRESSURE_KNOTS, reduced_pressure)
    upper_factor = chart_isotherm(CHART[upper], reduced_temperature)
    if reduced_pressure == PRESSURE_KNOTS[upper]:
        return upper_factor
    lower_factor = chart_isotherm(CHART[upper - 1], reduced_temperature)
    lower_pressure, upper_pressure = PRESSURE_KNOTS[upper - 1 : upper + 1]
    weight = (reduced_pressure - lower_pressure) / (upper_pressure - lower_pressure)
    return lower_factor + weight * (upper_factor - lower_factor)


def fuller_trace_co2_in_nitrogen(temperature_k, pressure_atm):
    """Return the analytic 1/p baseline in 10^-7 m^2/s, with tracer molar mass."""
    mass_factor = sqrt(1 / 46.002 + 1 / 28.01348)
    volume_sum = 26.9 ** (1 / 3) + 17.9 ** (1 / 3)
    return temperature_k**1.75 * mass_factor / (pressure_atm * volume_sum**2)


def main():
    print("| T (K) | p (atm) | Pr | Measured | Fuller | Factor | Corrected "
          "| Fuller error | Corrected error |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    errors = []
    for temperature_k, observations in SERIES:
        for pressure_atm, measured in observations:
            pressure_pa = pressure_atm * ATMOSPHERE_PA
            reduced_pressure = pressure_pa / NITROGEN_PC_PA
            fuller = fuller_trace_co2_in_nitrogen(temperature_k, pressure_atm)
            fuller_error = 100 * (fuller / measured - 1)
            row = f"| {temperature_k} | {pressure_atm} | {reduced_pressure:.3f} | {measured:#.3g} | {fuller:.3f} |"
            if reduced_pressure > PRESSURE_KNOTS[-1]:
                print(f"{row} - | - | {fuller_error:+.1f}% | - |")
                continue
            factor = takahashi_nitrogen_factor(temperature_k, pressure_pa)
            corrected = factor * fuller
            corrected_error = 100 * (corrected / measured - 1)
            print(f"{row} {factor:.4f} | {corrected:.3f} | "
                  f"{fuller_error:+.1f}% | {corrected_error:+.1f}% |")
            errors.append((pressure_pa, abs(fuller_error), abs(corrected_error)))

    for label, selected in (
        ("Within chart", errors),
        ("Within chart and above 20 bar", [row for row in errors if row[0] > FULLER_MAX_PRESSURE_PA]),
    ):
        baseline = fmean(row[1] for row in selected)
        corrected = fmean(row[2] for row in selected)
        print(f"{label} ({len(selected)} cases), mean absolute percentage error "
              f"{baseline:.2f}% Fuller, {corrected:.2f}% corrected")


if __name__ == "__main__":
    main()
