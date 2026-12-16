#!/usr/bin/env python3
"""Independent formulation-matched decimal references for low-pressure binary VLE."""

import hashlib
import json
import platform
import sys
from decimal import Decimal as D, localcontext
from importlib import import_module
from itertools import product
from pathlib import Path

roots = import_module("generate-co2-water-roots")
HERE = Path(__file__).resolve().parent
IF97 = roots.ROOT / "data/source-extracts/iapws-if97-water-v1.json"
HENRY = roots.ROOT / "data/source-extracts/neutral-co2-standard-v1.json"
R = roots.R
V_CO2 = D("34.2e-6")  # Meyer and Harvey (2015), Eq. 24.
MW = D("0.018015268")
REF_P = D("100000")
STEP = D("1e-12")
FIXTURE = HERE / "knockout-reference-v1.json"

# Numerical agreement only: independent decimal solve versus binary64 EOS
# derivatives and the production liquid Gibbs finite-difference stencil.
BUDGETS = {"mole_fraction": 1e-9, "density_mol_m3": 2e-6, "ln_phi": 2e-8,
           "gas_enthalpy_j_mol": 2e-5, "liquid_enthalpy_j_mol": 0.02,
           "liquid_entropy_j_mol_k": 8e-5, "liquid_cp_j_mol_k": 0.005}

DEW_DATA = [
    (313.17, 500200, 15340.0),
    (313.17, 1000300, 8070.7),
    (313.17, 1500700, 5621.9),
    (313.17, 2001000, 4413.9),
]
UPTAKE_DATA = [
    (308.20, 579000, 0.00276),
    (308.20, 1889000, 0.00856),
]


def load(path):
    return json.loads(path.read_bytes(), parse_float=D)


def water_pressure(if97, t):
    a, b, c, d, e, f, g, h, i, j = if97["region4"]
    theta = t + i / (t - j)
    aa, bb, cc = theta**2 + a*theta + b, c*theta**2 + d*theta + e, f*theta**2 + g*theta + h
    return D(10)**6 * (2*cc / (-bb + (bb**2 - 4*aa*cc).sqrt()))**4


def water_gibbs(if97, t, p):
    gamma = sum(n * (D("7.1") - p / D("16530000"))**i
                * (1386 / t - D("1.222"))**j for i, j, n in if97["region1"])
    return if97["specific_gas_constant_j_kg_k"] * t * MW * gamma


def co2_henry(henry, t, p):
    tr = t / henry["water_critical_temperature_k"]
    tau = 1 - tr
    psat = henry["water_critical_pressure_pa"] * (
        sum(a*tau**b for a, b in henry["water_saturation_terms_coefficient_exponent"]) / tr
    ).exp()
    a, b, c = henry["co2_in_water_abc"]
    return psat * ((a + b*tau**D("0.355")) / tr + c * tr**D("-0.41") * tau.exp()
                   + (p - psat) * V_CO2 / (R*t)).exp()


def gas(model, t, p, y):
    alpha = model.isotherm(t, y)
    ideal = p / (R*t)
    rho = roots.bracketed_root(
        lambda d: roots.isotherm_observables(alpha, t, d, STEP)[0] - p,
        ideal / 2, ideal * D("1.5"), D("1e-20"),
    )
    return roots.state(model, t, p, rho, y, STEP)


def standards(model, if97, henry, t, p):
    psat = water_pressure(if97, t)
    water_vapor = gas(model, t, psat, D(1))
    correction = water_gibbs(if97, t, p) - water_gibbs(if97, t, psat)
    h_co2 = co2_henry(henry, t, p)
    f_water = psat * (water_vapor["ln_phi"][1] + correction / (R*t)).exp()
    g_co2 = R*t*(model.ideal(t, REF_P / (R*t), D(0)) + 1 + (h_co2 / REF_P).ln())
    return (h_co2, f_water), (g_co2, water_vapor["gibbs_j_mol"] + correction)


def tie_line(model, if97, henry, t, p):
    f0, _ = standards(model, if97, henry, t, p)

    def liquid(y, vapor):
        return [(1-y)*p*vapor["ln_phi"][0].exp()/f0[0], y*p*vapor["ln_phi"][1].exp()/f0[1]]

    # Refine composition independently via the normalized liquid-fugacity
    # ratio. The scalar Helmholtz reference uses extensive mole perturbations.
    y = roots.bracketed_root(
        lambda y: sum(liquid(y, gas(model, t, p, y))) - 1,
        D("0.001"), D("0.03"), D("1e-23"),
    )
    vapor = gas(model, t, p, y)
    x = liquid(y, vapor)[0]

    def liquid_gibbs(temp):
        _, pure = standards(model, if97, henry, temp, p)
        return x*pure[0] + (1-x)*pure[1] + R*temp*(x*x.ln() + (1-x)*(1-x).ln())

    dt = D("0.001")
    cold, center, hot = (liquid_gibbs(temp) for temp in (t-dt, t, t+dt))
    entropy = -(hot-cold) / (2*dt)
    return {
        "temperature_k": t, "pressure_pa": p, "vapor_water": y, "liquid_co2": x,
        "vapor_density_mol_m3": vapor["molar_density_mol_m3"],
        "vapor_ln_phi": vapor["ln_phi"], "vapor_enthalpy_j_mol": vapor["enthalpy_j_mol"],
        "liquid_enthalpy_j_mol": center + t*entropy, "liquid_entropy_j_mol_k": entropy,
        "liquid_cp_j_mol_k": -t*(hot - 2*center + cold)/dt**2,
    }


def check_topology(scout):
    # Scout the whole mathematical EOS isotherm, including any interior
    # loops, on the grid below. The sampled roots must each be the only
    # pressure crossing.
    states = {(t, p) for t, p in product((308.15, 313.15, 318.15), (490000, 1700000, 2001000))}
    states.update(((303.15, 150000), (303.15, 2001000), (428., 540000), (440., 1750000)))
    compositions = (0., 0.001, 0.005, 0.015, 0.028693, 0.04)
    for (t, p), water in product(sorted(states), compositions):
        crossings, _ = roots.scan(scout, t, p, water, 800)
        apex = 1.25*p/(float(R)*t)
        above, slope, _, _ = roots.isotherm_observables(scout.isotherm(t, water), t, apex, 1e-4)
        if len(crossings) != 1 or above <= p or slope <= 0:
            raise ValueError(f"unresolved gas branch at {t}, {p}, {water}")
    return len(states) * len(compositions)


def run():
    pure, pair = roots.load_inputs()
    scout = roots.BinaryPotential(roots.cast_numbers((pure, pair)))
    topology_cases = check_topology(scout)
    inputs = ((313.15, 490000), (313.15, 1700000), (308.15, 2001000), (318.15, 490000))
    inputs += tuple((t, p) for t, p, _ in DEW_DATA + UPTAKE_DATA)
    if97, henry = load(IF97), load(HENRY)["henry"]
    with localcontext() as ctx:
        ctx.prec = 60
        # Rebuild reducing constants at the working precision.
        model = roots.BinaryPotential((pure, pair))
        cases = [tie_line(model, if97, henry, D(str(t)), D(p)) for t, p in inputs]
        for t, p in inputs[:4]:
            delta_mu = []
            for y in map(D, ("0.0001", "0.001", "0.005", "0.015", "0.028693", "0.04")):
                phis = gas(model, D(str(t)), D(p), y)["ln_phi"]
                delta_mu.append((y / (1-y)).ln() + phis[1] - phis[0])
            if any(a >= b for a, b in zip(delta_mu, delta_mu[1:])):
                raise ValueError(f"gas Gibbs convexity screen failed at {t}, {p}")
    return {
        "schema": "eos-cg-water-knockout-v1",
        "comparison_budgets": BUDGETS,
        "python": platform.python_version(),
        "inputs_sha256": {path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                          for path in (roots.INPUT, IF97, HENRY, HERE / "generate-co2-water-roots.py",
                                       Path(__file__))},
        "topology_sample_count": topology_cases,
        "tie_lines": cases,
        "dew_data": {"source": "Meyer and Harvey (2015), Tables 2 and 5, DOI 10.1002/aic.14818",
                     "relative_expanded_uncertainty": 0.0051, "rows_T_P_ywater": DEW_DATA},
        "uptake_data": {"source": "Valtz et al. (2004), Table 6, DOI 10.1016/j.fluid.2004.10.013",
                        "rows_T_P_xco2": UPTAKE_DATA},
    }


if __name__ == "__main__":
    payload = (json.dumps(run(), default=lambda value: roots.json_number(value), indent=2) + "\n").encode()
    if len(sys.argv) == 2:
        with Path(sys.argv[1]).open("xb") as file:
            file.write(payload)
    elif FIXTURE.read_bytes() != payload:
        raise SystemExit("Knockout reference differs from the committed fixture")
    else:
        print("Knockout reference reproduced")
