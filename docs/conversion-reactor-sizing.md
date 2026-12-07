# Conversion reactor vessel sizing

In the Conversion reactor inspector, choose **Actual inlet** or **Actual outlet**
under **Specifications → FEL vessel sizing**. Enter a nominal residence time and
optionally a fill fraction. Solve the flowsheet, then open **Results → FEL
volume estimate**. The project saves the sizing inputs and the solve records
the selected reference, temperature and absolute pressure, volumetric flow,
property method and validity, and estimated volumes.

The working volume in m³ is the specified time in seconds multiplied by the
actual reference flow in m³/s. Actual inlet defines an inlet-based space time.
Actual outlet instead uses the effluent conditions as the representative
inventory basis, for example when treating a vessel as well mixed for this
estimate. For a varying volumetric flow, either estimate gives a nominal time
on its stated basis. Equating space time with an actual mean residence time
requires additional assumptions about flow and dispersion. [Fogler, *Elements
of Chemical Reaction Engineering*, Ch. 2, Space Time](https://public.websites.umich.edu/~elements/7e/02chap/summary.html)
and [Ch. 16, §16.3.2](https://public.websites.umich.edu/~elements/5e/16chap/Fogler_Web_Ch16.pdf#page=13).

A fill fraction is the working volume divided by gross internal vessel
volume. With a specified fraction in (0, 1], gross volume equals working
volume divided by the fraction. With that input blank, only working volume is
reported. Use a finite, positive residence time from a stated design basis
such as process experience, testing, or a separately qualified kinetic design.

The reference must be a flowing, single-phase material stream at the solved
conditions. Vapor and supercritical fluid use the active package's phase molar
volume. Liquid uses the package's engineering liquid density at the selected
composition, temperature and pressure. An unavailable or out-of-domain
property, a missing state, and multiphase flow each yield a sizing diagnostic.
Sizing runs after the material and energy solve, so these diagnostics leave the
process results available.

The screen estimates continuous fluid inventory for FEL-1/FEL-2. The conversion
reactor imposes the specified conversion algebraically. The reported inventory
requires separate verification of reaction kinetics and achieved conversion,
mixing and residence-time distribution, heat transfer, and mechanical design.
