# Utility and energy stream requirements

## Available workflow

Place an **Energy source** or **Energy sink** from the Streams palette. Select a unit's energy port in its Connections inspector or use **Flowsheet → Connect energy stream**. Connect compatible energy ports and check that one end supplies the duty. The **Energy streams** results tab lists the endpoints, service, duty and result status.

Open **Properties → Utilities** to create and edit named project profiles. Enter the site's supply and return conditions in K and absolute Pa. Steam profiles offer saturated vapor, wet steam and superheated steam, plus saturated or temperature-specified liquid condensate on return. LP, MP and HP share the same selection of states. Water and condensate profiles use liquid temperature and pressure. Aqueous ethylene and propylene glycol use one solution mass fraction for both states. Dry air uses Lemmon standard-air composition. Humid air uses dry-bulb temperature and kg water per kg dry air. New profile fields start empty.

Select an energy stream and choose its **Utility service**. A stream can inherit the project's default for that service, specify a compatible profile by name, or select **No profile**. Setting a new default switches the streams that inherit the service default. An explicit assignment must be cleared before changing the service. Deleting a profile in use is blocked and identifies a stream to update. The **Energy streams** table shows the effective profile and the solved duty.

The profile editor checks input completeness, finite values, positive absolute temperatures and pressures, applicable state choices, wet-steam quality and glycol fractions strictly between zero and one, and nonnegative humidity ratio. Saturation choices require a pressure from 611.213 Pa up to, but excluding, the 22.064 MPa critical pressure. These are input checks. Phase, freezing and humidity limits depend on state and composition and are checked by the qualified evaluator when available. [IAPWS R7-97(2012), sections 3 and 8.2](https://iapws.org/public/documents/UWTF-/IF97-Rev.pdf)

The optional version-4 `utilities` object stores profiles by project ID and stream overrides by energy-stream ID. Older files open with their saved service labels and an empty catalog. The duty solver and its result fingerprints use the same inputs as before. Profile changes affect the project save state and planning information.

## Unit operation acceptance requirements

- Document the material and energy balances for each unit operation. Declare each external heat or work term and its typed port, its direction, which end determines its value, and the modes in which it is required. Document internal heat exchange and adiabatic modes as energy closures.
- An active specification that takes duty or power from a stream requires a connected energy inlet before solve. A connected energy stream has one duty owner. An outlet-temperature or assigned-duty mode can calculate and report duty through an optional connection. Keep material and energy ports distinct.
- For a fluid-backed utility mode, define the supply and return states, how the utility connects to the unit, which state and flow are specified or solved, and the qualified utility package. Keep the utility package independent of the process package. A two-sided exchanger closes both material balances and the shared heat balance. A duty-only connection closes the heat or work term.
- Require explicit errors for unavailable or out-of-domain utility calculations before using the result. Qualify supply/return state calculations, heat and material balance, round trips, transport methods used by ratings, provenance, and result currency. Use positive duty in the energy-stream direction and positive duty into a unit on that unit's balance. [Property model requirements](property-model-requirements.md)

## Required fluid packages

| Service | Package | Inputs and qualification needed |
| --- | --- | --- |
| LP, MP and HP steam | IAPWS-IF97 water and steam | Site-defined header pressure on an absolute basis and the supply condition. Distinguish saturated, wet and superheated steam, and specify the return or condensate state. Qualify saturation, TP and PH, including latent heat and quality. Include PS for turbine or compressor modes that use it. [IAPWS-IF97](https://iapws.org/technical-guidance/release/IF97-Rev) |
| Water and plain cooling water | IAPWS-IF97 liquid water | Use the same water package for pure liquid water and condensate. Require temperature, absolute pressure and flow or duty as appropriate. Qualify liquid enthalpy, density and heat capacity. Add IAPWS viscosity and conductivity when rating heat transfer or pressure drop. Water containing material dissolved salts needs a separately qualified model. [IAPWS releases](https://iapws.org/documents/release) |
| Cooling water with glycol | Aqueous ethylene glycol and aqueous propylene glycol correlations | The standalone liquid API accepts the glycol, its mass fraction, temperature and absolute pressure. It supplies density, enthalpy, heat capacity, viscosity, thermal conductivity and the freezing limit within the documented envelope. [Aqueous glycol model and qualification](aqueous-glycol-status.md) |
| Dry air | Lemmon standard dry-air equation of state | Specify the standard-air composition basis, temperature and absolute pressure. Qualify enthalpy, density and heat capacity, plus the transport properties used for rating. Require PS for compression or expansion modes that use it. [NIST dry-air EOS](https://www.nist.gov/publications/thermodynamic-properties-air-and-mixtures-nitrogen-argon-and-oxygen-60-2000-k-pressures) · [NIST transport correlations](https://www.nist.gov/publications/viscosity-and-thermal-conductivity-equations-nitrogen-oxygen-argon-and-air) |
| Humid air | ASHRAE RP-1485 psychrometrics | Specify dry-bulb temperature, absolute pressure, and a humidity input such as relative humidity, humidity ratio or dew point. Use a declared dry-air mass basis for humidity ratio and enthalpy. Qualify saturation and dew point, and explicitly account for condensate in modes that cross saturation. A humid-air property calculation supplies states for a cooling tower model. [ASHRAE RP-1485 author presentation](https://thermofluidprop.com/fileadmin/Dateien/KCE-Dateien/Herrmann_et_al_ASHRAE_Conference_Orlando_2010.pdf) |

The [utility air status](utility-air-status.md) records the available engine interfaces and verification scope for dry and humid air.

## Native evaluator contract

The project adapter resolves the profile to a fluid and passes a single specified state to a native evaluator. The capability lookup in `flowsheet-project::require_utility_evaluator` currently returns `UnsupportedCapability` for every service. Register each fluid and operation only once its domain and qualification evidence are available.

| Contract element | Representation |
| --- | --- |
| Fluid | Ordinary water/steam, aqueous EG or PG with kg solute/kg solution, standard dry air, or humid air. LP, MP and HP resolve to the same water/steam fluid. |
| State request | Absolute pressure in Pa. Temperature inputs are in K, with an explicit liquid or superheated intent where applicable. Saturated liquid and saturated vapor use pressure alone. Wet steam adds kg vapor/kg total steam. Humid air adds kg water/kg dry air to dry-bulb K and absolute Pa. |
| Successful state | Resolved temperature in K, pressure in absolute Pa, phase or quality, and enthalpy in J/kg on a declared caloric reference. The mass basis is kg fluid for water, steam, aqueous glycol and dry air, and kg dry air for humid air. Density (kg total fluid/m³) and other properties are separate capabilities. Return method and data identity and the applicable domain with each result. |
| Failure | `UnsupportedCapability` for an unavailable fluid or operation, `OutsideValidityDomain` when the state is outside the qualified range or fails its specified phase or humidity limits, and normal calculation errors for missing data or failed convergence. |

Supply and return must use the same method, data and caloric reference to close a utility heat balance. A duty-linked fluid rate also needs a defined balance and sign convention, a compatible flow basis, and explicit accounting for condensate when humid-air water content changes. Fingerprint any future utility result against the applicable duty result, resolved supply and return inputs, fluid composition and evaluator provenance. Inherited profiles must use the currently resolved default for that fingerprint.

Model source tables and matched-formulation reference code can establish implementation agreement. Independent measurements or a separately qualified reference are required to establish applicable service domains and tolerances. The manager's tests cover project data and preservation of existing duty currency. Fluid implementation reproduction and independent thermodynamic qualification remain separate backend work.
