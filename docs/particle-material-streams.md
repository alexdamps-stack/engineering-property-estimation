# Particle feeds and material streams

Set **Feed material** to **Particles** in the feed inspector. Enter the free
carrier flow and composition when present. A zero carrier flow skips the
carrier flash. Each named particle population has its own temperature and
supports either bulk mass with unknown size or one mesh shared by its dry
constituents. The mesh contains consecutive, strictly increasing edges in
metres. Each dry constituent supplies a nonnegative mass rate for every class.
The displayed dry mass fraction of a class is its summed constituent mass
divided by the total dry mass. The distribution is undefined at zero dry mass.

Enter retained liquid as a mass rate for each component on the selected fluid
package roster. The retained inventory is additional to the free carrier.
Enter only free material in the carrier specification. The engine converts the
retained inventory to mole fractions using the package's component molar masses
and evaluates it at the population temperature and feed pressure. The result
must be liquid at those conditions. The report carries the package's validity
assessment and rejects extrapolated states. The stream and Product inspectors show
the two inventories and their energy flows.

## Dry properties and enthalpy

The package's independent dry property operation evaluates an embedded
Shomate fit or a project-specified constant heat capacity. A project record
requires a source and a temperature interval that includes 298.15 K. It can
also supply density and standard formation enthalpy. The engine reports these
as unavailable when the record lacks them. The embedded `calcium_oxide`
record covers 298–3200 K at standard pressure. Dry enthalpy uses a
pressure-independent sensible model and is zero for each pure solid at
298.15 K and 1 bar. The coefficients and molecular mass are from the
[NIST Chemistry WebBook, SRD 69, Chase (1998)](https://webbook.nist.gov/cgi/cbook.cgi?ID=C1305788&Mask=7#Thermo-Condensed).
The compilation notice is retained in [the data index](../data/README.md).

Free and retained fluid use the selected package's enthalpy with pure ideal-gas
zeros at 298.15 K and 1 bar. The total enthalpy flow sums the free carrier
enthalpy flow, retained liquid enthalpy flow, and dry sensible enthalpy flow.
Standard formation enthalpies are separate from this sensible stream enthalpy.
The [calcium stages](../examples/stress-tests/calcium-looping.md#explicit-solids-circuit)
account for formation enthalpy through reaction generation and standard heat.
The feed specification transfers no material between the three inventories.

## Mixers, splitters and recycles

A Mixer adds dry class mass rates by population name and constituent. Flowing
streams with the same population name must use identical mesh edges or the
same bulk basis. A constituent with positive flow in several inlets must use
the same dry property specification. Different population names remain
separate. No size remapping or extrapolation of particle tails is performed.

The Mixer closes free-carrier enthalpy by a pressure–enthalpy flash. Each named
population separately closes its incoming dry sensible and retained-liquid
enthalpy at a common population temperature. Retained liquid uses the mixer
outlet pressure and must remain liquid within the package's evaluable domain.
The model assumes no heat transfer between the free carrier and the populations,
or between differently named populations. Pressure-independent dry-only
streams can mix without a fluid state or a pressure specification.

A Splitter applies its flow fraction to the free carrier, each dry class and
each retained-liquid component. An endpoint with zero particle mass keeps the
mesh and has an undefined distribution. Recycle blocks pass the whole inventory.
Automatic tears at a Mixer or the Carbonator's solids-return inlet start empty.
The solver compares each class and retained-liquid mass rate, as well as thermal
state and enthalpy, before accepting closure.

The Balance inspector reports signed dry-class and retained-liquid mass residuals
in addition to the free-fluid component and total energy residuals. The Total
molar flow solve operates on free fluid. Other units that require free fluid
reject flowing particles or retained liquid. The existing calcium-loop unit
retains its internal solids circuit.

## Specified solids separator and screen

Choose **Solids → Solids separator** for one dry mass recovery applied to
every constituent and class. The **solids** outlet receives that fraction.
The **fluid** outlet receives the remaining particles and all free carrier.
A feed population can use a size mesh or bulk mass with unknown size.

Choose **Solids → Screen** to enter one oversize recovery per inlet size bin.
Enter the grades in increasing size order. Each flowing dry population must
have the same inlet mesh. The **oversize** outlet receives each specified
fraction of its class mass. The **undersize** outlet receives the rest and
all free carrier.

Both operations preserve temperature, pressure and size edges. Retained
liquid follows the dry mass split of its own population. A population with
zero dry mass sends all its retained liquid to the outlet carrying the free
carrier. The unit results show feed and both outlet distributions, plus overall
and constituent dry mass recovery to the solids or oversize outlet. A stream
with zero dry mass has an undefined distribution. Recovery is undefined when
the corresponding feed dry mass is zero.

The [locked three-bin reference](../validation/solids/references/README.md)
checks each outlet class mass and PSD at 60% coarse recovery, then repeats
with a finer feed at 40% recovery. The source supplies only the bin order.
The saved-project acceptance test uses illustrative size edges.
