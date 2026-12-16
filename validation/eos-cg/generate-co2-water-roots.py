#!/usr/bin/env python3
"""Reproduce the EOS-CG-2021 CO2-rich root fixture without calling Rust."""

import argparse
import hashlib
import json
import math
import platform
from decimal import Decimal as D, localcontext
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
INPUT = ROOT / "data/eos-cg-2021.json"
INPUT_SHA256 = "c88a5b3b4e397727759438829fe54030034ba2eaf9460982e3464378a557003f"
FIXTURE = Path(__file__).with_name("co2-water-roots-v1.json")
PYTHON_VERSION = "3.14.4"
COMPONENTS = ("carbon-dioxide", "water")
R = D("8.31446261815324")
PRECISION = 60
STEP = D("1e-12")
ROOT_ATOL = D("1e-15")
DENSITY_LIMITS = (1, 30_000)

# Absolute plus relative budgets for independent binary64 consumers of the
# fixture. Declared from conditioning, step refinement and output rounding
# before any comparison against the Rust engine.
BUDGETS = {
    "molar_density_mol_m3": {"atol": 2e-6, "rtol": 3e-10},
    "pressure_pa": {"atol": 2e-5, "rtol": 2e-10},
    "dp_drho_pa_m3_mol": {"atol": 2e-6, "rtol": 2e-9},
    "alpha_residual": {"atol": 2e-10, "rtol": 2e-9},
    "ln_phi": {"atol": 2e-8, "rtol": 1e-9},
    "enthalpy_j_mol": {"atol": 2e-5, "rtol": 2e-9},
    "residual_enthalpy_j_mol": {"atol": 2e-5, "rtol": 2e-9},
    "entropy_j_mol_k": {"atol": 2e-7, "rtol": 2e-9},
    "gibbs_j_mol": {"atol": 2e-5, "rtol": 2e-9},
}


def exp(value):
    return value.exp() if isinstance(value, D) else math.exp(value)


def cast_numbers(value):
    """Make a parallel binary64 coefficient set for topology scouting only."""
    if isinstance(value, D):
        return float(value)
    if isinstance(value, (tuple, list)):
        return [cast_numbers(item) for item in value]
    if isinstance(value, dict):
        return {key: cast_numbers(item) for key, item in value.items()}
    return value


def load_inputs():
    raw = INPUT.read_bytes()
    if hashlib.sha256(raw).hexdigest() != INPUT_SHA256:
        raise ValueError(f"{INPUT.relative_to(ROOT)} differs from the pinned extract")
    data = json.loads(raw, parse_float=D)
    pure = data["components"][:2]
    pair, = (row for row in data["pairs"] if (row["first"], row["second"]) == (0, 1))
    expected_reducing = tuple(map(D, ("1.030538", "0.828472", "1.021392", "0.895156", "1")))
    reducing_keys = (
        "beta_temperature", "gamma_temperature", "beta_volume", "gamma_volume", "departure_scale"
    )
    if (tuple(row["source"] for row in pure) != ("Span-JPCRD-1996", "Wagner-JPCRD-2002")
            or tuple(pair[key] for key in reducing_keys) != expected_reducing
            or len(pair["departure"]) != 1
            or len(pair["departure"][0]["n"]) != 8):
        raise ValueError("unexpected CO2 or H2O records or binary pair orientation")
    return pure, pair


def residual_block(block, delta, tau):
    """Evaluate the scalar forms in the published EOS-CG pure and departure terms."""
    kind = block["type"]
    if kind == "ResidualHelmholtzPower":
        return sum(
            n * delta**d * tau**t * (exp(-delta**l) if l else 1)
            for n, d, t, l in zip(block["n"], block["d"], block["t"], block["l"], strict=True)
        )
    if kind == "ResidualHelmholtzGaussian":
        return sum(
            n * delta**d * tau**t * exp(-eta * (delta - eps)**2 - beta * (tau - gamma)**2)
            for n, d, t, eta, eps, beta, gamma in zip(
                *(block[key] for key in ("n", "d", "t", "eta", "epsilon", "beta", "gamma")), strict=True
            )
        )
    if kind == "ResidualHelmholtzNonAnalytic":
        dr = delta - 1
        tr = tau - 1
        square = dr**2
        terms = zip(*(block[key] for key in ("n", "a", "b", "beta", "A", "B", "C", "D")), strict=True)
        return delta * sum(
            n * ((-tr + big_a * abs(dr)**(1 / beta))**2 + big_b * square**a)**b
            * exp(-big_c * square - big_d * tr**2)
            for n, a, b, beta, big_a, big_b, big_c, big_d in terms
        )
    raise ValueError(f"unhandled residual block {kind}")


class BinaryPotential:
    """Scalar dimensionless Helmholtz potential on the explicit CO2/H2O inputs."""

    def __init__(self, records):
        self.pure, self.pair = records
        self.critical_t = [row["critical_temperature"] for row in self.pure]
        self.critical_v = [1 / row["critical_density"] for row in self.pure]
        one = type(self.critical_t[0])(1)
        self.cross_t = math.prod(self.critical_t)**(one / 2)
        self.cross_v = (sum(v**(one / 3) for v in self.critical_v) / 2)**3

    def isotherm(self, temperature, water):
        # The orientation of the asymmetric beta terms is CO2 first, water second.
        co2 = 1 - water
        pair = self.pair

        def reducing(pure, cross, beta, gamma):
            return (co2**2 * pure[0] + water**2 * pure[1]
                    + 2 * co2 * water * beta * gamma * cross / (beta**2 * co2 + water))

        t_reducing = reducing(self.critical_t, self.cross_t, pair["beta_temperature"], pair["gamma_temperature"])
        v_reducing = reducing(self.critical_v, self.cross_v, pair["beta_volume"], pair["gamma_volume"])
        tau = t_reducing / temperature
        groups = (
            (co2, self.pure[0]["residual"]),
            (water, self.pure[1]["residual"]),
            (co2 * water * pair["departure_scale"], pair["departure"]),
        )
        active = [(weight, blocks) for weight, blocks in groups if weight]

        def alpha(density):
            delta = density * v_reducing
            return sum(
                weight * sum(residual_block(block, delta, tau) for block in blocks)
                for weight, blocks in active
            )

        return alpha

    def ideal(self, temperature, density, water):
        alpha = D(0)
        for x, row in zip((1 - water, water), self.pure, strict=True):
            if not x:
                continue
            tau = row["critical_temperature"] / temperature
            thermal = D(0)
            for block in row["ideal"]:
                kind = block["type"]
                if kind in ("IdealGasHelmholtzLead", "IdealGasHelmholtzEnthalpyEntropyOffset"):
                    thermal += block["a1"] + block["a2"] * tau
                elif kind == "IdealGasHelmholtzLogTau":
                    thermal += block["a"] * tau.ln()
                elif kind == "IdealGasHelmholtzPlanckEinstein":
                    thermal += sum(
                        n * (1 - (-theta * tau).exp()).ln()
                        for n, theta in zip(block["n"], block["t"], strict=True)
                    )
                else:
                    raise ValueError(f"unhandled ideal block {kind}")
            # Keep the unit ideal density/mixing terms. The source R scales
            # only the pure thermal and reference terms of the ideal potential.
            alpha += x * ((density / row["critical_density"]).ln() + x.ln()
                          + row["source_gas_constant"] / R * thermal)
        return alpha


def isotherm_observables(alpha, temperature, density, step):
    """Return p, dp/drho, alpha^r and Z from scalar density perturbations."""
    dr = density * step
    before, center, after = alpha(density - dr), alpha(density), alpha(density + dr)
    first = (after - before) / (2 * step)
    second = (after - 2 * center + before) / step**2
    rt = type(temperature)(R) * temperature
    z = 1 + first
    return density * rt * z, rt * (1 + 2 * first + second), center, z


def bracketed_root(func, lo, hi, atol):
    """Safeguarded secant refinement using Decimal only."""
    flo, fhi = func(lo), func(hi)
    if flo * fhi >= 0:
        raise ValueError(f"root was not bracketed at {lo}, {hi}: {flo}, {fhi}")
    prev, fprev = lo, flo
    current, fcurrent = hi, fhi
    for iteration in range(90):
        if abs(fcurrent) <= atol:
            return current
        if iteration < 16 and fcurrent != fprev:
            trial = current - fcurrent * (current - prev) / (fcurrent - fprev)
        else:
            trial = (lo + hi) / 2
        if not lo < trial < hi:
            trial = (lo + hi) / 2
        residual = func(trial)
        if abs(residual) <= atol:
            return trial
        if (residual < 0) == (flo < 0):
            lo, flo = trial, residual
        else:
            hi = trial
        prev, fprev, current, fcurrent = current, fcurrent, trial, residual
    raise ValueError(f"root refinement did not converge: {lo}, {hi}")


def scan(scout, temperature, pressure, water, intervals):
    """Scout separate pressure and stiffness crossings on a uniform grid."""
    t = float(temperature)
    alpha = scout.isotherm(t, float(water))
    minimum, maximum = DENSITY_LIMITS
    crossings, turns = [], []
    previous = None
    for i in range(intervals + 1):
        density = minimum + (maximum - minimum) * i / intervals
        p, stiffness, _, _ = isotherm_observables(alpha, t, density, 1e-4)
        current = (density, p - float(pressure), stiffness)
        if previous is not None:
            pressure_crossing = (previous[1] < 0) != (current[1] < 0)
            stiffness_crossing = (previous[2] < 0) != (current[2] < 0)
            if pressure_crossing or stiffness_crossing:
                bounds = (D(str(previous[0])), D(str(current[0])))
                if pressure_crossing:
                    crossings.append(bounds)
                if stiffness_crossing:
                    turns.append(bounds)
        previous = current
    return crossings, turns


def state(model, temperature, pressure, density, water, step):
    alpha = model.isotherm(temperature, water)
    p, stiffness, ar, z = isotherm_observables(alpha, temperature, density, step)
    dt = temperature * step

    def residual(t):
        return model.isotherm(t, water)(density)

    # t_ar = T * (d alpha^r / dT) at fixed density and mole fractions.
    t_ar = (residual(temperature + dt) - residual(temperature - dt)) / (2 * step)
    ao = model.ideal(temperature, density, water)
    t_ao = (model.ideal(temperature + dt, density, water)
            - model.ideal(temperature - dt, density, water)) / (2 * step)
    rt = R * temperature

    # d(n alpha^r)/dn_i at fixed T,V,n_j. Adding the first mole fraction
    # of an absent component uses its one-sided residual chemical potential.
    ln_phi = []
    for i, x in enumerate((1 - water, water)):
        def extensive(amount):
            total = 1 + amount
            perturbed_water = (water + (amount if i == 1 else 0)) / total
            return total * model.isotherm(temperature, perturbed_water)(density * total)

        if x == 0:
            chemical = (-3 * ar + 4 * extensive(step) - extensive(2 * step)) / (2 * step)
        else:
            chemical = (extensive(step) - extensive(-step)) / (2 * step)
        ln_phi.append(chemical - z.ln())

    weighted = (1 - water) * ln_phi[0] + water * ln_phi[1]
    if abs(weighted - (ar + z - 1 - z.ln())) > D("1e-19"):
        raise ValueError("weighted residual chemical potentials fail the Gibbs identity")
    h = rt * (z - t_ao - t_ar)
    s = -R * (ao + ar + t_ao + t_ar)
    g = rt * (ao + ar + z)
    if abs(h - temperature * s - g) > D("1e-45") or abs(p - pressure) > D("1e-12"):
        raise ValueError("independent state fails its Gibbs or target pressure identity")
    return {
        "molar_density_mol_m3": density,
        "pressure_pa": p,
        "dp_drho_pa_m3_mol": stiffness,
        "alpha_residual": ar,
        "ln_phi": ln_phi,
        "enthalpy_j_mol": h,
        "residual_enthalpy_j_mol": rt * (z - 1 - t_ar),
        "entropy_j_mol_k": s,
        "gibbs_j_mol": g,
    }


def json_number(value):
    """Round references to 15 significant decimal digits before serialization."""
    return float(f"{value:.14E}")


def check_refinement(coarse, fine):
    for key, budget in BUDGETS.items():
        before, after = coarse[key], fine[key]
        if key != "ln_phi":
            before, after = [before], [after]
        for a, b in zip(before, after, strict=True):
            allowed = D(str(budget["atol"])) + abs(b) * D(str(budget["rtol"]))
            if abs(a - b) > allowed / 1_000:
                raise ValueError(f"reference step refinement failed for {key}: {a}, {b}")


def solve_case(model, scout, case_id, temperature, pressure, water):
    coarse_roots, coarse_turns = scan(scout, temperature, pressure, water, 900)
    crossing_brackets, turning_brackets = scan(scout, temperature, pressure, water, 1800)
    if (len(coarse_roots) != len(crossing_brackets)
            or len(coarse_turns) != len(turning_brackets)):
        raise ValueError(f"{case_id}: topology changed under grid refinement")
    alpha = model.isotherm(temperature, water)

    def curve(density, step=STEP):
        return isotherm_observables(alpha, temperature, density, step)

    spins = [bracketed_root(lambda rho: curve(rho)[1], *bracket, ROOT_ATOL)
             for bracket in turning_brackets]
    if len(spins) % 2 or any(curve(D(rho))[1] <= 0 for rho in DENSITY_LIMITS):
        raise ValueError(f"{case_id}: unresolved exterior branches")

    def classify(density, stiffness):
        if stiffness < 0:
            return "mechanically-unstable"
        if not spins:
            return "single-exterior"
        if density < spins[0]:
            return "low-density-exterior"
        if density > spins[-1]:
            return "high-density-exterior"
        return "nonphysical-interior"

    roots, exteriors = [], []
    for bracket in crossing_brackets:
        density = bracketed_root(lambda rho: curve(rho)[0] - pressure, *bracket, ROOT_ATOL)
        refined = bracketed_root(lambda rho: curve(rho, STEP / 2)[0] - pressure, *bracket, ROOT_ATOL)
        p, stiffness, ar, _ = curve(refined, STEP / 2)
        branch = classify(refined, stiffness)
        entry = {
            "branch": branch,
            "molar_density_mol_m3": json_number(refined),
            "pressure_pa": json_number(p),
            "dp_drho_pa_m3_mol": json_number(stiffness),
            "alpha_residual": json_number(ar),
        }
        if branch != "mechanically-unstable":
            coarse = state(model, temperature, pressure, density, water, STEP)
            fine = state(model, temperature, pressure, refined, water, STEP / 2)
            check_refinement(coarse, fine)
            for key, value in fine.items():
                entry[key] = [json_number(v) for v in value] if key == "ln_phi" else json_number(value)
            if branch != "nonphysical-interior":
                exteriors.append((fine["gibbs_j_mol"], len(roots)))
        roots.append(entry)
    if not exteriors:
        raise ValueError(f"{case_id}: no physical exterior root")
    selected_index = min(exteriors)[1]
    return {
        "id": case_id,
        "temperature_k": json_number(temperature),
        "target_pressure_pa": json_number(pressure),
        "mole_fractions": [json_number(1 - water), json_number(water)],
        "spinodal_densities_mol_m3": [json_number(density) for density in spins],
        "roots": roots,
        "selected_exterior_root_index": selected_index,
    }


def build_fixture():
    records = load_inputs()
    model = BinaryPotential(records)
    scout = BinaryPotential(cast_numbers(records))
    warm = []
    for t in ("323.1", "348.1", "373.1"):
        for p_mpa in (2, 8, 20):
            for feed, x_water in (("dry", "0"), ("wet", "0.001")):
                warm.append(solve_case(
                    model, scout, f"{feed}-{t}k-{p_mpa}mpa", D(t), D(p_mpa * 1_000_000), D(x_water)
                ))
    warm.append(solve_case(model, scout, "trace-348.1k-8mpa", D("348.1"), D(8_000_000), D("1e-8")))
    cool = [
        solve_case(model, scout, f"dry-293.15k-{p_mpa}mpa", D("293.15"), D(p_mpa * 1_000_000), D(0))
        for p_mpa in (5, 6, 10)
    ]
    cool.append(solve_case(model, scout, "wet-293.15k-6mpa", D("293.15"), D(6_000_000), D("0.001")))

    for case in warm:
        if [root["branch"] for root in case["roots"]] != ["single-exterior"]:
            raise ValueError(f"{case['id']}: expected a unique exterior root in the warm reference design")
    for case, branch in zip(
        cool, ("low-density-exterior", "high-density-exterior", "high-density-exterior", "high-density-exterior"),
        strict=True,
    ):
        roots = case["roots"]
        selected = roots[case["selected_exterior_root_index"]]
        if selected["branch"] != branch or not any(root["branch"] == "nonphysical-interior" for root in roots):
            raise ValueError(f"{case['id']}: cool root topology evidence is missing")
    at_five_mpa = cool[0]
    selected = at_five_mpa["roots"][at_five_mpa["selected_exterior_root_index"]]
    if not any(root["branch"] == "nonphysical-interior" and root["gibbs_j_mol"] < selected["gibbs_j_mol"]
               for root in at_five_mpa["roots"]):
        raise ValueError("5 MPa diagnostic no longer demonstrates invalid unconstrained Gibbs ranking")

    return {
        "schema": "eos-cg-2021-co2-water-roots-v1",
        "component_order": COMPONENTS,
        "scope": {
            "warm_homogeneous_cases": "CO2-rich homogeneous solution verification at 323.1–373.1 K and 2–20 MPa absolute, with reference mole fractions from dry CO2 through 0.001 water.",
            "cooler_diagnostic_cases": "Subcritical root topology only, outside the warm CCS slice. Selected roots are ranked among physical exteriors at fixed T, p, and composition.",
            "limitations": "Finite isotherm search. Fixed-composition mechanical and Gibbs-root checks do not assess composition stability, aqueous appearance, or VLE. This fixture is formulation agreement, with no experimental accuracy, aqueous, or transport qualification.",
        },
        "provenance": {
            "generator": Path(__file__).relative_to(ROOT).as_posix(),
            "generator_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
            "python": PYTHON_VERSION,
            "decimal_precision_digits": PRECISION,
            "input": INPUT.relative_to(ROOT).as_posix(),
            "input_sha256": INPUT_SHA256,
            "coefficient_inventory_revision": "a65b099b891df2c8f315cfbfc57ba820d6d4ca0f",
            "sources": {
                "EOS-CG-2021": "https://doi.org/10.1007/s10765-023-03263-6",
                "CO2/H2O reducing and departure": "https://doi.org/10.1016/j.jct.2015.05.015",
                "CO2 pure": "https://doi.org/10.1063/1.555991",
                "H2O pure": "https://doi.org/10.1063/1.1461829",
            },
            "independence": "Scalar published Helmholtz equation evaluated independently in Python, with shared coefficient data. Pressure, stiffness, calorics and chemical potentials use independent numerical derivatives, with Decimal roots and derivative-step refinement. No Rust calls or Rust outputs.",
        },
        "reference_state": {
            "gas_constant_j_mol_k": float(R),
            "caloric_reference_id": "eos-cg-2021-embedded-pure-fluid-offsets",
            "definition": "Embedded Span–Wagner CO2 ideal constants with IIR offset and embedded Wagner–Pruss H2O ideal constants. Pure temperature/reference terms scaled by their source R divided by mixture R. Unit ideal log-density term plus ideal entropy of mixing; residual enthalpy subtracts the matching ideal gas at the same T and composition.",
            "ln_phi_definition": "ln(f_i/(x_i p)) at positive x_i; one-sided infinite-dilution limit at x_i=0. Dry rows carry the H2O limit in component order.",
        },
        "density_search_mol_m3": DENSITY_LIMITS,
        "comparison_budget_rule": "abs(actual - expected) <= atol + rtol * abs(expected), elementwise for arrays",
        "comparison_budgets": BUDGETS,
        "warm_homogeneous_cases": warm,
        "cooler_diagnostic_cases": cool,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="write a new candidate outside the versioned fixture")
    args = parser.parse_args()
    if platform.python_implementation() != "CPython" or platform.python_version() != PYTHON_VERSION:
        parser.error(f"requires CPython {PYTHON_VERSION} for exact fixture reproduction")
    with localcontext() as ctx:
        ctx.prec = PRECISION
        fixture = build_fixture()
    generated = (json.dumps(fixture, indent=2, ensure_ascii=False, allow_nan=False) + "\n").encode("utf-8")
    if args.output:
        with args.output.open("xb") as candidate:
            candidate.write(generated)
        print(f"Wrote {args.output}")
    elif FIXTURE.read_bytes() != generated:
        raise SystemExit(f"{FIXTURE} differs from regenerated data")
    else:
        print("PASS: 19 warm homogeneous and 4 cooler diagnostic cases reproduced")


if __name__ == "__main__":
    main()
