# Utility and energy stream requirements

## Available workflow

Place an **Energy source** or **Energy sink** from the Streams palette. Select a unit's energy port in its Connections inspector or use **Flowsheet → Connect energy stream**. Connect compatible energy ports and check that one end supplies the duty. The **Energy streams** results tab lists the endpoints, service, duty and result status.

Select an energy stream and choose a **Utility service** to record its intended use. The project saves the label for planning and reporting. The calculated quantity on the connection is duty. Use **Properties → Utility package requirements** to see which models are needed for fluid calculations.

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
| Cooling water with glycol | Aqueous ethylene glycol and aqueous propylene glycol correlations | Choose the glycol and enter its mass fraction. Qualify single-phase liquid density, enthalpy and heat capacity, viscosity, thermal conductivity and the freezing limit for the formulation. Validate concentration, temperature and pressure, and refuse unsupported conditions. [CoolProp incompressible-fluid data](https://coolprop.org/fluid_properties/Incompressibles.html) |
| Dry air | Lemmon standard dry-air equation of state | Specify the standard-air composition basis, temperature and absolute pressure. Qualify enthalpy, density and heat capacity, plus the transport properties used for rating. Require PS for compression or expansion modes that use it. [NIST dry-air EOS](https://www.nist.gov/publications/thermodynamic-properties-air-and-mixtures-nitrogen-argon-and-oxygen-60-2000-k-pressures) · [NIST transport correlations](https://www.nist.gov/publications/viscosity-and-thermal-conductivity-equations-nitrogen-oxygen-argon-and-air) |
| Humid air | ASHRAE RP-1485 psychrometrics | Specify dry-bulb temperature, absolute pressure, and a humidity input such as relative humidity, humidity ratio or dew point. Use a declared dry-air mass basis for humidity ratio and enthalpy. Qualify saturation and dew point, and explicitly account for condensate in modes that cross saturation. A humid-air property calculation supplies states for a cooling tower model. [ASHRAE RP-1485 author presentation](https://thermofluidprop.com/fileadmin/Dateien/KCE-Dateien/Herrmann_et_al_ASHRAE_Conference_Orlando_2010.pdf) |

Define plant header setpoints in project utility configuration once fluid-backed services are implemented. The LP, MP and HP labels share one steam formulation. A fluid-backed service also needs a qualified operating domain and a declared caloric reference before the UI offers a calculated utility rate.
