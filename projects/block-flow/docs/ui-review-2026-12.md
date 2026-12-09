# UI review findings, December 2026

Status: **open**. These findings come from a design review of the standalone
Block Flow & Sankey app on 9 December 2026 (main at `7d83f280`, packaged Ubuntu
build from the distribution run at `6f58efe9`). The project keeps its findings
here rather than in the simulator's issue tracker. When a finding is fixed,
mark it **Done** with the pull request number, or move it to the development
plan.

Code paths beginning with `block-balance/` or `block-balance-desktop/` are
relative to `projects/block-flow/crates/`.

## Summary

The app opened all 14 future-fuels, terminals and pipelines cases, and their
tracked balances closed on the workbook bases. The offline Quick start, stage
projection, keyboard context menus and format migration worked. The most
consequential gaps are in reporting: F04 labels carbon rates as ordinary mass,
and mass-only cases emit zero-valued energy balances. Dense Sankeys, and a
handoff made of exported files alone, also make it harder to trace a rate back
to its stream and assumptions.

| ID | Area | Severity | Effort | Status |
|---|---|---|---|---|
| BF-01 | Tracked mass basis (F04 carbon) | Bug | L | Open |
| BF-02 | Energy results with tracking off | Bug | S | Open |
| BF-03 | CSV encoding in Excel | Bug | S | Open |
| BF-04 | Thin ribbons in printable Sankeys | Accessibility | M | Open |
| BF-05 | Balance Table layout | Consistency | M | Open |
| BF-06 | Example discovery and provenance | Enhancement | L | Open |
| BF-07 | Sankey names and finder | Enhancement | M | Open |
| BF-08 | Docked Quick start | Enhancement | M | Open |

Effort: S under a day, M a few days, L needs a document-model or format change.

## Bugs

### BF-01 Tracked mass basis is lost (F04 carbon reads as total mass)

**Evidence.** `examples/future-fuels/README.md:11` distinguishes 475.6356 kg C/h
in the jet cut from 562.122 kg/h of product. The app shows `kg/h · Closed` on
the chart and `Mass (kg/h)` in the grid, the SVG says `475.6356 kg/h`, and the
CSV records `Mass,kg/h`. `block-balance/src/document.rs:274` stores an energy
reference and display units but no tracked mass basis. `block-balance/src/chart.rs:145`
and `block-balance/src/balance.rs:584` take the unit from the generic mass
conversion.

**Impact.** An engineer reading the chart or an attachment alone can take
elemental carbon for total product mass.

**Change.** Persist a tracked mass basis and show it beside the quantity and
unit throughout the app and exports.

**Acceptance criteria**
- F04 identifies carbon and reports the jet cut as 475.6356 kg C/h at full export precision.
- Switching units keeps the carbon qualifier and converts the magnitude.
- Older and ordinary material balances still read as total mass.

### BF-02 Energy results appear when energy tracking is off

**Evidence.** With Track energy off in T02, the Balance Table lists
`Energy · No flows` and `0 kW` on each process block, and the CSV writes plant
and block energy rows with zero inlet, outlet and residual.
`block-balance/src/balance.rs:879` supplies not-applicable energy rates,
`balance.rs:1382` sums them as an empty balance, and `balance.rs:584` still
serializes the totals. `block-balance-desktop/src/app.rs:909` and `:976` render
energy balances unconditionally.

**Impact.** Results can be cited as evidence of zero energy transfer when energy
was never evaluated.

**Change.** Represent "energy tracking off" explicitly in the table and in export
consumers.

**Acceptance criteria**
- T02 shows no numeric energy results while tracking is off.
- The CSV omits disabled results, or records an explicit disabled status with empty numeric fields.
- With tracking on, incomplete, known-zero and disabled remain distinguishable.

### BF-03 CSV export is garbled when opened directly in Excel

**Evidence.** F04 and P05 CSVs begin with the ASCII header `type,id` and contain
UTF-8 names such as CO₂. `block-balance-desktop/src/app.rs:395` selects the
delimiter and decimal format and `:413` writes the bytes without an encoding
marker. The simulator solved the same problem with a UTF-8 BOM in
`crates/thermo-desktop/src/panels/stream_table.rs:35` (simulator issue #548).
The bytes were inspected; Excel itself was not rerun.

**Impact.** Opening the CSV directly in Windows Excel can garble species and
equipment names.

**Change.** Use the simulator's UTF-8 marker for the spreadsheet-oriented export,
and keep a documented raw UTF-8 option for scripts.

**Acceptance criteria**
- An F04 export opened directly in Windows Excel shows CO₂ correctly.
- Decimal-comma values in the localized export open as numeric cells.
- A machine-readable export stays parseable at full precision with the existing columns.

## Accessibility

### BF-04 Small flows can't be traced in printed or exported Sankeys

**Evidence.** At Fit, the T03 Energy Sankey shows detached-looking H and ME tags
on nearly invisible paths beside the dominant 58.333 MW ribbon, and the 100 kW
storage duty is especially hard to follow. `block-balance-desktop/src/sankey.rs:697`
draws a guide only after selection and `:719` paints category tags at raw
midpoints. `block-balance/src/chart.rs:602` exports proportional strokes and
fixed tags without guides, and `:485` gives the flow key without endpoint tags.
This is the static-output gap left after #438.

**Impact.** A reader of the SVG or a monochrome print can read the legend and
still be unable to find the route of a small but important duty.

**Change.** Add a print-safe trace for sub-pixel flows, tied to the rate key with
endpoint tags.

**Acceptance criteria**
- T03's 100 kW heat leak can be traced from the utility to the storage tank at Fit and in monochrome SVG.
- Ribbon widths stay proportional.
- Tags or leaders stay distinguishable where routes cross, and the key gives signed rates and endpoints.

## Consistency

### BF-05 Balance Table wastes space on drawing tools

**Evidence.** On P04 at 1240 × 770, the full Diagram palette and an empty Details
pane stay visible while the first flow rows sit below the fold.
`block-balance-desktop/src/app.rs:1254` uses the non-Sankey condition for both
side panels, and `:1371` puts all results in one two-axis scroll area. The
simulator gives results a Review layout and keeps quantity and unit columns in
view while scrolling (`docs/flowsheet-and-ui.md:133` and `:197`).

**Impact.** Reviewing a long balance at high interface scale spends space on
drawing tools and loses column context while comparing rates.

**Change.** Give the Balance Table a review layout with diagram tools hidden by
default, and keep the header and identity column visible while scrolling.

**Acceptance criteria**
- P04 opens on results with diagram tools out of the way, and returning to Block Flow restores the editing layout.
- At 200 %, a long flow name stays associated with its quantity and units while scrolling.
- Existing links still open the corresponding item in Block Flow.

## Enhancements

### BF-06 Example discovery and provenance

**Evidence.** `examples/future-fuels/README.md:4` links the source workbook and
drawings, and `:23` explains energy and recycle assumptions, but
`packaging/stage.py:17` ships only the installation README and guide, with no
future-fuels catalog. `block-balance-desktop/src/app/commands.rs:272` lists the
built-in examples. Export defaults (`app.rs:383`) are generic, and the SVG title
(`block-balance/src/chart.rs:460`) names only the quantity and unit. T02's
14-hour average basis and its relation to P04's instantaneous loading basis are
explained only in the README.

**Impact.** Installed users may miss the examples, and recipients of a copied
project or chart must reconstruct its baseline and assumptions.

**Change.** Offer a discoverable future-fuels catalog with case notes, and carry
the case ID and basis into handoff artifacts.

**Acceptance criteria**
- The packaged app or its first-run README leads to the 14 documented cases.
- T02 and P04 each state their time basis and the matching workbook case.
- A copied project and its CSV and SVG keep the case identification.
- Curated copies open as current-format examples, with a separate legacy fixture for migration.

### BF-07 Truncated Sankey names and an unfiltered finder

**Evidence.** At Fit, F04 shows `R-402 Fisch…`, `R-403 Produ…` and `OUT-01 Carb…`,
and F02 clips most block names. `block-balance/src/chart.rs:226` and `:807`
shorten names in chart coordinates, so zoom only enlarges the ellipsis. Full
names appear in SVG block records and in the in-app finder, which is an
unfiltered scroll menu (`block-balance-desktop/src/sankey.rs:241`). This is the
long-label part of #438 that the new examples expose.

**Impact.** Similar operations and endpoints are hard to tell apart without
inspecting each block.

**Change.** Keep legible tags at Fit, reveal full names when there is room, and
add text filtering to the finder.

**Acceptance criteria**
- F04 endpoints can be told apart by tag at Fit.
- Zoom or selection reveals the full name without leaving the chart.
- Typing a tag or name fragment filters the finder and reveals the chosen item.
- The SVG keeps full names in its records and ties each to a legible chart tag.

### BF-08 Quick start can't stay open while following it

**Evidence.** The packaged Quick start opens correctly with exact control names,
but `block-balance-desktop/src/app/quick_start.rs:14` shows it as a modal whose
only action is Close guide (`:39`). The drawing and export steps in
`docs/quick-start.md:9` must therefore be followed after closing it.

**Impact.** First-time users must remember the steps or reopen the guide
repeatedly.

**Change.** Offer a docked or modeless guide that stays available while working.

**Acceptance criteria**
- The user can draw and enter the example inputs with the relevant step visible.
- Reopening Help keeps the reading position.
- Keyboard focus can move between the guide and the diagram and returns predictably on close.

## Bigger ideas

- **Linked chart and balance review.** Keep the selected ribbon, boundary totals
  and diagnostics in one view. Selecting a flow or stage would scroll its rows
  into view, with the same signed rates and units in both places.
- **Case summary.** Carry the workbook case ID, scope, time basis, mass basis,
  caloric reference and fixed baseline inputs with the document, so anyone
  opening the case, a migrated copy or an export can see what the source
  workbook supplies and what Block Flow evaluates.

## Checked and fine

- The published Ubuntu archive launched; Help → Quick start opened; F01–F05,
  T01–T04 and P01–P05 opened, with all 14 Mass Sankeys and Balance Tables and the
  five Energy Sankeys visited.
- The core example test checked all 14 benchmark rates, closure, export
  generation and the F02 and F03 return paths. A desktop AccessKit probe produced
  14 CSVs and 19 parseable SVGs and confirmed one SVG balance record per stage in
  either projection. Collapsing the F01 stage hid its internal link while the
  stage details still showed closed mass and energy.
- Regression tests passed for the blank-project guide, Help focus return,
  keyboard and AccessKit context menus, Ctrl+K placement and view commands, stage
  collapse and expand, stage diagnostics, selected-stage use at 200 %, localized
  typed units, and unknown-versus-zero Sankey totals.
- Format-5 examples showed the format-8 notice without becoming dirty. Save as
  copy left a format-7 original unchanged, wrote a valid format-8 copy, and the
  copy reopened without a notice. Native file-picker exports and the migration
  copy are recorded in the published Windows and Ubuntu smoke runs; locally,
  Windows application control blocked the installer and the Ubuntu fallback
  picker did not complete its save step.
