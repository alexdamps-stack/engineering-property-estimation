# Air cooler fan curve rating (#179)

**Specified airflow** uses the entered dry-air mass flow and parasitic fan
power. **Fan curve rating** solves for air mass flow and shaft power
using a fixed-speed fan curve and the resistance of the installed air path.
Either air-side choice works with every process thermal specification,
including effective UA. Project format 4 stores rated inputs in `fan_rating`.
Records without that object use their existing specified airflow and fan power.

## Inputs and calculation

1. Enter two nearby points on the same stable descending branch of a measured
   or supplier-provided curve at one speed and blade setting. Each point gives
   actual inlet volume flow in m³/s and fan **total** pressure rise in Pa at the
   stated reference inlet density. Supply a representative total efficiency
   in `(0, 1]` over this segment. Shaft power excludes drive and motor losses.
   [AMCA 201-23, §§8.5–8.6](https://www.amca.org/assets/resources/public/Standards%20for%20Member%20Download/amca-201-23.pdf)
   [DOE fan sourcebook, Fan Performance Curves](https://www1.eere.energy.gov/manufacturing/tech_assistance/pdfs/fan_sourcebook.pdf)
2. Enter the installed air path's reference flow area `A` in m² and its
   measured or supplier-qualified total loss coefficient `K` on that same
   velocity basis. The path includes the bundle, guards, plenums, installation
   effects and any exit velocity loss to the surroundings. When calibrating,
   `K = 2 Δp_system / [ρ (V̇/A)²]`. Use the quadratic law only where pressure
   data establish that `K` is approximately constant over the operating range.
   A coil or filter can make this approximation unsuitable. A new geometry
   needs a loss coefficient applicable to that configuration and area basis.
   [ASHRAE Fundamentals, Duct Design, eqs. 8 and 29](https://handbook.ashrae.org/handbooks/F25/SI/F25_Ch21/F25_Ch21_si.aspx)
   [ASHRAE HVAC Systems and Equipment, Fans, §§6–8](https://handbook.ashrae.org/handbooks/S20/IP/s20_ch21/s20_ch21_ip.aspx)
3. Ambient absolute pressure and temperature give operating density
   `ρ = p_abs / (287.05 T_air)`. The model uses one density for the fan and
   air path. It assumes dry air, low velocity and pressure rise, and small
   density changes from heating within the path. In this approximation
   the fan pressure at fixed volume flow scales by `ρ/ρ_ref`. System loss
   `Δp_system = (ρ K/2) (V̇/A)²` scales by the same factor, so the solver finds
   their intersection at the reference density and converts the pressure rise
   back to operating density. It linearly interpolates between the two points
   and reports failure for an intersection outside them. The curve is limited
   to 2 kPa rise at both densities and 2% of operating absolute pressure at
   operating density. These are conservative bounds for this implementation.
   [NASA Glenn ideal-gas equation](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/equation-of-state/)
   [NASA POWER dry-air gas constant](https://power.larc.nasa.gov/docs/methodology/data/derived/met-derived-parameters/)
   [AMCA 201-23, §8.6.1](https://www.amca.org/assets/resources/public/Standards%20for%20Member%20Download/amca-201-23.pdf)
4. `ṁ_air = ρ V̇` and `W_shaft = V̇ Δp_total / η_total`. The fan port reports
   shaft power. The process duty uses the exchanger air balance. The discharge
   balance credits the shaft work after the exchanger terminals, with
   `ṁ_air c_p (T_discharge − T_ambient) = −Q_process + W_shaft` and
   `c_p = 1005 J/(kg K)`. Use this lumped treatment where fan heating has a
   negligible effect on the bundle driving force and the fan inlet density
   is close to ambient. [ASHRAE HVAC Systems and Equipment, Fans, §7](https://handbook.ashrae.org/handbooks/S20/IP/s20_ch21/s20_ch21_ip.aspx)

The supported geometric input is the cross section on which the calibrated
loss coefficient is based. Rating from fin and tube dimensions requires
the minimum free-flow area, the air-side heat-transfer and pressure-loss
correlations with matching velocity and area definitions, and a fin-efficiency
and resistance model for converting the film coefficient to effective UA.
The ESDU 86022 summary identifies staggered solid high fins as one candidate.
Its full correlations and worked example are available to subscribers.
Lindqvist and Næss provide geometry and measured Nusselt and Euler number
plots for four bundles, and report variation in correlation agreement across
the geometries. Qualifying a particular correlation requires selecting its
fin family and checking its predictions against matched bundle measurements
at the stated Reynolds numbers, with the plotted measurement uncertainty.
Effective UA remains a separate input in UA rating. Speed selection, stall,
multi-fan interaction, induced-draft density feedback, and wet-bundle or
recirculation effects are outside this model.
[ESDU 86022 summary](https://www.esdu.com/cgi-bin/ps.pl?p=esdu_86022a&t=doc)
[Lindqvist and Næss, Table 1 and Figures 8–11](https://doi.org/10.1016/j.applthermaleng.2018.07.060)

The [published finned-bundle reference data](../validation/heat-transport/README.md)
include paired measurements for inline G-finned tubes and a wavy slit-fin
coil, verify the inline exterior-area calculation, and identify the
remaining evidence needed for a coupled geometry rating.

## Independent analytical reference

The test uses synthetic data to verify the equations. At 300 K and 86,115 Pa,
the operating density is 1.000 kg/m³. The two fan points at 1.200 kg/m³ are
`(4 m³/s, 300 Pa)` and `(12 m³/s, 100 Pa)`. With `K = 4`, `A = 0.8 m²` and
`η_total = 0.6`, equating the two pressure laws at reference density gives
`3.75 V̇² + 25 V̇ − 400 = 0`. Its positive root is
`800 / (25 + √6625)`. At 103,338 Pa the model predicts the same volume flow
and 20% greater mass flow, total pressure rise and shaft power. A separate
synthetic area perturbation at fixed `K` uses `A = 1.0 m²` and replaces the
quadratic coefficient by `2.4`.

| Case | Volume flow (m³/s) | Mass flow (kg/s) | Total pressure rise (Pa) | Shaft power (W) |
|---|---:|---:|---:|---:|
| Base | 7.519213730733 | 7.519213730733 | 176.683047276393 | 2,214.195991780710 |
| Denser air | 7.519213730733 | 9.023056476880 | 212.019656731672 | 2,657.035190136853 |
| Wider reference area | 8.712636560240 | 8.712636560240 | 151.820071661665 | 2,204.588511562818 |

For the coupled base case, use 420 K process inlet temperature, a constant
1,200 W/K process heat-capacity rate and 2,000 W/K effective UA. Compute
`C_min`, `C_max`, `r = C_min/C_max`, `NTU = UA/C_min`, and
`ε = [1 − exp(−NTU (1−r))] / [1 − r exp(−NTU (1−r))]`. Then
`−Q_process = ε C_min (420 K − 300 K) = 112,976.321780 W`. The process outlet,
exchanger air outlet and discharge temperatures are respectively
325.853065 K, 314.950267 K and 315.243273 K.
[ORNL/TM-2004/157, Appendix D, eq. D.2](https://www.osti.gov/servlets/purl/885639-Psj1p9/)
