# Quick start

## Open Basic balance

Choose Basic balance from Examples. Open Balance Table and look for Overall mass · Closed and Overall energy · Closed. Open Mass Sankey and Energy Sankey to see the calculated flows.

## Draw a new balance

Choose New. If asked to save changes to the example, choose Discard. In the Diagram palette, choose Add source, Add process block, then Add sink.

Under Connect, choose Source 1 in From and Process block 2 in To. Choose Add material flow. In the inspector, set Mass to Fixed rate and enter 3600 kg/h in Mass rate (1 kg/s if using SI).

Under Connect, choose Process block 2 in From and Sink 3 in To. Choose Add material flow. Set Mass to Remainder so the outlet carries the inlet mass. Check for Overall mass · Closed in Balance Table.

## Track energy and export

Choose Block Flow. In the Diagram palette, enable Track energy and enter Example basis in Material energy reference. Select Flow 1 on the diagram. In its inspector, set Energy to Fixed rate and enter 10 kW in Energy rate (10000 W if using SI). Select Flow 2 and set Energy to Remainder.

Open Balance Table and check for Overall mass · Closed and Overall energy · Closed. Choose Export CSV to save the balance table. In Mass Sankey or Energy Sankey, choose Export SVG from File to save that chart. Choose Save to keep the project.
