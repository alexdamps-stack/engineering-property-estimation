#!/usr/bin/env python3
"""Reproduce the Akula potential fixtures without importing the engine."""

import argparse
from decimal import Decimal as D, localcontext
import hashlib
import json
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "fixtures" / "mixed-enrtl-akula-v1.json"
R = D("8.31446261815324")
PI = D("3.1415926535897932384626433832795028841971693993751")
Z = [0, 0, 0, 1, 2, -1, -1]
CATIONS, ANIONS = [3, 4], [5, 6]


def binary_potential(t, n):
    """Analytic two-molecule reduction of Appendix A3 with Akula Table 4 W2."""
    water, mea = n
    tau_wm = D("-0.5897") + D("250.6") / t
    tau_mw = D("1.998") - D("1030") / t
    g_wm = (-D("0.2") * tau_wm).exp()
    g_mw = (-D("0.2") * tau_mw).exp()
    return water * mea * (
        tau_mw * g_mw / (water + mea * g_mw)
        + tau_wm * g_wm / (mea + water * g_wm)
    )


def rank(cation, anion):
    return 3 + (cation - 3) * 2 + anion - 5


def factors(t, first, second):
    # Original synthetic test parameters. Pair ranks start at 3.
    alpha = D("0.15") + D("0.01") * (first + second)
    delta = first - second
    tau = D(0) if delta == 0 else D("0.16") * delta + D("0.04") * (first + second)
    if min(first, second) < 3:
        tau += D(29) * delta / t
    return (-alpha * tau).exp(), alpha


def multielectrolyte_potential(t, n):
    """Scalar extensive potential of A1–A10 and Table 2, with synthetic inputs."""
    x = [v / sum(n) for v in n]
    weights = [x_i * max(1, abs(z)) for x_i, z in zip(x, Z)]
    csum, asum = sum(weights[i] for i in CATIONS), sum(weights[i] for i in ANIONS)
    y = {i: weights[i] / csum for i in CATIONS} | {i: weights[i] / asum for i in ANIONS}

    def effective(i, j):
        if i < 3 and j < 3:
            terms = [(D(1), factors(t, i, j))]
        elif i < 3:
            pairs = [(a, rank(j, a)) for a in ANIONS] if j in CATIONS else [
                (c, rank(c, j)) for c in CATIONS
            ]
            terms = [(y[k], factors(t, i, pair)) for k, pair in pairs]
        elif j < 3:
            pairs = [(a, rank(i, a)) for a in ANIONS] if i in CATIONS else [
                (c, rank(c, i)) for c in CATIONS
            ]
            terms = [(y[k], factors(t, pair, j)) for k, pair in pairs]
        elif i in CATIONS:
            terms = [(y[c], factors(t, rank(i, j), rank(c, j))) for c in CATIONS]
        else:
            terms = [(y[a], factors(t, rank(j, i), rank(j, a))) for a in ANIONS]
        boltzmann = sum(y_k * g for y_k, (g, _) in terms)
        alpha = sum(y_k * a for y_k, (_, a) in terms)
        return boltzmann, -boltzmann.ln() / alpha

    def local_cell(j):
        neighbors = [i for i in range(len(n)) if Z[i] * Z[j] <= 0]
        pairs = [(weights[i], *effective(i, j)) for i in neighbors]
        return sum(xg * g * tau for xg, g, tau in pairs) / sum(xg * g for xg, g, _ in pairs)

    short_range = sum(weights[j] * local_cell(j) for j in range(len(n)))
    for j in range(2, len(n)):
        incoming, outgoing = effective(0, j), effective(j, 0)
        short_range -= weights[j] * (incoming[1] + outgoing[0] * outgoing[1])

    solvent_mass = [x[0] * D("0.01802"), x[1] * D("0.06108")]
    dielectric = [
        D(78) + D(30500) * (1 / t - 1 / D(298)),
        D(33) + D(14500) * (1 / t - 1 / D(298)),
    ]
    density = [D(1005) - D("0.21") * t, D(1090) - D("0.31") * t]
    epsilon = sum(m * e for m, e in zip(solvent_mass, dielectric)) / sum(solvent_mass)
    molar_density = sum(x[:2]) / sum(m / rho for m, rho in zip(solvent_mass, density))
    ion_strength = sum(xi * z**2 for xi, z in zip(x, Z)) / 2
    rho = D("14.9")
    length = D("1.602e-19") ** 2 / (4 * PI * D("8.854e-12") * epsilon * D("1.381e-23") * t)
    a_x = (2 * PI * D("6.022137e23") * molar_density).sqrt() * length * length.sqrt() / 3
    pdh = -4 * a_x * ion_strength * (1 + rho * ion_strength.sqrt()).ln() / rho
    born = D(27850) * (1 / epsilon - 1 / dielectric[0]) * 2 * ion_strength / t
    return sum(n) * (short_range + pdh + born)


def case(name, potential, temperature, amounts):
    t, n = D(temperature), list(map(D, amounts.split()))
    f = potential(t, n)
    hn, ht = D("1e-14"), D("1e-9")
    gamma = []
    for i, amount in enumerate(n):
        low, high = n.copy(), n.copy()
        low[i], high[i] = amount - hn, amount + hn
        gamma.append(float((potential(t, high) - potential(t, low)) / (2 * hn)))
    low, high = potential(t - ht, n), potential(t + ht, n)
    dg = (high - low) / (2 * ht)
    ddg = (high + low - 2 * f) / ht**2
    return {
        "id": name, "temperature_k": float(t), "true_mole_fractions": list(map(float, n)),
        "g_excess_over_rt": float(f), "ln_activity_coefficients": gamma,
        "molar_excess_enthalpy": float(-R * t**2 * dg),
        "molar_excess_cp": float(-R * (2 * t * dg + t**2 * ddg)),
    }


def generate():
    with localcontext() as context:
        context.prec = 55
        data = {
            "schema": "mixed-enrtl-reference-1",
            "generator_sha256": hashlib.sha256(Path(__file__).read_text(encoding="utf-8").encode()).hexdigest(),
            "source": "10.1002/aic.17935, Tables 1, 2, 4 and Appendix A; synthetic ionic inputs",
            "cases": [
                case("w2", binary_potential, "298.15", ".82 .18"),
                case("w2", binary_potential, "353.15", ".47 .53"),
                case("w2", binary_potential, "363.15", ".10 .90"),
                case("synthetic", multielectrolyte_potential, "323.15", ".55 .18 .05 .08 .02 .07 .05"),
                case("synthetic", multielectrolyte_potential, "352.5", ".625 .19 .02 .03 .035 .025 .075"),
            ],
        }
    return json.dumps(data, indent=2) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--output", type=Path)
    args = parser.parse_args()
    candidate = generate()
    if args.check:
        if FIXTURE.read_text(encoding="utf-8") != candidate:
            raise SystemExit("mixed eNRTL fixture differs")
    else:
        args.output.write_text(candidate, encoding="utf-8")


if __name__ == "__main__":
    main()
