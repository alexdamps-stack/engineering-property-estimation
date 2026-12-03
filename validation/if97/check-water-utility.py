#!/usr/bin/env python3
"""Check the frozen IF97 source extract and published values without running Rust."""

import hashlib
import json
from decimal import Decimal as D, getcontext
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / "validation/fixtures/utility-if97-v1.json"
COEFFICIENTS = "data/source-extracts/iapws-if97-water-v1.json"
KELVIN_OFFSET = D("273.15")
MPA_TO_PA = D(10**6)
BAR_TO_PA = D(10**5)
KILO = D(1000)


def read(path):
    return json.loads(path.read_text(encoding="utf-8"), parse_float=D)


def gibbs(data, region, p, t):
    """Mass-specific Gibbs energy from the published potentials."""
    if region == 1:
        pi_base = D("7.1") - p / 16_530_000
        tau_base = D(1386) / t - D("1.222")
        series = data["region1"]
        ideal = D(0)
    else:
        pi_base = p / MPA_TO_PA
        tau = D(540) / t
        tau_base = tau - D("0.5")
        series = data["region2_residual"]
        ideal = pi_base.ln() + sum(n * tau**j for j, n in data["region2_ideal"])
    gamma = ideal + sum(n * pi_base**i * tau_base**j for i, j, n in series)
    return data["specific_gas_constant_j_kg_k"] * t * gamma


def properties(data, region, p, t):
    """Use numerical derivatives of dimensional g in high precision."""
    dt = D("0.001")
    dp = p * D("0.00001")
    gm2, gm1, g0, gp1, gp2 = (
        gibbs(data, region, p, t + step * dt) for step in (-2, -1, 0, 1, 2)
    )
    pm2, pm1, pp1, pp2 = (
        gibbs(data, region, p + step * dp, t) for step in (-2, -1, 1, 2)
    )
    dg_dt = (gm2 - 8 * gm1 + 8 * gp1 - gp2) / (12 * dt)
    d2g_dt2 = (-gm2 + 16 * gm1 - 30 * g0 + 16 * gp1 - gp2) / (12 * dt**2)
    v = (pm2 - 8 * pm1 + 8 * pp1 - pp2) / (12 * dp)
    return v, g0 - t * dg_dt, -t * d2g_dt2


def saturation_pressure(coefficients, t):
    n1, n2, n3, n4, n5, n6, n7, n8, n9, n10 = coefficients
    theta = t + n9 / (t - n10)
    a = theta * theta + n1 * theta + n2
    b = n3 * theta * theta + n4 * theta + n5
    c = n6 * theta * theta + n7 * theta + n8
    return MPA_TO_PA * (2 * c / (-b + (b * b - 4 * a * c).sqrt())) ** 4


def inverse(fn, target, lo, hi):
    """Invert only a continuous, increasing branch in this source check."""
    assert fn(lo) <= target <= fn(hi)
    for _ in range(60):
        mid = (lo + hi) / 2
        if fn(mid) < target:
            lo = mid
        else:
            hi = mid
    return (lo + hi) / 2


def close(actual, expected, tolerance, label):
    assert abs(actual - expected) <= tolerance, (label, actual, expected, tolerance)


def check_release(fixture, data):
    release = fixture["release"]
    relative = fixture["tolerances"]["release_relative"]
    for region, p, t, v, h, cp in release["table_5_and_15"]:
        actual = properties(data, region, p * MPA_TO_PA, D(t))
        for calculated, expected in zip(actual, (v, h * KILO, cp * KILO)):
            close(calculated, expected, relative * expected, (region, p, t))
    for t, p in release["table_35"]:
        expected = p * MPA_TO_PA
        close(saturation_pressure(data["region4"], D(t)), expected, relative * expected, t)
    for t, p in release["table_36"]:
        calculated = inverse(
            lambda t_value: saturation_pressure(data["region4"], t_value),
            p * MPA_TO_PA,
            D("273.16"),
            D("623.15"),
        )
        close(calculated, t, relative * t, p)


def check_steam_tables(fixture, data):
    table = fixture["published_steam_tables"]
    budget = fixture["tolerances"]
    h_tolerance = budget["table_enthalpy_j_kg"]
    v_relative = budget["table_volume_relative"]
    x = table["wet_steam_qualification_quality"]
    tabulated_h = {}
    calculated_h = {}
    for name, _, region, p, t, v, h, cp in table["table_3"]:
        p *= BAR_TO_PA
        t += KELVIN_OFFSET
        volume, enthalpy, heat_capacity = properties(data, region, p, t)
        tabulated_h[name] = h * KILO
        calculated_h[name] = enthalpy
        close(volume, v, v_relative * v, name)
        close(enthalpy, h * KILO, h_tolerance, name)
        close(heat_capacity, cp * KILO, budget["table_cp_j_kg_k"], name)
        # A local monotone bracket around the independently tabulated TP point.
        ph = inverse(lambda temp: properties(data, region, p, temp)[1], h * KILO, t - 1, t + 1)
        close(ph, t, budget["table_ph_temperature_k"], name)
    for _, p, t, vl, vv, hl, hv, latent in table["table_2"]:
        ts = inverse(
            lambda t_value: saturation_pressure(data["region4"], t_value),
            p * BAR_TO_PA,
            D("273.16"),
            D("623.15"),
        )
        close(ts, t + KELVIN_OFFSET, budget["table_temperature_k"], p)
        v_liquid, h_liquid, _ = properties(data, 1, p * BAR_TO_PA, ts)
        v_vapor, h_vapor, _ = properties(data, 2, p * BAR_TO_PA, ts)
        close(v_liquid, vl, v_relative * vl, (p, "liquid volume"))
        close(v_vapor, vv, v_relative * vv, (p, "vapor volume"))
        close(h_liquid, hl * KILO, h_tolerance, (p, "liquid h"))
        close(h_vapor, hv * KILO, h_tolerance, (p, "vapor h"))
        close(h_vapor - h_liquid, latent * KILO, h_tolerance, (p, "latent heat"))
        wet_h = ((1 - x) * hl + x * hv) * KILO
        close((1 - x) * h_liquid + x * h_vapor, wet_h, h_tolerance, (p, "wet h"))
        close(
            (wet_h - h_liquid) / (h_vapor - h_liquid),
            x,
            budget["table_ph_quality_absolute"],
            (p, "wet PH quality"),
        )
    for supply, return_state, flow, expected in table["duties_from_table_3"]:
        assert flow * (tabulated_h[supply] - tabulated_h[return_state]) == expected
        actual = flow * (calculated_h[supply] - calculated_h[return_state])
        close(actual, expected, 2 * flow * h_tolerance, (supply, return_state))
        print(f"  {supply} to {return_state}: {actual:.3f} W (tabulated {expected} W)")


def main():
    getcontext().prec = 42
    fixture = read(FIXTURE)
    for path, digest in fixture["input_sha256"].items():
        assert hashlib.sha256((ROOT / path).read_bytes()).hexdigest() == digest, path
    data = read(ROOT / COEFFICIENTS)
    check_release(fixture, data)
    print("PASS: IAPWS release reproduction from dimensional Gibbs derivatives and Region 4")
    check_steam_tables(fixture, data)
    print("PASS: independent published IF97 saturation, latent heat, TP/PH and duty comparisons")


if __name__ == "__main__":
    main()
