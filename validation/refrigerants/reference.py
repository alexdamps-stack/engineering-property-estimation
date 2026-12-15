"""Print independent HEOS references. Run with CoolProp 8.1.0."""
import hashlib
import json
from pathlib import Path

import CoolProp
from CoolProp.CoolProp import PropsSI

assert CoolProp.__version__ == "8.1.0"
results = {
    "source": "CoolProp 8.1.0 HEOS",
    "generator_and_inputs_sha256": hashlib.sha256(Path(__file__).read_text().encode()).hexdigest(),
    "fluid_sha256": {},
    "saturation": [],
    "single_phase": [],
    "cycles": [],
}
for component, fluid, temps, low, high in [
    ("carbon-dioxide", "CarbonDioxide", [220, 223.15, 243.15, 273.15, 298.15, 303.15], 2e6, 9e6),
    ("ammonia", "Ammonia", [220, 233.15, 263.15, 298.15, 326.15, 363.15], 290000, 1550000),
]:
    record = CoolProp.CoolProp.get_fluid_param_string(fluid, "JSON")
    results["fluid_sha256"][fluid] = hashlib.sha256(record.encode()).hexdigest()
    for t in temps:
        def sat(prop, q):
            return PropsSI(prop, "T", t, "Q", q, fluid)

        results["saturation"].append(dict(
            component=component, temperature_k=t, pressure_pa=sat("P", 0),
            density_kg_m3=[sat("D", q) for q in (0, 1)],
            cp_j_mol_k=[sat("Cpmolar", q) for q in (0, 1)],
            latent_j_mol=sat("Hmolar", 1) - sat("Hmolar", 0),
        ))

    states = {
        "carbon-dioxide": [(230, 2e6), (280, 2e6), (308.15, 7.6e6), (308.15, 9e6), (480, 14e6)],
        "ammonia": [(233.15, 1e6), (298.15, 1.55e6), (268.15, 290000), (425, 1.55e6), (480, 5e6)],
    }
    for t, p in states[component]:
        def point(prop):
            return PropsSI(prop, "T", t, "P", p, fluid)

        results["single_phase"].append(dict(
            component=component, temperature_k=t, pressure_pa=p,
            density_kg_m3=point("D"), enthalpy_j_mol=point("Hmolar"),
            entropy_j_mol_k=point("Smolar"), cp_j_mol_k=point("Cpmolar"),
            cv_j_mol_k=point("Cvmolar"), speed_m_s=point("A"),
        ))

    # One kg/s, 5 K suction superheat, 75% isentropic efficiency.
    suction = PropsSI("T", "P", low, "Q", 1, fluid) + 5.0
    h1 = PropsSI("H", "P", low, "T", suction, fluid)
    s1 = PropsSI("S", "P", low, "T", suction, fluid)
    work = (PropsSI("H", "P", high, "S", s1, fluid) - h1) / 0.75
    h3 = PropsSI("H", "P", high, "T", 308.15, fluid)
    results["cycles"].append(dict(
        component=component, suction_k=suction, low_pa=low, high_pa=high,
        discharge_k=PropsSI("T", "P", high, "H", h1 + work, fluid),
        valve_quality=PropsSI("Q", "P", low, "H", h3, fluid),
        power_w=work, cooling_w=h1 - h3, cop=(h1 - h3) / work,
    ))
print(json.dumps(results, indent=2))
