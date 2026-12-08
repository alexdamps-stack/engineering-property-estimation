# Preliminary rigorous distillation shell sizing

In the rigorous distillation inspector, open **Stages → Preliminary shell
sizing**, set **Shell sizing** to **FEL estimate**, and enter the basis. Solve
the project and read the dimensions or sizing diagnostic in **Results**. The
same inputs are available as `DistillationColumnSpec::sizing` and the optional
`sizing` object on the distillation column specification in project JSON.
The saved result is `distillation_column.sizing` on the unit result.

## Required basis

| Project input | Units and range | Meaning |
| --- | --- | --- |
| `allowable_vapor_velocity_m_s` | m/s, positive | User-qualified limiting superficial vapor velocity at the solved conditions, on the selected vapor area basis |
| `capacity_fraction` | Dimensionless, (0, 1] | Fraction of the limiting velocity used for design |
| `vapor_area_fraction` | Dimensionless, (0, 1] | Area used by the velocity basis divided by gross shell cross-sectional area. Use 1 for a limit defined on the gross shell area, as with a packed-bed superficial velocity on empty tower area. For trays, match any net-area limit to its corresponding net area fraction. |
| `non_contacting_height_m` | m, nonnegative | User allocation for straight-shell space outside the contacting section, including end clearances and any feed, support or distributor space |
| `height_basis` | `kind: trays` or `kind: packed` | Must match the simulated internals |
| `tray_spacing_m` | m, positive | Inside the tray height basis. Axial pitch budgeted for each physical tray. |
| `overall_tray_efficiency` | Dimensionless, (0, 1] | Inside the tray height basis. Column-wide ratio of ideal contacting stages to physical trays. |

## Calculation

- At each contacting stage and the reboiler vapor return, multiply the
  solved molar vapor flow by the package's homogeneous vapor molar volume
  at that stage's temperature, pressure and vapor composition. At a vapor
  side draw, use the flow before withdrawal. The condenser product is
  outside the screen. The largest actual volumetric flow (Q_mathrm{max})
  controls the uniform shell size. Ties use the uppermost sampled stage.
- For limiting velocity (u_mathrm{allow}), capacity fraction (f), and
  vapor area fraction (a), calculate gross shell area
  (A = Q_mathrm{max}/(u_mathrm{allow} f a)) and inside diameter
  (D = 2sqrt{A/pi}). The result identifies the controlling one-based
  MESH stage and reports its molar and volumetric vapor loads.
- For trays, round the ideal contacting-stage count divided by overall
  efficiency up to a whole tray. Budget one spacing per physical tray.
  For packing, reuse the existing HETP-resolved physical bed height. This
  means preserving the specified height when the simulation derives its stage
  count by rounding, or using stages times HETP on the theoretical-stage
  basis. The condenser and reboiler count toward neither contacting height.
  Add the specified non-contacting allowance to obtain straight-shell height.

Sulzer's discussion of capacity and efficiency explains the link between
allowable phase velocities, cross-sectional area and separation height. The
SULCOL design brochure shows the separate tray spacing, efficiency and packing
HETP inputs used in industrial sizing tools. The equations above use continuity
and geometry with the project's stated height assumptions. All input values
come from the user or the simulated case.
[Be Smart About Column Design, p. 32](https://www.sulzer.com/en/germany/-/media/files/products/separation-technology/distillation-and-absorption/technicalarticles/be_smart_about_column_design.pdf#page=2)
· [Sulzer, Mass Transfer Technology, p. 11](https://www.sulzer.com/en/-/media/files/products/sulzer-chemtech/brochures/english/mass_transfer_technology_e10532_en_web.pdf#page=11)

## Validity and diagnostics

Use for one circular, uniform-diameter shell at the solved operating point.
The velocity and area basis must apply across all sampled states, including
their liquid loads. Qualify those inputs for the intended service and choose
capacity and height allowances for the project. Local feed-entry loads,
liquid handling, flooding, weeping, entrainment, pressure drop, distributor
performance, heads, and mechanical vessel design require separate rating.

The screen runs after the column converges. A missing input, invalid basis,
unavailable vapor property, or out-of-domain calculation produces a sizing
diagnostic without invalidating the material or energy balances. Results
require positive finite loads and dimensions and a representable whole tray
count. Existing project records without the optional sizing object continue
to solve without a sizing result.
