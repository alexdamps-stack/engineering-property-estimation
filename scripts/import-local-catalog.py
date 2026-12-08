#!/usr/bin/env python3
"""Prepare the simulator's private catalog from the two Aspen SQLite exports."""

import argparse
from collections import defaultdict
from contextlib import closing
import hashlib
import json
import math
import os
from pathlib import Path
import re
import sqlite3
import tempfile

import yaml


ROOT = Path(__file__).resolve().parents[1]
NASA_SHA256 = "4de6199d65d2d3db782e30573720c723130953707336add59713b02d8667e4db"
# Reviewed identities. NASA7 names identify isomers separately even when their
# elemental formulas agree. Constants are looked up independently by CAS.
NASA_SPECIES = [
    ("76-14-2", "C2CL2F4", "r114"),
    ("74-86-2", "C2H2,acetylene", "acetylene"),
    ("75-07-0", "CH3CHO,ethanal", "acetaldehyde"),
    ("64-19-7", "CH3COOH", "acetic-acid"),
    ("67-64-1", "C3H6O", "acetone"),
    ("75-05-8", "CH3CN", "acetonitrile"),
    ("7664-41-7", "NH3", "ammonia"),
    ("7440-37-1", "Ar", "argon"),
    ("71-43-2", "C6H6", "benzene"),
    ("106-99-0", "C4H6,butadiene", "1-3-butadiene"),
    ("106-97-8", "C4H10,n-butane", "n-butane"),
    ("106-98-9", "C4H8,1-butene", "1-butene"),
    ("590-18-1", "C4H8,cis2-buten", "cis-2-butene"),
    ("624-64-6", "C4H8,tr2-butene", "trans-2-butene"),
    ("7782-50-5", "CL2", "chlorine"),
    ("110-82-7", "C6H12,cyclo-", "cyclohexane"),
    ("287-92-3", "C5H10,cyclo-", "cyclopentane"),
    ("74-87-3", "CH3CL", "chloromethane"),
    ("115-10-6", "CH3OCH3", "dimethyl-ether"),
    ("64-17-5", "C2H5OH", "ethanol"),
    ("100-41-4", "C8H10,ethylbenz", "ethylbenzene"),
    ("74-85-1", "C2H4", "ethylene"),
    ("75-21-8", "C2H4O,ethylen", "ethylene-oxide"),
    ("50-00-0", "HCHO,formaldehy", "formaldehyde"),
    ("142-82-5", "C7H16,n-heptane", "n-heptane"),
    ("7440-59-7", "He", "helium"),
    ("75-28-5", "C4H10,isobutane", "isobutane"),
    ("115-11-7", "C4H8,isobutene", "isobutene"),
    ("540-84-1", "C8H18,isooctane", "isooctane"),
    ("10024-97-2", "N2O", "nitrous-oxide"),
    ("111-65-9", "C8H18,n-octane", "n-octane"),
    ("108-95-2", "C6H5OH,phenol", "phenol"),
    ("71-23-8", "C3H8O,1propanol", "1-propanol"),
    ("67-63-0", "C3H8O,2propanol", "2-propanol"),
    ("115-07-1", "C3H6,propylene", "propylene"),
    ("100-42-5", "C8H8,styrene", "styrene"),
    ("108-88-3", "C7H8", "toluene"),
]


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_only(path):
    return sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)


def formula_atoms(formula):
    pieces = re.findall(r"([A-Z][a-z]?)([0-9]*)", formula or "")
    if not pieces or "".join(element + count for element, count in pieces) != formula:
        return {}
    atoms = defaultdict(int)
    for element, count in pieces:
        atoms[element] += int(count or "1")
    return dict(atoms)


def components_from(db, nasa_path, builtins):
    if digest(nasa_path) != NASA_SHA256:
        raise ValueError("NASA7 source differs from the simulator's pinned Cantera revision")
    nasa = {s["name"]: s for s in yaml.safe_load(nasa_path.read_text(encoding="utf-8"))["species"]}
    records = []
    for cas, species, slug in NASA_SPECIES:
        if cas in builtins or species not in nasa:
            continue
        rows = list(db.execute("""
            SELECT c.id, c.formula, c.source_key, c.full_name
            FROM component c JOIN source s ON s.id=c.source_id
            WHERE s.name='purecmp1.dat' AND c.cas=? AND c.full_name NOT LIKE 'Refrig-%'
        """, (cas,)))
        # Duplicate CAS records and ambiguous source values need review.
        if len(rows) != 1:
            continue
        key, formula, source_key, source_name = rows[0]
        thermo = nasa[species]["thermo"]
        if thermo["model"] != "NASA7" or formula_atoms(formula) != nasa[species]["composition"]:
            continue
        breaks, coefficients = thermo["temperature-ranges"], thermo["data"]
        if len(breaks) == 2 and len(coefficients) == 1:
            breaks = [breaks[0], 1000.0, breaks[1]]
            coefficients = coefficients * 2
        if breaks[0] > 200.0 or breaks[-1] < 600.0:
            continue
        rows = list(db.execute("""
            SELECT property_code, unit, value FROM property_value
            WHERE component_id=? AND is_missing=0 AND value IS NOT NULL
            AND property_code IN ('TC', 'PC', 'ACEN', 'MW')
        """, (key,)))
        values = {(code, unit): value for code, unit, value in rows}
        units = [("TC", "K"), ("PC", "kPa"), ("ACEN", "1"), ("MW", "kg/kmol")]
        if len(rows) != 4 or set(values) != set(units):
            continue
        tc, pc, omega, mw = (values[unit] for unit in units)
        if min(tc, pc, mw) <= 0 or not all(math.isfinite(v) for v in (tc, pc, omega, mw)):
            continue
        records.append({
            "id": f"aspen:{slug}", "cas": cas, "formula": formula, "source_name": source_name,
            "source": f"purecmp1.dat record {source_key}; Cantera NASA7 {species}",
            "constants": {"critical_temperature_K": tc, "critical_pressure_Pa": pc * 1000,
                          "acentric_factor": omega, "molar_mass_kg_per_mol": mw / 1000},
            "ideal_gas": {"temperature_breaks_K": breaks, "coefficients": coefficients},
        })
    return records


def token(name):
    return re.sub(r"[^A-Z0-9]", "", (name or "").upper())


def reactions_from(db, component_db, components):
    id_by_cas = {c["cas"]: c["id"] for c in components}
    atoms = {c["id"]: formula_atoms(c["formula"]) for c in components}
    cas_by_name = defaultdict(set)
    for cas, name in component_db.execute("""
        SELECT cas, full_name FROM aped_compound WHERE bank='APV90' AND cas IS NOT NULL
        UNION SELECT cas, full_name FROM identity_index
        WHERE source_file='purecmp1.dat' AND cas IS NOT NULL
    """):
        if token(name):
            cas_by_name[token(name)].add(cas)
    case_ids = defaultdict(set)
    for file, key, cas, name in component_db.execute("""
        SELECT source_file,source_key,cas,full_name FROM identity_index
        WHERE source_file LIKE '%.bkp' OR source_file LIKE '%.aprbkp'
    """):
        candidates = {cas} if cas else cas_by_name.get(token(name), set())
        case_ids[file, key].update(candidates)

    reactions = []
    seen = set()

    def add(name, source, terms):
        coeffs, balance = defaultdict(float), defaultdict(float)
        for cas, raw in terms:
            coefficient = float(raw.replace("D", "E").replace("d", "e")) if isinstance(raw, str) else raw
            if not math.isfinite(coefficient):
                return
            if coefficient == 0:
                continue
            component = id_by_cas.get(cas)
            if component is None:
                return
            coeffs[component] += coefficient
        coeffs = {key: value for key, value in coeffs.items() if value}
        if not any(v < 0 for v in coeffs.values()) or not any(v > 0 for v in coeffs.values()):
            return
        for component, coefficient in coeffs.items():
            for element, count in atoms[component].items():
                balance[element] += coefficient * count
        if any(abs(value) > 1e-8 for value in balance.values()):
            return
        signature = tuple(sorted(coeffs.items()))
        if signature not in seen:
            seen.add(signature)
            reactions.append({"name": name, "source": source, "coefficients": list(coeffs.items())})

    bank = defaultdict(list)
    for rid, name, cas, coefficient in db.execute("""
        SELECT reaction_id,name,cas_raw,coefficient FROM aped_reaction_terms
        WHERE type='STOIC' ORDER BY reaction_id, component_id
    """):
        bank[rid, name].append((cas, coefficient))
    for (rid, name), terms in bank.items():
        add(name or f"APED {rid}", f"APED V9 reaction {rid}; stoichiometry", terms)

    cases = defaultdict(list)
    for sid, file, label, key, species, coefficient, phase in db.execute("""
        SELECT section_id,source_file,local_id,reaction_key,species_id,coefficient,phase_or_substream
        FROM reaction_terms WHERE term_kind='stoichiometry' AND
        ((kind='BLOCK' AND format_label IN ('REQUIL','RSTOIC','RCSTR','RPLUG','RBATCH')) OR
         (kind='REACTIONS' AND format_label IN ('POWERLAW','LHHW','GENERAL')))
        ORDER BY section_id,reaction_key,ordinal
    """):
        candidates = case_ids[file, species]
        cas = next(iter(candidates)) if len(candidates) == 1 and phase in (None, "MIXED") else None
        cases[sid, file, label, key].append((cas, coefficient))
    for (sid, file, label, key), terms in cases.items():
        add(f"{label} · {key}", f"{file}, section {sid}, reaction {key}; stoichiometry", terms)
    return sorted(reactions, key=lambda row: (row["name"].lower(), row["source"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("components", type=Path)
    parser.add_argument("reactions", type=Path)
    parser.add_argument("nasa7", type=Path, help="pinned Cantera nasa_gas.yaml")
    parser.add_argument("output", type=Path, help="destination local-catalog.json")
    args = parser.parse_args()
    builtins = [
        row
        for path in sorted((ROOT / "data/source-extracts").glob("components*.provisional.json"))
        for row in json.loads(path.read_text(encoding="utf-8-sig"))["components"]
    ]
    with closing(read_only(args.components)) as component_db, closing(read_only(args.reactions)) as reaction_db:
        components = components_from(component_db, args.nasa7, {c["cas"] for c in builtins})
        reactions = reactions_from(reaction_db, component_db, builtins + components)
    # The normalized STOIC and case term rows used above supply stoichiometry.
    # Other Aspen parameters need a verified equation, basis and units before
    # they can populate the optional v2 kinetics and equilibrium records.
    result = {
        "schema": "local-aspen-catalog-v2", "components": components, "reactions": reactions,
        "sources": {"components_sha256": digest(args.components), "reactions_sha256": digest(args.reactions),
                    "cantera_nasa7_sha256": NASA_SHA256},
    }
    result["version"] = hashlib.sha256(json.dumps(result, sort_keys=True).encode()).hexdigest()[:16]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=args.output.parent, encoding="utf-8", delete=False) as archive:
        staged = Path(archive.name)
    try:
        staged.write_text(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf-8")
        os.replace(staged, args.output)
    finally:
        staged.unlink(missing_ok=True)
    print(f"Imported {len(components)} components and {len(reactions)} reactions to {args.output}")


if __name__ == "__main__":
    main()
