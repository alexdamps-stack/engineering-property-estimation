"""Reproduce the portable molecular data for the reacting terminal examples."""

import argparse
import csv
import hashlib
import io
import json
import math
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

VERSION = "2026-12-07.1"
R = 8.31446261815324
T0 = 298.15
DWSIM = "https://raw.githubusercontent.com/DanWBR/dwsim/1abf72d1b6b41d3e9a8cc770d3cc4e8fc76e5766"
CHEMICALS = "https://raw.githubusercontent.com/CalebBell/chemicals/7fca9acf7708e2a646bc04d2b6f6996d0325e77d/chemicals"
SOURCES = {
    "chemsep": (
        f"{DWSIM}/DWSIM.Thermodynamics/Assets/Databases/chemsep1.xml",
        "31e72c40b2b3b084161314c3262e227fcdd773c0bf2070bacbae9c5da203533f",
        "ChemSep v8.3 via DWSIM, Artistic-2.0 (ChemSep-LICENSE.txt)",
    ),
    "psrk": (
        f"{CHEMICALS}/Critical%20Properties/Appendix%20to%20PSRK%20Revision%204.tsv",
        "8193e7c2279326784e0acb9454d79173961f1d69c09ee5291f7742e774058db7",
        "PSRK Revision 4 appendix via chemicals 1.5.2 (chemicals-LICENSE.txt)",
    ),
    "poling": (
        f"{CHEMICALS}/Heat%20Capacity/PolingDatabank.tsv",
        "9c707a81eb8896afc32cae53222b5596dabf98f318f6f26d97193016fe8f436b",
        "Poling et al., The Properties of Gases and Liquids, 5th ed., via chemicals 1.5.2 (chemicals-LICENSE.txt)",
    ),
    "yaws": (
        f"{CHEMICALS}/Reactions/Yaws%20Hf%20S0%20(g).tsv",
        "712cf834fc9676eacb00c7079510369ecbbf9cd39258b1fade0014ba3b89b2d7",
        "Yaws, Thermophysical Properties of Chemicals and Hydrocarbons, 2nd ed., via chemicals 1.5.2 (chemicals-LICENSE.txt)",
    ),
}
MOLECULAR_WEIGHT_SOURCE = "https://webbook.nist.gov/cgi/cbook.cgi?ID=C112414"
COMPONENTS = [
    ("ammonia", "7664-41-7", "NH3", "Ammonia"),
    ("methylcyclohexane", "108-87-2", "C7H14", "Methylcyclohexane"),
    ("toluene", "108-88-3", "C7H8", "Toluene"),
    ("1-dodecene", "112-41-4", "C12H24", "1-Dodecene"),
    ("n-dodecane", "112-40-3", "C12H26", "N-dodecane"),
]


def fetch(url, digest):
    with urllib.request.urlopen(url, timeout=60) as response:
        raw = response.read()
    if hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError(f"source hash mismatch for {url}")
    return raw


def tsv(raw):
    return {row["CAS"]: row for row in csv.DictReader(io.StringIO(raw.decode()), delimiter="\t")}


def xml_value(compound, tag, units):
    node = compound.find(tag)
    if node is None or node.get("units") != units:
        raise ValueError(f"unexpected ChemSep field {tag}")
    return float(node.get("value"))


def cubic_constants(cas, name, chemsep, psrk):
    if cas == "112-41-4":
        row = psrk[cas]
        if row["Chemical"] != name:
            raise ValueError(f"unexpected PSRK identity for {cas}")
        return {
            "source": "psrk",
            "critical_temperature_K": float(row["Tc"]),
            "critical_pressure_Pa": float(row["Pc"]),
            "acentric_factor": float(row["omega"]),
            "molar_mass_kg_per_mol": 0.168319,
            "molar_mass_source": MOLECULAR_WEIGHT_SOURCE,
        }
    compound = chemsep[cas]
    if compound.find("CompoundID").get("value") != name:
        raise ValueError(f"unexpected ChemSep identity for {cas}")
    return {
        "source": "chemsep",
        "chemsep_library_index": int(compound.find("LibraryIndex").get("value")),
        "critical_temperature_K": xml_value(compound, "CriticalTemperature", "K"),
        "critical_pressure_Pa": xml_value(compound, "CriticalPressure", "Pa"),
        "acentric_factor": xml_value(compound, "AcentricityFactor", "_"),
        "molar_mass_kg_per_mol": xml_value(compound, "MolecularWeight", "kg/kmol") / 1000,
    }


def ideal_gas(cas, name, poling, yaws):
    cp, formation = poling[cas], yaws[cas]
    if cp["Chemical"].strip().lower() != name.lower().removeprefix("n-") or (
        formation["name"].lower() != name.lower().removeprefix("n-")
    ):
        raise ValueError(f"unexpected Poling or Yaws identity for {cas}")
    t_min, t_max = float(cp["Tmin"]), float(cp["Tmax"])
    if not (t_min <= 200.0 and t_max >= 1000.0):
        raise ValueError(f"Poling range cannot support the terminal extract for {cas}")
    a = [float(cp[f"a{i}"]) for i in range(5)]
    hf, s0 = float(formation["Hfg"]), float(formation["S0g"])
    h = sum(coefficient * T0 ** i / i for i, coefficient in enumerate(a, start=1))
    s = a[0] * math.log(T0) + sum(a[i] * T0 ** i / i for i in range(1, 5))
    nasa = a + [hf / R - h, s0 / R - s]
    return {
        "source": "poling",
        "species": name,
        "correlation": "NASA7",
        "temperature_breaks_K": [200.0, 1000.0, 1000.0],
        "coefficients": [nasa, nasa],
        "source_correlation": {
            "name": "Poling polynomial cp/R",
            "temperature_range_K": [t_min, t_max],
            "coefficients": a,
        },
        "formation": {
            "source": "yaws",
            "temperature_K": T0,
            "pressure_Pa": 100000.0,
            "enthalpy_J_per_mol": hf,
            "absolute_entropy_J_per_mol_K": s0,
        },
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-directory", type=Path, required=True)
    out = parser.parse_args().output_directory
    raw = {key: fetch(url, digest) for key, (url, digest, _) in SOURCES.items()}
    chemsep = {
        row.find("CAS").get("value"): row
        for row in ET.fromstring(raw["chemsep"])
        if row.find("CAS") is not None
    }
    psrk, poling, yaws = (tsv(raw[key]) for key in ("psrk", "poling", "yaws"))
    result = {
        "schema": "a2-source-extract-provisional-v1",
        "version": VERSION,
        "status": "Molecular data for cubic screening. No mixture or experimental qualification.",
        "sources": [
            {"id": key, "url": url, "sha256": digest, "notice": notice}
            for key, (url, digest, notice) in SOURCES.items()
        ],
        "components": [
            {
                "id": identifier,
                "cas": cas,
                "formula": formula,
                "source_name": name,
                "constants": cubic_constants(cas, name, chemsep, psrk),
                "ideal_gas": ideal_gas(cas, name, poling, yaws),
            }
            for identifier, cas, formula, name in COMPONENTS
        ],
    }
    out.mkdir(parents=True, exist_ok=True)
    (out / "components-terminal.provisional.json").write_text(
        json.dumps(result, indent=2, allow_nan=False) + "\n", encoding="utf-8", newline="\n"
    )


if __name__ == "__main__":
    main()
