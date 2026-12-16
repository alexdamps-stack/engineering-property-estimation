# Reproducible examples

## Desktop flowsheets

Use **File > Open** in the simulator to select an example, then press **F5** to solve.

- [Demonstration](demonstration.flowsheet.json) mixes two natural-gas feeds, cools
  and expands the mixture, and separates the vapor and liquid.
- [Recycle](recycle.flowsheet.json) heats and splits a stream with a recycle loop.
- [Transcritical CO₂](r744-refrigeration.flowsheet.json) and
  [ammonia](r717-refrigeration.flowsheet.json) demonstrate the Pure-Refrigerant
  package. Compare power, cooling duty and valve outlet vapor fraction with
  [reference cycles and measured operating points](../docs/refrigerants-status.md).
- [Reactive MEA valve](reactive-mea-valve.flowsheet.json) solves a lean solvent
  feed and its isenthalpic pressure change with the experimental Reactive MEA
  package.
- [KCl crystallizer](kcl-brine-crystallizer.flowsheet.json) shows isothermal
  precipitation and geometric seed growth from already-cooled binary brine.
  The phase-transfer example sits outside the reacting stress-test suite.
  [KCl scope and evidence](../docs/solids-size-change.md#binary-kcl-and-water)

Use **File > Save as** to keep an edited copy.

The [reacting stress tests](stress-tests/README.md) include 30 native projects
arranged as 15 pairs of operating modes. They cover LOHC, ammonia, methanol,
kerosene and CO₂ terminals, warm LNG send-out, flue-gas utilization, condensate
treatment, hydrogen purification, and six calcium-looping pairs. The calcium
cases cover the original combined unit, the explicit sorbent circuit, dry
stack collection, wet stack collection, slurry purge treatment and size change.
Each project includes an active chemical reaction and a flowing material recycle.

## Block Flow & Sankey

See the [future fuels, terminals and pipelines examples](../projects/block-flow/examples/future-fuels/README.md)
for native balance documents and their worked-case references.

## CLI cases

Run `cargo run -p thermo-cli --locked -- examples/refrigerant-r744-valve.json`
for a [CO₂ throttle](refrigerant-r744-valve.json). The same package handles
[isentropic compression](refrigerant-r744-compression.json), a
[supercritical gas cooler outlet](refrigerant-r744-gas-cooler.json),
[ammonia liquid](refrigerant-r717-liquid.json) and the
[ammonia dew temperature](refrigerant-r717-dew.json).

The [reactive MEA liquid](reactive-mea-liquid.json) and
[wet flue gas flash](reactive-mea-flue-gas-tp.json) use the same experimental
package as the desktop. Run `cargo run -p thermo-cli --locked -- examples/reactive-mea-flue-gas-tp.json`
to calculate vapor and reactive liquid properties on one enthalpy reference.

The [aqueous Henry flash](aqueous-henry-flue-gas-tp.json) demonstrates the
`Aqueous-Henry-IG` package for physical partitioning of flue-gas components
in dilute water. See also the [homogeneous liquid](aqueous-henry-liquid.json)
and [HCl reference lookup](aqueous-henry-hcl-reference.json).

CLI case fields carry their SI unit in its own case, as the CLI output and the
[A12 bridge](../docs/a12-status.md) do: `temperature_K`, `pressure_Pa`
(absolute), `enthalpy_J_per_mol`, `temperature_bracket_K`,
`saturation_temperature_bounds_K`, `saturation_pressure_bounds_Pa` and
`envelope_step_K`. A result's `temperature_K` and `pressure_Pa_absolute` can be
fed back as inputs. The earlier lowercase spellings (`temperature_k`,
`pressure_pa`, `enthalpy_j_per_mol`, ...) are still accepted as aliases.

The [native GERG-2008 example](gerg-natural-gas.json) uses
`calculation: homogeneous-trho`, temperature in K and molar density in mol/m³.
Run `cargo run -p thermo-cli --locked -- examples/gerg-natural-gas.json`.
Pressure is an output; phase stability and equilibrium are unassessed. The
reported native GERG caloric reference differs from the cubic NASA7 reference.

The [GERG pressure-input example](gerg-tp-natural-gas.json) uses
`calculation: homogeneous-tp`, `pressure_Pa` and an explicit
`density_bracket_mol_per_m3` in place of a density input:

```sh
cargo run -p thermo-cli --locked -- examples/gerg-tp-natural-gas.json
```

The selected density root reports its pressure residual, iteration count and
bracket. Both GERG modes include analytic ln(phi) in input-component order.
The bracket selects a homogeneous root and does not establish an equilibrium
phase; this mode is distinct from `tp-flash`.

Native GERG equilibrium examples use the dry five-component fluid domain,
230..350 K and 0.1..10 MPa:

```sh
cargo run -p thermo-cli --locked -- examples/gerg-tp-flash-binary.json
cargo run -p thermo-cli --locked -- examples/gerg-ph-flash-natural-gas.json
```

TP selects and checks phase roots internally; omit density/root inputs. PH
accepts a native-reference molar enthalpy target and an optional explicit
`temperature_bracket_K`. The valve target comes from an independently evaluated
330 K / 5 MPa inlet and is applied at 3 MPa. Input changes require a fresh solve;
unsupported inner roots or equilibrium states return errors.

The [case inputs](cases.provisional.json) define a dry natural-gas mixture and a methane/propane binary. The [process proposal](process.provisional.json) defines two feeds, mixing, cooling, pressure reduction and separation, with explicit mole/flow bases, SI units and assumptions.

These provisional files are engineering design inputs, with deliberately explicit zero-interaction approximations. Their historical null process-phase expectations are superseded by the [A2 stream qualification](../docs/a2-process-qualification.md) and `validation/fixtures/process-v1.json`. The input files are retained unchanged for reproducibility. See [reference qualification](../docs/reference-qualification.md).

The executable homogeneous CLI cases are [natural gas](homogeneous-natural-gas.json)
and [methane/propane](homogeneous-binary.json):

```sh
cargo run -p thermo-cli --locked -- examples/homogeneous-natural-gas.json
cargo run -p thermo-cli --locked -- examples/homogeneous-binary.json
```

They produce homogeneous properties with explicit SI quantities and provenance.
Root selection compares fixed-composition roots; phase stability and flashes
remain unassessed in that mode. Two-phase TP flashes with stability evidence use
`"calculation": "tp-flash"`, see [binary](tp-flash-binary.json) and
[mixed natural-gas separator state](tp-flash-natural-gas.json); see [A4 status](../docs/a4-status.md).
The provisional process file is not a CLI input format.

PH calculations use `"calculation": "ph-flash"` with `enthalpy_J_per_mol`
instead of `temperature_K`. The target is molar enthalpy on the reported
caloric reference; temperature is an output. Root requests are rejected.
Run the [natural-gas example](ph-flash-natural-gas.json):

```sh
cargo run -p thermo-cli --locked -- examples/ph-flash-natural-gas.json
```

TP output now includes phase-weighted `enthalpy_J_per_mol`. To calculate an
ideal adiabatic valve, use this inlet enthalpy as the PH target at the outlet
pressure, keeping composition, model, interactions and caloric reference fixed.
PH output includes the energy residual, phase properties and equilibrium
evidence. When a pure-fluid saturation step, not a TP split, determines the
result, `max_abs_component_balance_residual` is `null`, because no material
balance was solved. See [A5 status](../docs/a5-status.md) for supported cases and limits.

The A7 gamma–phi package uses `"model": "NRTL-IG"` (NRTL liquid with an
explicitly selected ideal-gas vapor; embedded methanol/water data only, no
`kij`). It supports `tp-flash`, `ph-flash`, `bubble-pressure`/`dew-pressure`
(input `temperature_K`) and `bubble-temperature`/`dew-temperature` (input
`pressure_Pa`). See the [TP example](nrtl-tp-flash-methanol-water.json), the
[bubble-temperature example](nrtl-bubble-temperature-methanol-water.json) and
[A7 status](../docs/a7-status.md).

## Cubic solver timing

Run in release mode on the same machine and toolchain for both revisions.
The benchmark reports the median and range of seven timed batches.

```sh
cargo run --release --locked -p flowsheet-core --example cubic_benchmark
```

First comparison for #253 and #254, against `506f77b4` on WSL2 (Ryzen 7 PRO
4750U, Rust 1.99.1). Both builds used the same benchmark source.

| Workload | Before | After | Speedup |
| --- | ---: | ---: | ---: |
| Five-component cubic model with new fractions | 0.531 µs | 0.029 µs | 18.3× |
| PR-BM fugacity evaluation | 1.862 µs | 1.212 µs | 1.54× |
| A8 PR-BM flowsheet solve | 27.452 ms | 15.526 ms | 1.77× |

The full A8 `demonstration` JSON was byte-identical between revisions.
These measurements cover the A8 mixer, cooler, valve and separator train.
Recycle and column timings and per-solve work counters are tracked in #251.

## EOS-CG-2021-Water examples

`eos-cg-water-tp.json` flashes the first Jensen knockout drum.
`eos-cg-water-gas.json` evaluates its prescribed compressor feed on the
homogeneous vapor branch. [Package scope and benchmark](../docs/eos-cg-water-status.md)
