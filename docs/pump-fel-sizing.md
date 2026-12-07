# Pump design point and driver rating

After solving the project, select a pump and open **Results → FEL pump sizing**.
The screen uses the solved liquid flow and pressure rise as the preliminary
design point. Enter the expected pump efficiency and the driver service margin
as fractions, such as 0.75 and 0.10. Enter zero explicitly for no service
margin. A vendor NPSH required value in metres of pumped liquid is optional.
The assumptions are temporary in the inspector. Programmatic callers can
pass the same inputs to `ResultSet::size_pump` with the current flowsheet
and fingerprints.

| Quantity | Basis |
|---|---|
| Design flow, m³/s | Solved inlet molar flow multiplied by the engineering liquid molar volume |
| Design differential head, m | Solved pressure rise divided by inlet engineering mass density and standard gravity |
| Design hydraulic power, W | Design inlet volume flow multiplied by pressure rise |
| Estimated pump shaft power, W | Hydraulic power divided by the user-supplied pump efficiency |
| Preliminary driver output rating, W | Estimated shaft power multiplied by one plus the user-supplied driver service margin |
| Inlet NPSH available estimate, m | Inlet absolute pressure less the package's bubble pressure at inlet temperature and composition, divided by inlet engineering density and standard gravity |
| NPSH margin, m | Inlet NPSH estimate minus the vendor's required NPSH, when both are available |

Use the screen for a steady, positive-flow, positive-head liquid duty with a
single liquid phase at both nozzles, engineering density within its declared
domain, and negligible density, velocity head and elevation changes across
the pump. The hydraulic relations use the existing pump diagnostics. The
user-supplied efficiency here is the hydraulic output divided by the estimated
mechanical shaft input. The simulated shaft power and isentropic efficiency
continue to serve the process energy balance. The service margin is a
project assumption applied to mechanical driver output for direct coupling.
Catalog power increments, electric input, startup, off-design loading, and
drive losses require a separate calculation.

The NPSH estimate uses the simulated suction pressure at the pump inlet.
It omits velocity head and nozzle-to-datum corrections. The modeled suction
pressure must already reflect upstream suction losses and static elevation.
Compare against vendor NPSH required for the same flow, speed, liquid and
suction datum. The signed difference is an arithmetic screen. Manufacturer
curves and a service-specific NPSH margin assessment are needed to determine
acceptable operation, even when the displayed difference is positive. Missing
vendor or bubble-pressure data leave the difference blank. An unsupported
density or non-liquid state blocks the estimate.

- Hydraulic Institute, [Pump Curves](https://datatool.pumps.org/pump-fundamentals/pump-curves), equations 1.B.3–1.B.5 for hydraulic efficiency and pump input power.
- Hydraulic Institute, [Pump System Curves](https://datatool.pumps.org/pump-fundamentals/sys-curves), pressure-to-head conversion and the effects of elevation and velocity head.
- Hydraulic Institute, [Understanding the 2024 Updates to ANSI/HI 9.6.1](https://www.pumps.org/2025/03/18/understanding-the-2024-updates-to-ansi-hi-9-6-1-rotodynamic-pumps-guideline-for-npsh-margin/), definition of NPSH margin and context for vendor requirements.
