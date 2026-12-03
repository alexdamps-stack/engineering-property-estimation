"""Transcribe the pinned component sources and selected rows of Sander 5.0.0."""

import argparse
import hashlib
import html
import json
import re
import urllib.request
import zipfile
from pathlib import Path

VERSION = "2026-12-02.1"
ARCHIVE_HASH = "d90b7264a55ebb2c42fcca4b3483d0cc5361caa177224685cc66f3f7d7fb9d1b"
PSRK = ("https://raw.githubusercontent.com/CalebBell/chemicals/v1.5.2/"
        "chemicals/Critical%20Properties/Appendix%20to%20PSRK%20Revision%204.tsv")
NASA = ("https://raw.githubusercontent.com/Cantera/cantera/"
        "4a8358eb80cfeb50474386b5f9ec0b3a83519889/data/nasa_gas.yaml")
SANDER = "https://www.henrys-law.org/henry_data/henry_5.0.0_sql.zip"
COMPONENTS = [
    ("argon", "7440-37-1", "Ar", "Ar", 39.948),
    ("nitric-oxide", "10102-43-9", "NO", "NO", 30.0061),
    ("nitrogen-dioxide", "10102-44-0", "NO2", "NO2", 46.0055),
    ("nitrous-oxide", "10024-97-2", "N2O", "N2O", 44.0128),
    ("sulfur-dioxide", "7446-09-5", "SO2", "SO2", 64.0638),
    ("sulfur-trioxide", "7446-11-9", "SO3", "SO3", 80.0632),
    ("hydrogen-fluoride", "7664-39-3", "HF", "HF", 20.00634),
    ("hydrogen-chloride", "7647-01-0", "HCl", "HCL", 36.46094),
    ("hydrogen-bromide", "10035-10-6", "HBr", "HBr", 80.912),
    ("hydrogen-iodide", "10034-85-2", "HI", "HI", 127.9124),
]
# Source species, reference key, selected freshwater row if a reference lists
# several, and whether the correlation is used for molecular phase equilibrium.
HENRY = [
    ("nitrogen", "nitrogen", "2105", 0, True),
    ("oxygen", "oxygen", "2105", 0, True),
    ("carbon-dioxide", "carbon dioxide", "2105", 0, True),
    ("carbon-monoxide", "carbon monoxide", "2105", 0, True),
    ("argon", "argon", "2105", 0, True),
    ("hydrogen", "hydrogen", "2105", 0, True),
    ("methane", "methane", "2105", 0, True),
    ("nitric-oxide", "nitrogen monoxide", "1138", 0, True),
    ("nitrogen-dioxide", "nitrogen dioxide", "1502", 0, True),
    ("nitrous-oxide", "dinitrogen monoxide", "2832", 0, True),
    ("sulfur-dioxide", "sulfur dioxide", "3500", 0, True),
    ("hydrogen-chloride", "hydrogen chloride", "167", 0, False),
    ("hydrogen-fluoride", "hydrogen fluoride", "1914", 0, False),
]
UNAVAILABLE = {
    "sulfur-trioxide": "Sander reports an irreversible hydrolysis estimate and a QSPR prediction (note 99 and 20).",
    "hydrogen-bromide": "Sander tabulates strong-acid composite equilibria and uncertain or estimated molecular values (notes 146–150).",
    "hydrogen-iodide": "Sander tabulates strong-acid composite equilibria and estimated molecular values (notes 159–160).",
}


def fetch(url):
    with urllib.request.urlopen(url, timeout=30) as response:
        return response.read()


def source(url, raw):
    return {"url": url, "sha256": hashlib.sha256(raw).hexdigest()}


def component_rows(psrk, nasa):
    critical = {row[0]: row for row in (line.split("\t") for line in psrk.splitlines())}
    for identifier, cas, formula, species, mass in COMPONENTS:
        _, name, tc, pc, _, omega = critical[cas]
        block = re.search(rf"(?ms)^- name: {species}\n.*?(?=^- name: |\Z)", nasa)[0]
        assert "model: NASA7" in block
        bounds = json.loads(re.search(r"temperature-ranges: (\[[^\]]+\])", block)[1])
        coefficients = [json.loads(row) for row in re.findall(r"(?s)    - (\[[^\]]+\])", block)]
        if len(bounds) == 2:
            bounds.insert(1, bounds[-1])
            coefficients *= 2
        assert len(bounds) == 3 and len(coefficients) == 2
        yield {
            "id": identifier, "cas": cas, "formula": formula, "source_name": name,
            "constants": {
                "critical_temperature_K": float(tc), "critical_pressure_Pa": float(pc),
                "acentric_factor": float(omega), "molar_mass_kg_per_mol": mass / 1000,
                "molar_mass_source": f"https://webbook.nist.gov/cgi/cbook.cgi?ID=C{cas.replace('-', '')}",
            },
            "ideal_gas": {"species": species, "temperature_breaks_K": bounds,
                          "coefficients": coefficients},
        }


def henry_rows(dump):
    species_cas = dict(re.findall(
        r"INSERT INTO species \(iupac, formula, trivial, casrn, inchikey, subcat_id\) VALUES "
        r"\(\s*'([^']*)',\s*'[^']*',\s*'[^']*',\s*'([^']*)',", dump,
    ))
    component_cas = {identifier: cas for identifier, cas, *_ in COMPONENTS}
    component_cas.update({
        "nitrogen": "7727-37-9", "oxygen": "7782-44-7", "carbon-dioxide": "124-38-9",
        "carbon-monoxide": "630-08-0", "hydrogen": "1333-74-0", "methane": "74-82-8",
    })
    refs = dict(re.findall(
        r"INSERT INTO literature \(bibtexkey, quotation, bibliography\) VALUES \(\s*'([^']*)',\s*'([^']*)',",
        dump,
    ))
    rows = re.findall(
        r"INSERT INTO henry\(Hominus, mindHR, htype, species_id, literature_id\) VALUES "
        r"\(\s*'([^']*)',\s*'([^']*)',\s*'([^']*)',\s*\(SELECT id from species WHERE iupac='([^']*)'\),"
        r"\s*\(SELECT id from literature WHERE bibtexkey='([^']*)'\)\);", dump,
    )
    for identifier, name, key, index, flash in HENRY:
        cas = species_cas[name]
        if cas != component_cas[identifier]:
            raise ValueError(f"Sander CAS mismatch for {identifier}: {cas}")
        raw, slope, kind = [(h, s, t) for h, s, t, n, k in rows if n == name and k == key][index]
        value = html.unescape(raw).replace("×10<sup>", "e").replace("−", "-").replace("</sup>", "")
        yield {"id": identifier, "cas": cas, "hcp0": float(value), "slope_K": float(slope) if slope else None,
               "reference": html.unescape(refs[key]).replace("\u00a0", " "), "reference_key": key,
               "type": kind, "phase_equilibrium": flash}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sander-archive", required=True, type=Path)
    parser.add_argument("--output-directory", required=True, type=Path)
    args = parser.parse_args()
    psrk, nasa = fetch(PSRK), fetch(NASA)
    archive = args.sander_archive.read_bytes()
    if hashlib.sha256(archive).hexdigest() != ARCHIVE_HASH:
        raise SystemExit("Sander archive does not match public 5.0.0 checksum")
    with zipfile.ZipFile(args.sander_archive) as release:
        dump = release.read("henry-5.0.0.sql").decode()
    extracts = {
        "components-flue-gas.provisional.json": {
            "schema": "a2-source-extract-provisional-v1", "version": VERSION,
            "sources": [source(PSRK, psrk), source(NASA, nasa)],
            "components": list(component_rows(psrk.decode(), nasa.decode())),
        },
        "aqueous-henry-flue-gas-v1.json": {
            "version": VERSION, "citation": "https://doi.org/10.5194/acp-23-10901-2023",
            "source": source(SANDER, archive), "solvent": "water",
            "reference_temperature_K": 298.15, "hcp_units": "mol/(m^3 Pa)",
            "records": list(henry_rows(dump)), "unavailable": UNAVAILABLE,
        },
    }
    for filename, extract in extracts.items():
        (args.output_directory / filename).write_text(
            json.dumps(extract, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )


if __name__ == "__main__":
    main()
