"""Generate independent cCOSMO activity / SciPy contact references."""

import hashlib
import importlib.metadata
import json
from pathlib import Path
import sys

import cCOSMO
import numpy as np
from scipy.optimize import least_squares, minimize

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "data/source-extracts"
PROFILES = SOURCE / "cosmo-sac-pyscf-v1"
PARAMETERS = PROFILES / "params.json"
EXTRACTION = SOURCE / "cosmo-extraction-v1.json"
FURFURAL = SOURCE / "cosmo-furfural-extraction-v1.json"
CIDS = {
    "benzene": "241", "n-hexane": "8058", "sulfolane": "31347",
    "n-formylmorpholine": "20417", "methanol": "887", "water": "962",
    "furfural": "7362", "2-methyltetrahydrofuran": "7301", "cyclopentyl-methyl-ether": "138539",
}
LN_GAMMA_ATOL = 1e-8
CONTACT_ATOL = 2e-7


def reference(ids, fit):
    database = cCOSMO.DirectImport()
    cids = [CIDS[name] for name in ids]
    for cid in cids:
        database.add_profile(cid, str(PROFILES))
    model = cCOSMO.COSMO3(cids, database)
    constants = model.get_mutable_COSMO_constants()
    constants.Gamma_rel_tol = 1e-12
    for name, value in fit.items():
        setattr(constants, name, value)
    return model


def activity(model, ids, temperature, dsp):
    def base(x):
        return model.get_lngamma_comb(temperature, x) + model.get_lngamma_resid(temperature, x)

    if not dsp:
        return base
    if len(ids) == 2:
        return lambda x: base(x) + model.get_lngamma_disp(x)

    # Derive binary coefficients by calling cCOSMO at binary equimolar points.
    # The gradient of their pairwise extensive potential is the extension
    # under test. cCOSMO's dispersion method accepts only binary mixtures.
    terms = np.zeros((len(ids), len(ids)))
    for i, first in enumerate(ids):
        for j, second in enumerate(ids[:i]):
            pair = reference([first, second], {})
            terms[i, j] = terms[j, i] = 4 * pair.get_lngamma_disp(np.array([0.5, 0.5]))[0]

    def evaluate(x):
        partial = terms @ x
        return base(x) + partial - 0.5 * (x @ partial)

    return evaluate


def contact(feed, lngamma):
    """Split by directly minimizing total Gibbs energy over extract mole amounts."""
    def phase(amounts):
        total = amounts.sum()
        x = amounts / total
        return x, np.log(x) + lngamma(x)

    def gibbs_and_gradient(ext):
        raf = feed - ext
        _, mu_ext = phase(ext)
        _, mu_raf = phase(raf)
        return ext @ mu_ext + raf @ mu_raf, mu_ext - mu_raf

    homogeneous = feed @ (np.log(feed) + lngamma(feed))
    eps = 1e-8
    bounds = [(eps * zi, (1 - eps) * zi) for zi in feed]
    candidates = []
    for allocation in ([0.35, 0.05, 0.9], [0.65, 0.2, 0.8], [0.8, 0.35, 0.95]):
        solution = minimize(gibbs_and_gradient, feed * allocation, method="SLSQP",
                            jac=True, bounds=bounds, options={"ftol": 1e-12})
        if solution.fun < homogeneous - 1e-8:
            root = least_squares(lambda ext: gibbs_and_gradient(ext)[1], solution.x,
                                 bounds=np.asarray(bounds).T, gtol=1e-12)
            energy, gradient = gibbs_and_gradient(root.x)
            if np.linalg.norm(gradient, np.inf) < 1e-8 and energy < homogeneous - 1e-8:
                candidates.append((energy, root.x))
    if not candidates:
        return None
    energy, ext = min(candidates, key=lambda candidate: candidate[0])
    raf = feed - ext
    if phase(ext)[0][2] < phase(raf)[0][2]:
        raf, ext = ext, raf
    return {"raffinate": phase(raf)[0].tolist(), "extract": phase(ext)[0].tolist(),
            "extract_mole_fraction": float(ext.sum()), "gibbs_change_over_rt": float(energy - homogeneous)}


def main(output):
    fit = json.loads(PARAMETERS.read_text())["final_params"]
    points = []
    probes = [
        (["methanol", "water"], 323.15, [0.2842, 0.7158]),
        (["methanol", "water"], 346.38, [0.501, 0.499]),
        (["methanol", "water"], 363.15, [0, 1]),
        (["methanol", "n-formylmorpholine"], 308.15, [0.3, 0.7]),
        (["water", "n-formylmorpholine"], 308.15, [0.3, 0.7]),
        (["benzene", "n-hexane", "sulfolane"], 308.15, [0.33, 0.25, 0.42]),
        (["benzene", "n-hexane", "n-formylmorpholine"], 308.15, [0.33, 0.25, 0.42]),
    ]
    for ids, temperature, x in probes:
        model = reference(ids, fit)
        for dsp in [False, True] if "sulfolane" not in ids else [False]:
            lngamma = activity(model, ids, temperature, dsp)
            inv_t = 1 / temperature
            step = 1e-7
            # Gibbs–Helmholtz on external excess Gibbs, J/mol. Stay at fixed x.
            h_e = 8.31446261815324 * (np.asarray(x) @ (
                activity(model, ids, 1 / (inv_t + step), dsp)(np.asarray(x)) -
                activity(model, ids, 1 / (inv_t - step), dsp)(np.asarray(x))
            )) / (2 * step)
            points.append(dict(ids=ids, temperature_k=temperature, x=x, dsp=dsp,
                               ln_gamma=lngamma(np.asarray(x)).tolist(), h_e_j_mol=h_e))

    contacts = []
    for case in json.loads(EXTRACTION.read_text(encoding="utf-8"))["cases"]:
        solvent = case["solvent"]
        ids = ["benzene", "n-hexane", solvent]
        masses = [78.11184, 86.17536, case["solvent_molar_mass_g_mol"]]
        benzene = 0.5 * (case["extract_benzene"] + case["raffinate_benzene"])
        solvent_feed = 0.5 * (case["extract_solvent"] + case["raffinate_solvent"])
        feed = np.asarray([benzene, 1 - benzene - solvent_feed, solvent_feed]) / masses
        feed /= feed.sum()
        temperature = case["temperature_k"]
        model = reference(ids, fit)
        for dsp in [False, True] if solvent != "sulfolane" else [False]:
            split = contact(feed, activity(model, ids, temperature, dsp))
            contacts.append(dict(ids=ids, temperature_k=temperature, z=feed.tolist(),
                                 dsp=dsp, split=split))

    furfural = json.loads(FURFURAL.read_text(encoding="utf-8"))
    for case in furfural["cases"]:
        ids = ["furfural", "water", case["solvent"]]
        masses = [furfural["solute_molar_mass_g_mol"],
                  furfural["water_molar_mass_g_mol"],
                  case["solvent_molar_mass_g_mol"]]
        mass_feed = 0.5 * (np.asarray(case["extract_mass_fractions"])
                           + np.asarray(case["raffinate_mass_fractions"]))
        feed = mass_feed / masses
        feed /= feed.sum()
        temperature = case["temperature_k"]
        model = reference(ids, fit)
        for dsp in [False, True]:
            split = contact(feed, activity(model, ids, temperature, dsp))
            if split is None:
                raise ValueError(f"{ids} at {temperature} K did not yield a two-liquid reference")
            contacts.append(dict(ids=ids, temperature_k=temperature, z=feed.tolist(),
                                 dsp=dsp, split=split))

    # NHB-only profiles exercise Clapeyron's pinned default base constants
    # without the asymmetric OH–OT entry affecting the numerical comparison.
    neutral_ids = ["benzene", "n-hexane"]
    matched_clapeyron = reference(neutral_ids, {})
    constants = matched_clapeyron.get_mutable_COSMO_constants()
    constants.AEFFPRIME = 7.50
    constants.R = 0.001987
    neutral_x = [0.4, 0.6]
    neutral_t = 308.15
    sources = [PARAMETERS, EXTRACTION, FURFURAL, *sorted(PROFILES.glob("*.sigma")), Path(__file__).resolve()]
    fixture = {
        "reference": "usnistgov/COSMOSAC at 1b82456be38026719b16cad4076109bef3fcb309",
        "versions": {package: importlib.metadata.version(package) for package in ["cCOSMO", "numpy", "scipy"]},
        "sha256": {str(path.relative_to(ROOT)): hashlib.sha256(path.read_bytes()).hexdigest() for path in sources},
        "tolerances": {"ln_gamma": LN_GAMMA_ATOL, "contact_mole_fraction": CONTACT_ATOL,
                       "h_e_j_mol": 0.04},
        "activity": points,
        "contact": contacts,
        "clapeyron_neutral_probe": {
            "temperature_k": neutral_t, "x": neutral_x,
            "ln_gamma": activity(matched_clapeyron, neutral_ids, neutral_t, False)(
                np.asarray(neutral_x)).tolist(),
        },
    }
    Path(output).write_text(json.dumps(fixture, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main(sys.argv[1])
