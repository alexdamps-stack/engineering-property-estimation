# Two-phase separator FEL sizing

Select **Vertical gravity** under **FEL sizing** in the Separator specification.
Enter an allowable superficial vapor velocity or a service-specific Souders–Brown
design K, the liquid holdup time, and the liquid operating fraction. Run the
project and open the separator results. Each criterion reports a size or a
diagnostic. The screen runs after the flowsheet has converged and uses the
separator's vapor and liquid outlet states at the solved temperature and
pressure.

| Input | SI unit | Range and basis |
|---|---|---|
| Allowable vapor velocity | m/s | Positive, including any service derating |
| Souders–Brown design K | m/s | Positive, selected for the service, pressure, internals and design margin |
| Liquid holdup time | s | Positive, including any required time allowance |
| Liquid operating fraction | 1 | Strictly between zero and one, defined as working liquid volume divided by gross internal vessel volume |

Use the solved case for the intended design throughput. The calculation applies
no additional flow or velocity factors. The vapor volumetric rate $Q_v$ uses
the package vapor molar volume. The liquid volumetric rate $Q_l$ uses the
package's engineering liquid molar volume. Both rates are actual m³/s at the
outlet conditions. The K calculation uses the package vapor density and
the engineering liquid density and requires $\rho_l > \rho_v > 0$.

| Quantity | Expression |
|---|---|
| Allowable velocity from design K | $u = K\sqrt{(\rho_l - \rho_v)/\rho_v}$ |
| Minimum free vapor area | $A = Q_v/u$, m² |
| Equivalent circular free-area diameter | $D = \sqrt{4A/\pi}$, m |
| Liquid working volume | $V_w = Q_l\,t$, m³ |
| Minimum gross internal volume from holdup | $V_g = V_w/f$, m³ |

The Souders–Brown form and free-area relationship are described in the
manufacturer's *Mesh & Vane Mist Eliminators*, pp. 9–10. Its example coefficients
and operating ranges apply to the equipment and services described there. The
screen takes K or velocity from the user. [AMACS technical guide](https://amacs.com/wp-content/uploads/2012/09/MeshVaneSM.pdf)

The area and volume are independent bounds for a preliminary vertical gravity
separator. Vessel layout, effective open area around internals, droplet capture,
carryover, foaming, slug and surge storage, level spacing, nozzle design and
mechanical design require separate checks. The circular diameter describes only
the calculated free area. Horizontal and three-phase sizing are outside this
screen's scope.

A zero-flow or absent phase leaves its criterion unavailable. The explicit
velocity mode can still screen a vapor-only outlet. The K mode requires both
phases and the package's engineering liquid density, which is also required for
liquid holdup. Missing property data, extrapolated properties, and supercritical
outlet states are reported where they prevent evaluation. An unassessed package
validity is shown with the associated estimate.

In project JSON the optional `sizing` object belongs to the unit's separator
`spec`. For example, the following uses illustrative input values.

```json
{
  "type": "separator",
  "thermal": "adiabatic",
  "pressure_drop_pa": 0.0,
  "sizing": {
    "vapor_velocity": { "allowable_velocity_mps": 1.0 },
    "liquid_holdup_s": 120.0,
    "liquid_operating_fraction": 0.4
  }
}
```

For design K, use `souders_brown_k_mps` in the `vapor_velocity` object.
`solve_project` stores the screening output in the unit result's
`separator_sizing` field. Omit the `sizing` object to disable the screen.
