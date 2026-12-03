#!/usr/bin/env python3
"""Screen nominal 30 wt% unloaded aqueous MEA using simulator pressure curves."""

import argparse
import json
import math
from bisect import bisect_right
from typing import NamedTuple


T_K = (313.15, 353.15, 393.15)
LOADING = (0.30, 0.40)
SCREENING_FACTOR = 1.5
MEA_G_PER_MOL = 61.08308
CCSI_MEA_G_PER_H = 3.0
# CCSI Table 1 rows 5 and 7. Each tuple is CO2 mol/h and CO2 kPa.
CCSI_COLD_SUPPORT = ((0.013611, 0.02339), (0.020167, 0.21295))
# Previously digitized nominal curve ordinates at the two loading limits, Pa.
HYSYS_ANCHORS_PA = ((25.0, 130.0), (1200.0, 6300.0), (32000.0, 140000.0))


class PressureEstimate(NamedTuple):
    pressure_pa: float
    screening_lower_pa: float
    screening_upper_pa: float


def _interpolate(x, lo, hi, y_lo, y_hi):
    return y_lo + (y_hi - y_lo)*(x - lo)/(hi - lo)


def _ccsi_loading(flow_mol_per_hour):
    return flow_mol_per_hour*MEA_G_PER_MOL/CCSI_MEA_G_PER_H


def _log_pressure_pa(temperature_k, loading):
    # Also used privately to diagnose the reserved loading points. The
    # public estimator enforces the supported range before calling it.
    logs = [_interpolate(loading, *LOADING, math.log(lo), math.log(hi)) for lo, hi in HYSYS_ANCHORS_PA]
    (flow_lo, p_lo), (flow_hi, p_hi) = CCSI_COLD_SUPPORT
    cold = _interpolate(loading, _ccsi_loading(flow_lo), _ccsi_loading(flow_hi),
                        math.log(1000*p_lo), math.log(1000*p_hi))
    logs[0] = (logs[0] + cold)/2
    i = min(bisect_right(T_K, temperature_k)-1, len(T_K)-2)
    return _interpolate(1/temperature_k, 1/T_K[i], 1/T_K[i+1], logs[i], logs[i+1])


def estimate_co2_pressure(temperature_k: float, loading: float) -> PressureEstimate:
    """Return equilibrium CO2 partial pressure and a screening allowance in Pa.

    The feed is ternary water, MEA and CO2 with 30 wt% MEA on a CO2-free
    basis. Loading is apparent mol total CO2 per mol total MEA.
    """
    if not T_K[0] <= temperature_k <= T_K[-1]:
        raise ValueError(f"temperature must be between {T_K[0]} and {T_K[-1]} K inclusive")
    if not LOADING[0] <= loading <= LOADING[-1]:
        raise ValueError(f"loading must be between {LOADING[0]} and {LOADING[-1]} mol CO2/mol MEA inclusive")
    pressure = math.exp(_log_pressure_pa(temperature_k, loading))
    return PressureEstimate(pressure, pressure/SCREENING_FACTOR, pressure*SCREENING_FACTOR)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--temperature-k", required=True, type=float)
    parser.add_argument("--loading", required=True, type=float, help="mol total CO2/mol total MEA")
    args = parser.parse_args()
    try:
        result = estimate_co2_pressure(args.temperature_k, args.loading)
    except ValueError as error:
        parser.error(str(error))
    print(json.dumps(result._asdict(), indent=2))


if __name__ == "__main__":
    main()
