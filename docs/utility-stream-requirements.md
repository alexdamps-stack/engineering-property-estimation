# Utility and energy stream requirements

## Available workflow

Place an **Energy source** or **Energy sink** from the Streams palette. Select a unit's energy port in its Connections inspector or use **Flowsheet → Connect energy stream**. Connect compatible energy ports and check that one end supplies the duty. The **Energy streams** results tab lists the endpoints, service, duty and result status.

Open **Properties → Utilities** to create and edit named project profiles. Enter the site's supply and return conditions in K and absolute Pa. Steam profiles offer saturated vapor, wet steam and superheated steam, plus saturated or temperature-specified liquid condensate on return. LP, MP and HP share the same selection of states. Water and condensate profiles accept liquid temperature and pressure or a saturated-liquid pressure. Aqueous ethylene and propylene glycol use one solution mass fraction for both states. Dry air uses Lemmon standard-air composition. Humid air uses dry-bulb temperature and kg water per kg dry air. Choose **Equilibrium cooling at supply pressure** to specify a humid-air return temperature and calculate humidity and drainage. New profile fields start empty.

Select an energy stream and choose its **Utility service**. A stream can inherit the project's default for that service, specify a compatible profile by name, or select **No profile**. Setting a new default switches the streams that inherit the service default. An explicit assignment must be cleared before changing the service. Deleting a profile in use is blocked and identifies a stream to update. The **Energy streams** table shows the effective profile and the solved duty. Select a row to see the evaluated states and inferred rates in the inspector.

The profile editor checks input completeness, finite values, positive absolute temperatures and pressures, applicable state choices, wet-steam quality and glycol fractions strictly between zero and one, and nonnegative humidity ratio. The stored saturation input range follows the IAPWS release below critical pressure. The evaluator applies the narrower implemented envelope, including phase, freezing and humidity checks. [IAPWS R7-97(2012), sections 3 and 8.2](https://iapws.org/public/documents/UWTF-/IF97-Rev.pdf)

The optional version-4 `utilities` object stores profiles by project ID and stream overrides by energy-stream ID. The current reader opens older files with their saved service labels and an empty catalog. Older strict version-4 readers reject files with a populated `utilities` object because they reject unknown fields. The writer omits the object when the catalog and overrides are empty. The duty solver and its result fingerprints use the same inputs as before. Profile changes affect the project save state and planning information.

## Unit operation acceptance requirements

- Document the material and energy balances for each unit operation. Declare each external heat or work term and its typed port, its direction, which end determines its value, and the modes in which it is required. Document internal heat exchange and adiabatic modes as energy closures.
- An active specification that takes duty or power from a stream requires a connected energy inlet before solve. A connected energy stream has one duty owner. An outlet-temperature or assigned-duty mode can calculate and report duty through an optional connection. Keep material and energy ports distinct.
- For a fluid-backed utility mode, define the supply and return states, how the utility connects to the unit, which state and flow are specified or solved, and the qualified utility package. Keep the utility package independent of the process package. A two-sided exchanger closes both material balances and the shared heat balance. A duty-only connection closes the heat or work term.
- Require explicit errors for unavailable or out-of-domain utility calculations before using the result. Qualify supply/return state calculations, heat and material balance, round trips, transport methods used by ratings, provenance, and result currency. Use positive duty in the energy-stream direction and positive duty into a unit on that unit's balance. [Property model requirements](property-model-requirements.md)

## Required fluid packages

| Service | Package | Inputs and qualification needed |
| --- | --- | --- |
| LP, MP and HP steam | IAPWS-IF97 water and steam | Regions 1, 2 and 4 within 273.16–1073.15 K and 1–16,000 kPa absolute. The manager evaluates specified TP and saturation states. The package also supports PH. PS and transport are unavailable. [IF97 water and steam scope](utility-if97-water.md) |
| Water and plain cooling water | IAPWS-IF97 liquid water | Uses the same water package and restricts both states to the liquid branch or saturated liquid. This scope covers pure water and condensate. [IF97 water and steam scope](utility-if97-water.md) |
| Cooling water with glycol | Aqueous ethylene glycol and aqueous propylene glycol correlations | The standalone liquid API accepts the glycol, its mass fraction, temperature and absolute pressure. It supplies density, enthalpy, heat capacity, viscosity, thermal conductivity and the freezing limit within the documented envelope. [Aqueous glycol model and qualification](aqueous-glycol-status.md) |
| Dry air | Lemmon standard dry-air equation of state | Specify the standard-air composition basis, temperature and absolute pressure. Qualify enthalpy, density and heat capacity, plus the transport properties used for rating. Require PS for compression or expansion modes that use it. [NIST dry-air EOS](https://www.nist.gov/publications/thermodynamic-properties-air-and-mixtures-nitrogen-argon-and-oxygen-60-2000-k-pressures) · [NIST transport correlations](https://www.nist.gov/publications/viscosity-and-thermal-conductivity-equations-nitrogen-oxygen-argon-and-air) |
| Humid air | ASHRAE RP-1485 psychrometrics | Specify dry-bulb temperature, absolute pressure, and a humidity input such as relative humidity, humidity ratio or dew point. Use a declared dry-air mass basis for humidity ratio and enthalpy. Qualify saturation and dew point, and explicitly account for condensate in modes that cross saturation. A humid-air property calculation supplies states for a cooling tower model. [ASHRAE RP-1485 author presentation](https://thermofluidprop.com/fileadmin/Dateien/KCE-Dateien/Herrmann_et_al_ASHRAE_Conference_Orlando_2010.pdf) |

The [utility air status](utility-air-status.md) records the available engine interfaces and verification scope for dry and humid air.

## Native evaluator contract

The project adapter `flowsheet_project::evaluate_utility` resolves the profile to a utility fluid and evaluates each state using its fixed native package. Each backend enforces its own bounds and phase or moisture constraints. Process package selection and caloric reference are independent of utility evaluation.

| Contract element | Representation |
| --- | --- |
| Fluid | Ordinary water/steam, aqueous EG or PG with kg solute/kg solution, standard dry air, or humid air. LP, MP and HP resolve to the same water/steam fluid. |
| State request | Absolute pressure in Pa. Temperature inputs are in K, with an explicit liquid or superheated intent where applicable. Saturated liquid and saturated vapor use pressure alone. Wet steam adds kg vapor/kg total steam. Humid air adds kg water/kg dry air to dry-bulb K and absolute Pa. Equilibrium cooling carries the supply pressure to a temperature-specified return and resolves the drain. |
| Successful state | Resolved temperature in K, pressure in absolute Pa, phase or quality, and enthalpy in J/kg on a declared caloric reference. The mass basis is kg fluid for water, steam, aqueous glycol and dry air, and kg dry air for humid air. Density (kg total fluid/m³) and other properties are separate capabilities. Return method and data identity and the applicable domain with each result. |
| Failure | `UnsupportedCapability` for an unavailable fluid or operation, `OutsideValidityDomain` when the state is outside the qualified range or fails its specified phase or humidity limits, and normal calculation errors for missing data or failed convergence. |

The inferred utility rate uses `m = Q_into_process / (h_supply − h_return)`. For an energy source connected to a process heat inlet, `Q_into_process = Q_stream`. For a process heat outlet connected to an energy sink, `Q_into_process = −Q_stream`. Shaft power and connections without an identifiable process heat boundary have no inferred rate. Equal enthalpies cannot carry nonzero duty and leave the rate indeterminate at zero duty. Opposite signs of heat and enthalpy drop indicate incompatible conditions.

Humid-air enthalpy and rate use kg dry air. For the equilibrium cooling return, subtract the liquid drain enthalpy times the drain mass per kg dry air from the gas enthalpy drop. The inspector reports the drain ratio and, when there is a current compatible duty, its separate kg water/s. Explicit humid gas endpoints with unequal humidity ratios have state results and require a defined water balance before a rate can be inferred. No additions such as evaporative humidification, frost, or cooling-tower modes are enabled.

The inspector evaluates the currently resolved profile on demand and infers rates only from a current solved duty. Utility results are derived and never persisted. Profile, default and assignment edits change the state results immediately and preserve the original stored process duty and its currency.

See each backend's status for the distinction between matched-formulation reproduction and independent evidence. IF97 uses published steam-table comparisons. Glycol uses separately sourced measurements at 97–100 kPa, with a matched-formulation check across the model's pressure envelope. Dry-air comparisons use published Lemmon values, and humid-air comparisons use ASHRAE data and an independent NIST liquid-drain reference.

## Hosted verification

```sh
cargo test -p property-packages --locked --test water_utility_reference --test aqueous_glycol --test utility_dry_air --test utility_humid_air
cargo test -p flowsheet-project --locked --test utility_profiles
cargo test -p thermo-desktop --locked --test ui required_energy_connection_can_be_solved_and_labelled_with_a_utility -- --exact
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia validation/julia/check.jl
julia --compile=min --project=validation/julia validation/julia/check-gerg.jl
```

The hosted Clapeyron jobs use Julia 1.11.7 and the locked repository project for the existing process paths. The utility tests and their pinned references cover the new post-processing paths.
