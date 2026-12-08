# Compressor sizing at FEL-1 and FEL-2

The compressor sizing screen starts from the final converged point of the
single-stage `Compressor` unit. Set the design composition, suction conditions,
base throughput, discharge pressure and isentropic efficiency in the flowsheet.
The screen applies user-supplied margins at those same conditions and efficiency.
For distinct operating cases, solve and screen each case separately.

Run the headless screen on a saved flowsheet using its compressor tag:

```text
cargo run --locked -p flowsheet-project --example compressor_sizing -- case.flowsheet.json K-1 basis.json
```

Provide a basis file such as:

```json
{
  "capacity_margin_fraction": 0.10,
  "driver_margin_fraction": 0.15,
  "transmission_efficiency": 1.0,
  "max_discharge_temperature_k": 410.0,
  "aftercooler_target_temperature_k": 315.0
}
```

These are illustrative project inputs. Enter the capacity and driver margins as
finite nonnegative fractions and transmission efficiency in `(0, 1]`. Enter
`1.0` for a screening basis with zero assumed transmission loss. The two
temperature inputs are optional and use kelvin. The command emits a JSON report
and leaves the project file untouched. Rust callers can request multiple
compressors by unit ID with `flowsheet_project::solve_project_with_compressor_sizing`.
It returns the ordinary project results alongside one sizing result or error per
request. Sizing reports are scoped to that call and can be exported separately.

## Engineering basis

- **Actual suction flow** is the solved inlet molar flow multiplied by the
  active package's suction molar volume. The design flow is the actual
  suction flow multiplied by `1 + capacity_margin_fraction`. These volumes
  refer to the solved suction pressure and temperature.
- **Pressure ratio** is absolute discharge pressure divided by absolute
  suction pressure. The screen takes the discharge temperature and shaft
  work from the existing isentropic-efficiency solve. At the same conditions
  and efficiency the specific work stays fixed, so the capacity factor scales
  the operating shaft power to the design compressor shaft power. See
  [NASA Glenn, Compressor Thermodynamics](https://www.grc.nasa.gov/www/k-12/airplane/compth.html)
  for the pressure-ratio and energy basis.
- **Minimum driver nameplate basis** is the design compressor shaft power
  divided by transmission efficiency, then multiplied by
  `1 + driver_margin_fraction`. This is a continuous mechanical output at
  the driver shaft in W. Use the specified transmission efficiency for coupling
  or gearbox losses. Allow separately for compressor mechanical losses and
  auxiliaries outside the solved shaft work. Electrical input and selection of a
  catalog rating require separate inputs. See [U.S. Department of Energy, Determining Electric
  Motor Load and Efficiency, p. 6](https://www.energy.gov/sites/prod/files/2014/04/f15/10097517.pdf#page=8)
  for the distinction between mechanical nameplate output and electrical input.
- **Temperature headroom** is the supplied limit minus the solved raw discharge
  temperature. A negative value flags the machine discharge even if a separate
  aftercooler meets its own target.
- **Aftercooler duty** is design molar flow times the package enthalpy decrease
  at unchanged discharge pressure and composition, with heat removal positive
  in W. This steady-flow energy balance assumes zero shaft work and negligible
  elevation and velocity changes. The active package supplies the target
  equilibrium state at the requested temperature. See [NASA Glenn,
  Conservation of Energy](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/conservation-of-energy/).

## Validity and diagnostics

The sizing point requires positive flow, pressure ratio above one, positive shaft
work and single vapor or supercritical phases at both compressor endpoints.
Package-flagged extrapolation is outside this screen's domain. Unassessed phase
validity is carried into the report. An optional aftercooler target must be at
or below the raw discharge temperature and have a gas or supercritical target
state within the package's usable domain. The screen reports unavailable
cooling separately when the package cannot support that target, including
liquid formation. The cooling calculation checks endpoints and assumes zero
pressure drop. It provides a heat load for further design, without dew-point
path, exchanger area or coolant approach calculations.

This is a fixed-efficiency, single-point screening basis. Vendor selection
requires performance maps or a displacement basis, operating envelope checks,
driver speed and torque, and site derating. The screen covers the existing
single-stage unit. Staging and intercooling use the separate multistage unit.
