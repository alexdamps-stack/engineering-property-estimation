# Shortcut column tray sizing

The Shortcut Column has an optional FEL-1/FEL-2 screen for physical tray count
and straight shell height. In **Specifications**, enable **Estimate tray count
and height**, enter the design basis, then solve. The estimates or sizing
diagnostics appear in the column's **Results**. A missing or invalid sizing
input leaves the solved Fenske–Underwood–Gilliland (FUG) separation, stream
states, and balances available.

| Design input | Stored units | Valid input |
|---|---|---|
| Overall tray efficiency | Fraction | Greater than 0 and at most 1 |
| Tray spacing | m | Positive deck-to-deck distance |
| Top allowance | m | Nonnegative distance from the top tray deck to the upper tangent line |
| Bottom allowance | m | Nonnegative distance from the lower tangent line to the bottom tray deck |
| Extra tray stack allowance | m | Nonnegative sum of interdeck height added beyond uniform spacing, zero for one tray |

Enter every value explicitly, including zero where applicable. Select end allowances
that cover the required disengagement and sump space within the tangent lines.
Use the extra stack allowance for added spacing at the feed, manways, or other
internal layout requirements. The desktop uses the selected display units and
the project stores the values in SI. JSON projects store the basis in the
shortcut column specification's optional `tray_sizing` object and the outcome
in the corresponding shortcut column result's `tray_sizing` field.

## Engineering basis

Use the solved operating stage count, subtract one for the partial reboiler,
and subtract an additional one for a partial condenser. A total condenser
already contributes zero equilibrium stages to the FUG result. Apply overall
efficiency only to the remaining internal equilibrium stages. The efficiency
is the ratio of equilibrium trays to physical trays for a given separation.
Efficiency evaluation accounts separately for the separating effect of each
end system. [University of Waterloo distillation laboratory](https://chemengvirtual.uwaterloo.ca/distillation-lab/components/distillation-column.html)
and [AIChE article on distillation column performance](https://publications.aiche.org/system/files/cep/2013/6/Evaluating-Distillation-Column-Performance/files/20130627.pdf).

```text
N_internal = N_FUG − 1 − (1 for a partial condenser, 0 for a total condenser)
N_actual   = ceil(N_internal / E_overall)
H_stack    = (N_actual − 1) × tray spacing + extra stack allowance
H_TT       = H_stack + top allowance + bottom allowance
```

Round up once, after applying efficiency. The height sums the distances between
tray decks and the end clearances. For example, 11.25 FUG stages with a total
condenser give 10.25 internal stages. An overall efficiency of 0.50 gives 21
trays. With 0.50 m spacing, 0.25 m extra stack allowance, and top and bottom
allowances of 1.00 m and 1.50 m, the tangent-to-tangent height is 12.75 m.

This screen applies to the single-feed shortcut separation with a trayed
shell and a representative overall efficiency no greater than unity. It
requires a positive internal stage count and a finite positive shell height.
The FUG model's package and validity limits also apply. Review any reported
Gilliland extrapolation before using the tray estimate.

Tangent-to-tangent height covers the straight shell. Heads, skirts, external
equipment, and detailed mechanical clearances are outside this scope. Diameter
and hydraulic rating require a qualified internal vapor and liquid load basis
and a selected tray layout.
