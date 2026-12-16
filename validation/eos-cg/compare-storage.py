#!/usr/bin/env python3
"""Screen a molecular CO₂/fresh-water model at published storage conditions."""

import argparse
import hashlib
import json
import platform
import runpy
from decimal import Decimal as D, localcontext
from functools import cache
from importlib import import_module
from pathlib import Path

roots = import_module("generate-co2-water-roots")
knockout = import_module("generate-knockout-reference")
HERE = Path(__file__).resolve().parent
NEUTRAL = HERE.parent / "electrolytes/generate-neutral-co2-standard-reference.py"
OBSERVATIONS = HERE / "storage-observations-v1.json"
RESULTS = HERE / "storage-screen-v1.json"
R = roots.R
MPA = D(10)**6
REF_P = D(100000)
MAX_WATER = D("0.06")


def verify_archive(path, koschel):
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != koschel["thermoml_sha256"]:
        raise ValueError("Koschel ThermoML archive SHA-256 differs from the extract")
    series = {entry["nPureOrMixtureDataNumber"]: entry["NumValues"]
              for entry in json.loads(raw, parse_float=D)["PureOrMixtureData"]}
    for kind, number, factor in [("saturation", 1, 1), ("calorimetry", 2, 1000)]:
        for index, t, p, *values in koschel[kind]:
            item = series[number][index - 1]
            variables = [v["nVarValue"] for v in item["VariableValue"]]
            prop, = item["PropertyValue"]
            actual = variables + [
                factor * prop["nPropValue"],
                factor * prop["CombinedUncertainty"]["nCombExpandUncertValue"],
            ]
            if actual != [t, p * 1000, *values]:
                raise ValueError(f"{kind} extract differs at archive row {index}")


class StorageScreen:
    def __init__(self):
        parameters = roots.load_inputs()
        self.model = roots.BinaryPotential(parameters)
        self.scout = roots.BinaryPotential(roots.cast_numbers(parameters))
        self.if97 = knockout.load(knockout.IF97)
        self.co2 = knockout.load(knockout.HENRY)
        neutral = runpy.run_path(str(NEUTRAL))
        self.saturation = neutral["saturation"]
        self.volume = neutral["volume"]

    def rich_state(self, t, p, y, intervals=192, step=roots.STEP):
        crossings, turns = roots.scan(self.scout, t, p, y, intervals)
        if len(turns) % 2:
            raise ValueError(f"unresolved spinodals at {t}, {p}, {y}")
        alpha = self.model.isotherm(t, y)
        states = []
        for lo, hi in crossings:
            if turns and turns[0][0] <= hi and lo <= turns[-1][1]:
                if lo <= turns[0][1] or hi >= turns[-1][0]:
                    raise ValueError(f"pressure root overlaps a spinodal bracket at {t}, {p}, {y}")
                continue
            rho = roots.bracketed_root(
                lambda d: roots.isotherm_observables(alpha, t, d, step)[0] - p,
                lo, hi, D("1e-16"),
            )
            state = roots.state(self.model, t, p, rho, y, step)
            if state["dp_drho_pa_m3_mol"] <= 0:
                raise ValueError("selected pressure crossing has nonpositive stiffness")
            states.append(state)
        states.sort(key=lambda state: state["gibbs_j_mol"])
        if not states or (len(states) > 1 and
                          states[1]["gibbs_j_mol"] - states[0]["gibbs_j_mol"] <= D("4e-5")):
            raise ValueError(f"unresolved exterior roots at {t}, {p}, {y}")
        return states[0], len(states)

    @cache
    def standards(self, t, p):
        water_psat = knockout.water_pressure(self.if97, t)
        vapor = knockout.gas(self.model, t, water_psat, D(1))
        delta_g = knockout.water_gibbs(self.if97, t, p) - knockout.water_gibbs(self.if97, t, water_psat)
        water_f = water_psat * (vapor["ln_phi"][1] + delta_g / (R*t)).exp()
        carbon_psat, henry = self.saturation(t, self.co2["henry"])
        volume = self.co2["volume"]["coefficients"]
        # Integral of the affine volume (cm³/mol) over pressure in MPa.
        integral = (self.volume(t, carbon_psat, volume) + self.volume(t, p, volume)) * (p-carbon_psat)/(2*MPA)
        carbon_f = henry * (integral/(R*t)).exp()
        carbon_g = R*t*(self.model.ideal(t, REF_P/(R*t), D(0)) + 1 + (carbon_f/REF_P).ln())
        return (carbon_f, water_f), (carbon_g, vapor["gibbs_j_mol"] + delta_g)

    @cache
    def tie_line(self, t, p):
        f0, _ = self.standards(t, p)

        def trial(y):
            rich, _ = self.rich_state(t, p, y)
            phi_c, phi_w = rich["ln_phi"]
            return (1-y)*p*phi_c.exp()/f0[0], y*p*phi_w.exp()/f0[1]

        # The ideal liquid has x_i = f_i^rich / f_i^standard at coexistence.
        y = roots.bracketed_root(lambda y: sum(trial(y))-1, D("0.0001"), MAX_WATER, D("1e-19"))
        x, _ = trial(y)
        rich, count = self.rich_state(t, p, y, 768, roots.STEP/2)
        lambda_c, lambda_w = rich["ln_phi"]
        residual = max(
            abs(((1-y)*p/(x*f0[0])).ln() + lambda_c),
            abs((y*p/((1-x)*f0[1])).ln() + lambda_w),
        )
        if residual > D("1e-10"):
            raise ValueError(f"tie line did not survive root and derivative refinement: {residual}")
        return x, y, rich, count, residual

    def phase_comparison(self, t, p):
        x, y, rich, count, residual = self.tie_line(t, p)
        return {
            "temperature_k": t, "pressure_mpa": p / MPA, "modeled_aq_co2": x,
            "modeled_rich_water": y, "rich_root": rich,
            "rich_exterior_root_count": count, "max_ln_fugacity_residual": residual,
            "aqueous_co2_mol_per_kg_water": x / (1-x) / knockout.MW,
        }

    def measured_pair_residuals(self, t, p, aq_co2, rich_co2):
        rich, _ = self.rich_state(t, p, 1-rich_co2, 768)
        f0, _ = self.standards(t, p)
        return [
            (y * p / (x * standard)).ln() + ln_phi
            for x, y, standard, ln_phi in zip(
                (aq_co2, 1-aq_co2), (rich_co2, 1-rich_co2), f0, rich["ln_phi"], strict=True
            )
        ]

    @cache
    def liquid_enthalpies(self, t, p):
        _, g = self.standards(t, p)
        dt = D("0.001")
        standards = [self.standards(t + k*dt, p)[1] for k in (-2, -1, 1, 2)]
        return tuple(gi - t*(low2 - 8*low1 + 8*high1 - high2)/(12*dt)
                     for gi, (low2, low1, high1, high2) in zip(g, zip(*standards), strict=True))

    def mixing_heat(self, t, p, z):
        x, y, rich, _, _ = self.tie_line(t, p)
        if not 0 < z < 1-y:
            raise ValueError(f"calorimetry feed is outside the water-fed comparison at {t}, {p}, {z}")
        co2_l, water_l = self.liquid_enthalpies(t, p)
        co2_feed = self.rich_state(t, p, D(0), 768)[0]["enthalpy_j_mol"]
        beta = max(D(0), (z-x)/(1-y-x))
        liquid_co2 = x if beta else z
        h_liquid = liquid_co2*co2_l + (1-liquid_co2)*water_l
        h_rich = rich["enthalpy_j_mol"]
        heat = (1-beta)*h_liquid + beta*h_rich - z*co2_feed - (1-z)*water_l
        component_error = max(
            abs((1-beta)*liquid_co2 + beta*(1-y) - z),
            abs((1-beta)*(1-liquid_co2) + beta*y - (1-z)),
        )
        heat_by_transfer = ((1-beta)*liquid_co2*(co2_l-co2_feed)
                            + beta*(h_rich-(1-y)*co2_feed-y*water_l))
        energy_error = abs(heat - heat_by_transfer)
        if component_error > D("1e-40") or energy_error > D("1e-40"):
            raise ValueError("mixing heat failed the species or energy identity")
        return {
            "rich_phase_fraction": beta, "modeled_mixing_j_mol_feed": heat,
            "component_residual": component_error, "energy_identity_residual_j_mol_feed": energy_error,
        }


def result(observations):
    screen = StorageScreen()
    hou, independent, koschel = [], [], []
    for t, p, x, ux, yc, uy in observations["hou"]["rows"]:
        hou.append(dict(screen.phase_comparison(t, p*MPA), observed_aq_co2=x, aq_co2_u=ux,
                        observed_rich_water=1-yc, rich_water_u=uy,
                        observed_pair_ln_rich_over_aq_fugacity=screen.measured_pair_residuals(t, p*MPA, x, yc)))
    for phase, t, p, co2, u in observations["sanchez_vicente_trusler"]["rows"]:
        independent.append(dict(screen.phase_comparison(t, p*MPA), observed_phase=phase,
                                observed_mole_fraction=co2 if phase == "aqueous" else 1-co2, u=u))
    for index, t, p, x, u in observations["koschel"]["saturation"]:
        koschel.append(dict(screen.phase_comparison(t, p*MPA), row=index, inferred_aq_co2=x, u95=u))
    heats = [
        dict(screen.mixing_heat(t, p*MPA, z), row=index, temperature_k=t, pressure_mpa=p,
             feed_co2=z, observed_mixing_j_mol_feed=h, u95_j_mol_feed=u)
        for index, t, p, z, h, u in observations["koschel"]["calorimetry"]
    ]
    inputs = (Path(__file__), OBSERVATIONS, NEUTRAL, Path(roots.__file__), Path(knockout.__file__),
              roots.INPUT, knockout.IF97, knockout.HENRY)
    return {
        "schema": "fresh-water-ccs-storage-screen-v1", "python": platform.python_version(),
        "inputs_sha256": {p.relative_to(roots.ROOT).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
                          for p in inputs},
        "hou_tie_lines": hou, "sanchez_vicente_trusler_phase_samples": independent,
        "koschel_calorimetric_saturation": koschel, "koschel_mixing_heats": heats,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--output", type=Path)
    parser.add_argument("--thermoml", type=Path, help="optionally verify the Koschel source extract")
    args = parser.parse_args()
    observations = knockout.load(OBSERVATIONS)
    if args.thermoml:
        verify_archive(args.thermoml, observations["koschel"])
    with localcontext() as ctx:
        ctx.prec = 60
        report = result(observations)
    payload = (json.dumps(report, indent=2, default=roots.json_number) + "\n").encode()
    if args.check:
        if RESULTS.read_bytes() != payload:
            raise SystemExit("storage screen differs from the frozen report")
        print("Storage screen reproduced, including both phases and finite-feed heats")
    else:
        with args.output.open("xb") as file:
            file.write(payload)


if __name__ == "__main__":
    main()
