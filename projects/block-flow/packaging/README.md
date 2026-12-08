# Block Flow & Sankey

Block Flow & Sankey is a standalone editor for steady-state block diagrams,
mass and energy balances, and Sankey charts.

## Windows 10 or later (x64)

Run the installer and open **Block Flow and Sankey** from the Start menu.
For a document saved with the .blockflow extension, choose **Open with**
and select Block Flow and Sankey. The app also opens .balance.json files
from its **Open** command.

Uninstall **Block Flow and Sankey** from Windows installed apps or from
the app's Start menu group.

## Ubuntu 24.04 or later (x64)

Extract the archive on a desktop system and run the launcher from the extracted
directory. It accepts an optional path to a .blockflow or .balance.json document.

    ./block-flow
    ./block-flow "/path/to/project.blockflow"

The launcher needs a graphical desktop with Mesa or a vendor graphics driver,
and X11 or Wayland. The desktop file picker uses the system desktop portal.
Ubuntu Desktop provides these components.

## First balance

Open **Help → Quick start** for an offline walkthrough of the Basic balance
example and a new diagram. A copy is also included as `quick-start.md`.

Choose **Examples → Basic balance** or use **New** and add blocks and flows
from the diagram palette. The **Balance Table** shows rates, discrepancies
and missing inputs. **Mass Sankey** and **Energy Sankey** show the calculated
transfers. Choose **Export SVG** on a closed chart or **Export CSV** for the
balance table. **Save** creates a document that can be reopened in Block Flow.

The app's built-in examples and bundled property data are available offline.

## Build and verification

The [Block Flow distribution workflow](https://github.com/alexdamps-stack/engineering-property-estimation/actions/workflows/block-flow-distribution.yml)
uploads its installer, archive and smoke reports as GitHub Actions artifacts.
Each run builds the standalone binary with the locked `dist` profile.
From the repository root on the build platform, use
`./projects/block-flow/packaging/windows/build-block-flow.ps1` with Inno Setup 6,
or `bash projects/block-flow/packaging/ubuntu/build-block-flow.sh` with Python 3.

Windows CI installs for the current user, validates the launcher and
document association, blocks outbound access for the installed executable,
and verifies that uninstallation removes its files and registration.
Ubuntu CI exercises the archive in an Ubuntu 24.04 runtime container with
network access disabled and no Cargo or simulator. The desktop smoke test
opens Quick start and drives the application's public controls and native file pickers through
New, Draw, Balance, Export, Save and Open. The balance contains a methane
TP flash and the smoke test checks the closed balance and exports.

Both platforms time balance evaluation plus mass and energy Sankey layout
for the same fixed-rate 100-block, 300-link document. The median of five
warmed measurements must be strictly under 1,000 ms on each platform.
The installed or extracted launcher reports all five samples when run as
`--performance-check <report-file>`.
