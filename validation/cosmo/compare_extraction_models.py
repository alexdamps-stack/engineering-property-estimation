"""Compare LLE formulations using measured tie lines and a common Gibbs solver."""

import argparse
from functools import lru_cache
from hashlib import sha256
from importlib.metadata import version
import json
from pathlib import Path

import cCOSMO
import numpy as np
from scipy.interpolate import LinearNDInterpolator
from scipy.optimize import least_squares, minimize

from generate_reference import CIDS, PARAMETERS, PROFILES, SOURCE


ARCHIVES = {
    "furfural": ("10.1016/j.jct.2017.02.016", "aea2211ff4452ce8200ef04c911cac80b610cc694010bb97330c7dc560e4b283"),
    "refinery": ("10.1016/j.jct.2009.10.010", "dc4402d1f4266f59b8c750c7f5ff1fcdeccc2e40af8e3039c47997c39512ce3a"),
    "external": ("10.1021/acs.jced.8b00222", "404170243945b9e30cd8b66af3b70cdb7b1e18198397e681c5895835b91e3b6d"),
}
SYSTEMS = {
    "2-methyltetrahydrofuran": (["furfural", "water", "2-methyltetrahydrofuran"], [96.08406, 18.01528, 86.1323]),
    "cyclopentyl-methyl-ether": (["furfural", "water", "cyclopentyl-methyl-ether"], [96.08406, 18.01528, 100.15888]),
    "sulfolane": (["benzene", "n-hexane", "sulfolane"], [78.11184, 86.17536, 120.17]),
    "n-formylmorpholine": (["benzene", "n-hexane", "n-formylmorpholine"], [78.11184, 86.17536, 115.13]),
}
DMOL_KEYS = {
    "furfural": "HYBBIBNJHNGZAN-UHFFFAOYSA-N",
    "water": "XLYOFNOQVPJJNP-UHFFFAOYSA-N",
    "2-methyltetrahydrofuran": "JWUJQDFVADABEY-RXMQYKEDSA-N",
    "benzene": "UHOVQNZJYSORNB-UHFFFAOYSA-N",
    "n-hexane": "VLKZOEOYAKHREP-UHFFFAOYSA-N",
    "sulfolane": "HXJUTPCZVOIRIF-UHFFFAOYSA-N",
    "n-formylmorpholine": "LCEDQNDDFOCWGG-UHFFFAOYSA-N",
}
REFERENCE_T = 313.15
ALPHA = 0.30
KPI_RTOL = 0.05


def normalize(x):
    return x / x.sum(axis=-1, keepdims=True)


def read_archive(key, path):
    doi, digest = ARCHIVES[key]
    raw = Path(path).read_bytes()
    if sha256(raw).hexdigest() != digest:
        raise ValueError(f"ThermoML hash mismatch for {doi}")
    return json.loads(raw)["PureOrMixtureData"]


def compositions(block, component_numbers, extract_phase):
    """Return one-based source rows with solvent-rich and solvent-lean mass fractions."""
    variables = {entry["nVarNumber"]: entry for entry in block["Variable"]}
    properties = {entry["nPropNumber"]: entry for entry in block["Property"]}
    for row, values in enumerate(block["NumValues"], 1):
        phases = {f"Liquid mixture {i}": {} for i in [1, 2]}
        temperature = None
        for value in values["VariableValue"]:
            variable = variables[value["nVarNumber"]]
            component = variable["VariableID"].get("RegNum")
            if component is None:
                temperature = value["nVarValue"]
            else:
                phase = variable["VarPhaseID"]["eVarPhase"]
                phases[phase][component["nOrgNum"]] = value["nVarValue"]
        for value in values["PropertyValue"]:
            prop = properties[value["nPropNumber"]]
            phase = prop["PropPhaseID"]["ePropPhase"]
            component = prop["Property-MethodID"]["RegNum"]["nOrgNum"]
            phases[phase][component] = value["nPropValue"]
        for phase in phases.values():
            missing, = set(component_numbers) - phase.keys()
            phase[missing] = 1 - sum(phase.values())
        endpoints = np.array([[phases[f"Liquid mixture {i}"][j] for j in component_numbers]
                              for i in [3 - extract_phase, extract_phase]])
        if temperature is None or np.any(endpoints <= 0) or endpoints[1, -1] <= endpoints[0, -1]:
            raise ValueError(f"Invalid phase reconstruction in row {row}: {endpoints}")
        yield row, temperature, endpoints


def binary_pairs(first, second, extract_phase, temperature_range):
    """Combine the two separately published water/ether branches at identical T."""
    rows = {}
    for block in [first, second]:
        for value in block["NumValues"]:
            temperature = value["VariableValue"][0]["nVarValue"]
            prop = value["PropertyValue"][0]
            phase = block["Property"][prop["nPropNumber"] - 1]["PropPhaseID"]["ePropPhase"]
            rows.setdefault(temperature, {})[phase] = prop["nPropValue"]
    for temperature, phases in sorted(rows.items()):
        if temperature_range[0] <= temperature <= temperature_range[1] and len(phases) == 2:
            w = np.array([phases[f"Liquid mixture {i}"] for i in [3 - extract_phase, extract_phase]])
            yield temperature, np.column_stack([np.zeros(2), 1 - w, w])


def nrtl(x, temperature, coefficients):
    tau = coefficients * np.asarray(REFERENCE_T / temperature)[..., None, None]
    return nrtl_activity(x, tau, ALPHA)


def nrtl_activity(x, tau, alpha):
    weights = np.exp(-alpha * tau)
    weighted_x = x[..., :, None] * weights
    denominator = weighted_x.sum(axis=-2)
    weighted_tau = (weighted_x * tau).sum(axis=-2) / denominator
    return weighted_tau + np.sum((x / denominator)[..., None, :] * weights
                                 * (tau - weighted_tau[..., None, :]), axis=-1)


def fit_with_glass_water_pair(training, masses):
    """Keep Glass's globally regressed water/2-MTHF pair fixed."""
    temperatures = np.array([t for t, _ in training])
    raf, ext = normalize(np.stack([w for _, w in training]) / masses).swapaxes(0, 1)
    log_x_ratio = np.log(ext / raf)
    alpha = np.full((3, 3), ALPHA)
    alpha[1, 2] = alpha[2, 1] = 0.38551
    fitted_pair = np.array([[False, True, True], [True, False, False], [True, False, False]])

    def tau(t, parameters):
        scale = np.asarray(REFERENCE_T / t)
        shape = scale.shape + (3, 3)
        result = np.zeros(shape)
        result[..., fitted_pair] = parameters * scale[..., None]
        # Glass thesis, Eq. (3.7) and Table E.5, 1 = 2-MTHF, 2 = water.
        delta = 298.15 / t - 1
        result[..., 2, 1] = 1.8457 - 0.42682 * delta
        result[..., 1, 2] = 3.1987 - 3.5423 * delta
        return result

    def residual(parameters):
        values = tau(temperatures, parameters)
        return (log_x_ratio + nrtl_activity(ext, values, alpha)
                - nrtl_activity(raf, values, alpha)).ravel()

    rng = np.random.default_rng(2160)
    starts = [np.zeros(4), *rng.uniform(-4, 8, size=(15, 4))]
    fits = [least_squares(residual, start, bounds=(-12, 16), max_nfev=250) for start in starts]
    best = min(fits, key=lambda fit: fit.cost)
    return lambda t, x: nrtl_activity(x, tau(t, best.x), alpha), best.x


def check_glass_binary(gamma):
    """Reproduce Table E.4 using the rounded published coefficients."""
    for t, expected in [(303.15, [0.023360, 0.82647]),
                        (323.15, [0.017697, 0.82263]),
                        (343.15, [0.013926, 0.81697])]:
        def potential(y):
            x = np.array([0.0, 1 - y, y])
            return np.log(x[1:]) + gamma(t, x)[1:]

        result = least_squares(lambda y: potential(y[0]) - potential(y[1]),
                               [0.02, 0.82], bounds=([0.001, 0.6], [0.2, 0.999]), gtol=1e-14)
        np.testing.assert_allclose(result.fun, 0, atol=1e-10, rtol=0)
        np.testing.assert_allclose(result.x, expected, atol=1e-5, rtol=0)


def marginal_activity(x, coefficients):
    """Activity from the gradient of gE/RT = sum(xi*xj*(Aij*xi + Aji*xj))."""
    partial = x * (x @ coefficients.T) * 2 + x**2 @ coefficients
    return partial - (2 / 3) * np.sum(x * partial, axis=-1, keepdims=True)


def cosmo_activity(keys, directory, fit, additive_dispersion=False):
    """Cache the pure reference at each T and use cCOSMO's segment solver."""
    database = cCOSMO.DirectImport()
    for key in keys:
        database.add_profile(key, str(directory))
    model = cCOSMO.COSMO3(keys, database)
    constants = model.get_mutable_COSMO_constants()
    constants.Gamma_rel_tol = 1e-12
    for name, value in fit.items():
        setattr(constants, name, value)
    profiles = [database.get_profile(key) for key in keys]
    area = np.stack([np.concatenate([p.profiles.nhb.psigmaA, p.profiles.oh.psigmaA,
                                     p.profiles.ot.psigmaA]) for p in profiles])
    area_per_molecule = np.array([profile.A_COSMO_A2 for profile in profiles])
    pure_profile = area / area_per_molecule[:, None]
    effective_area = constants.AEFFPRIME
    dispersion = np.zeros((3, 3))
    if additive_dispersion:
        for i in range(len(keys)):
            for j in range(i):
                pair = cCOSMO.COSMO3([keys[i], keys[j]], database)
                dispersion[i, j] = dispersion[j, i] = 4 * pair.get_lngamma_disp(np.array([0.5, 0.5]))[0]

    @lru_cache(maxsize=64)
    def pure(t):
        return np.array([np.log(model.get_Gamma(t, p)) for p in pure_profile])

    def gamma(t, x):
        ln_segment = np.log(model.get_Gamma(t, (x @ area) / (x @ area_per_molecule)))
        partial_dispersion = dispersion @ x
        return (model.get_lngamma_comb(t, x)
                + np.sum(area * (ln_segment - pure(t)), axis=1) / effective_area
                + partial_dispersion - 0.5 * (x @ partial_dispersion))

    if not additive_dispersion:
        for x in [np.array([.25, .6, .15]), np.array([0., .9, .1])]:
            expected = model.get_lngamma_comb(313.15, x) + model.get_lngamma_resid(313.15, x)
            np.testing.assert_allclose(gamma(313.15, x), expected,
                                       atol=1e-10, rtol=0)
    return gamma


def fit_models(training, masses, base):
    temperatures = np.array([temperature for temperature, _ in training])
    endpoints = normalize(np.stack([w for _, w in training]) / masses)
    raf, ext = endpoints.swapaxes(0, 1)
    present = raf > 0
    log_x_ratio = np.log(np.divide(ext, raf, out=np.ones_like(ext), where=present))
    scale = REFERENCE_T / temperatures
    difference = np.stack([base(t, e) - base(t, r)
                           for t, (r, e) in zip(temperatures, endpoints)])
    yield "COSMO-SAC PySCF", base, None

    def full_matrix(values):
        result = np.zeros((3, 3))
        result[~np.eye(3, dtype=bool)] = values
        return result

    for symmetric in [True, False]:
        def correction(x, a, symmetric=symmetric):
            if not symmetric:
                return marginal_activity(x, a)
            partial = x @ a
            return partial - 0.5 * np.sum(x * partial, axis=-1, keepdims=True)

        basis = [full_matrix(unit) for unit in np.eye(6)]
        if symmetric:
            basis = [(a + a.T) / 2 for a in basis if np.nonzero(a)[0][0] < np.nonzero(a)[1][0]]
        columns = np.stack([((correction(ext, a) - correction(raf, a))
                             * scale[:, None])[present] for a in basis], axis=1)
        fitted = np.linalg.lstsq(columns, -(log_x_ratio + difference)[present], rcond=None)[0]
        matrix = sum(a * b for a, b in zip(basis, fitted))
        label = "COSMO-SAC + symmetric correction" if symmetric else "COSMO-SAC + asymmetric correction"
        yield label, lambda t, x, a=matrix, fn=correction: base(t, x) + (REFERENCE_T / t) * fn(x, a), matrix

    def residual(values):
        tau = full_matrix(values)
        return (log_x_ratio + nrtl(ext, temperatures, tau) - nrtl(raf, temperatures, tau))[present]

    # Fit the six directed terms with fixed alpha and tau proportional to 1/T.
    # Multiple starts are ranked on training isoactivity alone.
    rng = np.random.default_rng(2160)
    starts = [np.zeros(6), *rng.uniform(-4, 8, size=(15, 6))]
    fits = [least_squares(residual, start, bounds=(-12, 16), max_nfev=250) for start in starts]
    best = min(fits, key=lambda fit: fit.cost)
    matrix = full_matrix(best.x)
    yield "NRTL", lambda t, x: nrtl(x, t, matrix), matrix


def gibbs_split(feed, gamma):
    """Minimize extensive Gibbs energy over component allocations to two liquids."""
    def state(amounts):
        x = amounts / amounts.sum()
        return np.log(x) + gamma(x)

    def objective(fraction):
        ext = fraction * feed
        raf = feed - ext
        mu_ext, mu_raf = state(ext), state(raf)
        return ext @ mu_ext + raf @ mu_raf, feed * (mu_ext - mu_raf)

    homogeneous = feed @ state(feed)
    bounds = [(1e-9, 1 - 1e-9)] * len(feed)
    candidates = []
    for start in [[0.35, 0.05, 0.9], [0.65, 0.2, 0.8], [0.8, 0.35, 0.95],
                  [0.2, 0.02, 0.99], [0.55, 0.45, 0.65], [0.55, 0.4, 0.57]]:
        result = minimize(objective, start, jac=True, method="SLSQP", bounds=bounds,
                          options={"ftol": 1e-13, "maxiter": 100})
        if result.fun < homogeneous - 1e-9:
            root = least_squares(lambda f: objective(f)[1] / feed, result.x,
                                 bounds=np.asarray(bounds).T, gtol=1e-12)
            energy, gradient = objective(root.x)
            if energy < homogeneous - 1e-9 and np.max(np.abs(gradient / feed)) < 1e-8:
                candidates.append((energy, root.x))
    if not candidates:
        return None
    _, allocation = min(candidates, key=lambda candidate: candidate[0])
    phases = np.stack([1 - allocation, allocation]) * feed
    if normalize(phases)[0, -1] > normalize(phases)[1, -1]:
        phases = phases[::-1]
    return phases


def metrics(amounts):
    w = normalize(amounts)
    component_split = amounts[1] / amounts.sum(axis=0)
    return np.array([component_split[0], component_split[1], component_split[2],
                     (w[1, 0] / w[0, 0]) / (w[1, 1] / w[0, 1]), amounts[1].sum() / amounts.sum()])


def interpolated_split(training, masses):
    """Interpolate measured phase inventory inside the sampled tie-line hull."""
    coordinates = []
    extracts = []
    for t, w in training:
        for beta in np.linspace(0, 1, 21):
            feed = (1 - beta) * w[0] + beta * w[1]
            coordinates.append([t, *feed[:2]])
            extracts.append(beta * w[1])
    model = LinearNDInterpolator(coordinates, extracts, rescale=True)

    def split(t, feed):
        z = normalize(feed * masses)
        ext = model(t, *z[:2])
        raf = z - ext
        if np.all(np.isfinite(ext)) and np.all(ext > 0) and np.all(raf > 0):
            amounts = np.stack([raf, ext]) / masses
            return amounts / amounts.sum()
        return None

    return split


def evaluate(cases, masses, solve, extract_mass_fraction=0.5):
    rows = []
    # Measured phases define the feed, never a solver initial guess.
    for row, temperature, endpoints in cases:
        amounts = endpoints * np.array([[1 - extract_mass_fraction], [extract_mass_fraction]])
        feed = normalize(amounts.sum(axis=0) / masses)
        split = solve(temperature, feed)
        if split is not None:
            np.testing.assert_allclose(split.sum(axis=0), feed, atol=1e-12, rtol=0)
        observed = metrics(amounts)
        computed = None if split is None else metrics(split * masses)
        rows.append({"row": row, "temperature_k": temperature, "feed": feed.tolist(),
                     "measured_mass_fractions": endpoints.tolist(), "measured_kpis": observed.tolist(),
                     "computed_mole_amounts": None if split is None else split.tolist(),
                     "computed_kpis": None if computed is None else computed.tolist(),
                     "relative_errors": None if computed is None else (computed / observed - 1).tolist()})
    return rows


def summarize(rows):
    errors = np.asarray([row["relative_errors"] for row in rows if row["relative_errors"] is not None])
    if not len(errors):
        return f"0/{len(rows)} splits"
    hits = np.sum(np.abs(errors) <= KPI_RTOL, axis=0)
    mae, worst = 100 * np.mean(abs(errors), axis=0), 100 * np.max(abs(errors), axis=0)
    return (f"{len(errors)}/{len(rows)} splits, within 5% {hits.tolist()}, "
            f"mean {mae.round(2).tolist()}%, max {worst.round(2).tolist()}%")


def main(args):
    furfural = read_archive("furfural", args.furfural)
    refinery = read_archive("refinery", args.refinery)
    external = list(compositions(read_archive("external", args.external)[8], [2, 1, 3], 2))
    print("KPI order: solute recovery, carrier carryover, solvent recovery, selectivity, extract mass fraction")
    fit = json.loads(PARAMETERS.read_text())["final_params"]
    report = {"versions": {package: version(package) for package in ["cCOSMO", "numpy", "scipy"]},
              "archives": ARCHIVES, "systems": {}}
    for index, (solvent, (ids, masses)) in enumerate(SYSTEMS.items()):
        if args.system and solvent not in args.system:
            continue
        masses = np.array(masses)
        if index < 2:
            cases = list(compositions(furfural[9 + index], [3, 4, 1 + index], 1))
            reserved = {8, 19, 30}
        else:
            cases = list(compositions(refinery[index - 2], [3, 1, [2, 4][index - 2]], 2))
            original = json.loads((SOURCE / "cosmo-extraction-v1.json").read_text())["cases"]
            reserved = {row for row, t, w in cases for case in original
                        if case["solvent"] == solvent and t == case["temperature_k"]
                        and np.isclose(w[1, 0], case["extract_benzene"])}
        holdout = [case for case in cases if case[0] % 3 == 2 or case[0] in reserved]
        training = [(t, w) for row, t, w in cases if row % 3 != 2 and row not in reserved]
        ternary_training = list(training)
        if index < 2:
            limits = min(t for t, _ in training), max(t for t, _ in training)
            i = 5 + 2 * index
            training.extend(binary_pairs(furfural[i], furfural[i + 1], 1, limits))
        print(f"\n{solvent} training {len(training)}, holdout rows {[row for row, _, _ in holdout]}", flush=True)
        keys = [CIDS[i] for i in ids]
        models = list(fit_models(training, masses, cosmo_activity(keys, PROFILES, fit)))
        if index == 0:
            glass, coefficients = fit_with_glass_water_pair(ternary_training, masses)
            check_glass_binary(glass)
            models.append(("NRTL with Glass water/2-MTHF pair", glass, coefficients))
        if solvent != "sulfolane":
            models.insert(1, ("COSMO-SAC PySCF + additive dispersion",
                              cosmo_activity(keys, PROFILES, fit, additive_dispersion=True), None))
        if args.dmol_profiles and all(i in DMOL_KEYS for i in ids):
            models.insert(0, ("COSMO-SAC 2010 DMol3",
                              cosmo_activity([DMOL_KEYS[i] for i in ids], args.dmol_profiles, {}), None))
        case_report = report["systems"][solvent] = {}
        solvers = [(label, lambda t, z, gamma=fn: gibbs_split(z, lambda x: gamma(t, x)), matrix)
                   for label, fn, matrix in models]
        solvers.append(("Measured tie-line interpolation", interpolated_split(training, masses), None))
        for label, solve, matrix in solvers:
            if args.contact:
                temperature, solute, carrier = args.contact
                mass_feed = np.array([solute, carrier, 1 - solute - carrier])
                lo, hi = min(t for t, _ in ternary_training), max(t for t, _ in ternary_training)
                if not (lo <= temperature <= hi and np.all(mass_feed > 0)):
                    raise ValueError(f"Contact requires three positive fractions and T in [{lo}, {hi}] K")
                split = solve(temperature, normalize(mass_feed / masses))
                amounts = None if split is None else split * masses
                case_report[label] = None if amounts is None else {
                    "phase_mass_fractions": normalize(amounts).tolist(),
                    "kpis": metrics(amounts).tolist(),
                    "carrier_in_extract_kg_per_kg_feed": float(amounts[1, 1] / amounts.sum()),
                    "solvent_in_raffinate_kg_per_kg_feed": float(amounts[0, 2] / amounts.sum()),
                }
                print(f"  {label} {case_report[label]}", flush=True)
                continue
            results = {"holdout": evaluate(holdout, masses, solve)}
            if index == 1:
                lo, hi = min(t for _, t, _ in cases), max(t for _, t, _ in cases)
                in_window = [(row, t, w) for row, t, w in external if lo <= t <= hi]
                results["external"] = evaluate(in_window, masses, solve)
                if label in ("NRTL", "Measured tie-line interpolation"):
                    for fraction in (0.25, 0.75):
                        results[f"external_extract_mass_{fraction}"] = evaluate(
                            in_window, masses, solve, extract_mass_fraction=fraction)
            case_report[label] = {"matrix": None if matrix is None else matrix.tolist(), **results}
            for group, rows in results.items():
                print(f"  {label} {group}: {summarize(rows)}", flush=True)
    Path(args.output).write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("furfural", help="Männistö ThermoML JSON")
    parser.add_argument("refinery", help="Mahmoudi ThermoML JSON")
    parser.add_argument("external", help="Independent CPME ThermoML JSON")
    parser.add_argument("output")
    parser.add_argument("--system", action="append", choices=SYSTEMS, help="Limit to a named solvent")
    parser.add_argument("--contact", type=float, nargs=3, metavar=("T_K", "W_SOLUTE", "W_CARRIER"),
                        help="Calculate a single contact for the named solvent")
    parser.add_argument("--dmol-profiles", type=Path, help="Local NIST COSMOSAC profiles/UD/sigma3 directory")
    arguments = parser.parse_args()
    if arguments.contact and len(arguments.system or []) != 1:
        parser.error("--contact requires one --system")
    main(arguments)
