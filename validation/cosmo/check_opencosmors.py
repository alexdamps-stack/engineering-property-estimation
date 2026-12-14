"""Reproduce the separate TUHH openCOSMO-RS reference using its own surfaces."""

import hashlib
import importlib.metadata
import json
from pathlib import Path
import subprocess
import sys

import numpy as np
from opencosmorspy.cosmors import COSMORS
from opencosmorspy.parameterization import Parameterization, openCOSMORS24a, openCOSMORS25a

COMMIT = "b36aab480c1bcfdcf5f45526bd686e906b9d9861"

checkout = Path(sys.argv[1]).resolve()
revision = subprocess.check_output(["git", "-C", checkout, "rev-parse", "HEAD"], text=True).strip()
if revision != COMMIT:
    raise SystemExit(f"Use openCOSMO-RS_py at {COMMIT}, found {revision}")

surface_directory = checkout / "tests/COSMO_ORCA"
paths = [
    surface_directory / "CH4O_001_methanol/COSMO_TZVPD/CH4O_001_methanol_c000.orcacosmo",
    surface_directory / "H2O/COSMO_TZVPD/H2O_c000.orcacosmo",
]
surface_hashes = [
    "e6ba47af29758c3d4b4c762efc89458bdd5947bd634623b911488e303b10be53",
    "3bef73621d451e4be68235bfcf9f3f01f7522d52bceab9f9f6816e2d3df71023",
]


def surface_digest(path):
    # Git may check these upstream text files out with CRLF on Windows.
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


model = COSMORS(par=Parameterization("default_orca"))
print(f'opencosmorspy {importlib.metadata.version("opencosmorspy")} {revision} default_orca')
for path, expected in zip(paths, surface_hashes):
    digest = surface_digest(path)
    if digest != expected:
        raise SystemExit(f"Unexpected surface contents for {path.name}: {digest}")
    print(path.name, digest)
    model.add_molecule([str(path)])

for x in [[0.2842, 0.7158], [0.0, 1.0]]:
    model.add_job(np.array(x), 323.15, refst="pure_component")
results = model.calculate()["tot"]["lng"]
np.testing.assert_allclose(results, [[0.3492944218, 0.1101536819], [1.1375068091, 0.0]],
                           rtol=0, atol=1e-6)
for x, values in zip([[0.2842, 0.7158], [0.0, 1.0]], results):
    print(f"323.15 K, methanol/water x={x}, ln(gamma)={values.tolist()}")

# Use identical raw ORCA surfaces with atomic polarizabilities to compare
# the two full parameterizations at the native screen's experimental states.
polarized = surface_directory / "cpp_reference"
polarized_hashes = {
    "methanol": "1a6f743c05f9cddca6130df474fa0541301facda48199fd3687036baad12f15a",
    "water": "b1be4e5e04aa6ceffc4071e88e00133d6cc05753730b0cc16a238f3f5c51b60b",
}
root = Path(__file__).resolve().parents[2]
liquids = json.loads((root / "data/source-extracts/liquid-nrtl.provisional.json").read_text())
ancillaries = {c["id"]: c["vapor_pressure"] for c in liquids["pure_liquid"]}


def vapor_pressure(component, temperature):
    p = ancillaries[component]
    ratio = p["reducing_temperature_K"] / temperature
    theta = 1 - 1 / ratio
    return p["reducing_value"] * np.exp(ratio * sum(n * theta**k for n, k in zip(p["n"], p["t"])))


cases = [(323.15, 0.2842, 30620.0, 0.7029), (346.38, 0.501, 101300.0, 0.787)]
for parameters in [openCOSMORS24a(), openCOSMORS25a()]:
    model = COSMORS(par=parameters)
    for component, expected in polarized_hashes.items():
        path = polarized / f"{component}.orcacosmo"
        if surface_digest(path) != expected:
            raise SystemExit(f"Unexpected ORCA surface for {component}")
        model.add_molecule([str(path)])
    for temperature, methanol, _, _ in cases:
        model.add_job(np.array([methanol, 1 - methanol]), temperature, refst="pure_component")
    for (temperature, methanol, p_obs, y_obs), gamma in zip(cases, model.calculate()["tot"]["lng"]):
        x = np.array([methanol, 1 - methanol])
        psat = [vapor_pressure(component, temperature) for component in polarized_hashes]
        partial = x * np.exp(gamma) * psat
        pressure = partial.sum()
        y = partial[0] / pressure
        print(f"{parameters.name} at {temperature:.2f} K, p={pressure:.2f} Pa "
              f"({100 * (pressure / p_obs - 1):+.2f}%), y_meoh={y:.6f} "
              f"({100 * (y / y_obs - 1):+.2f}%)")
