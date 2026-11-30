import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const fixtureUrl = new URL('./finned-bundle-v1.json', import.meta.url);
const fixture = JSON.parse(readFileSync(fixtureUrl, 'utf8'));
assert.equal(fixture.schema_version, 1);

// Idealized annular surfaces on a uniform inline bank. McIlwain Fig. 7.17
// and Eq. 7.11 give the corresponding projected tube/fin blockage basis.
function areas(geometry, finsPerM) {
  const rootDiameter = geometry.fin_root_diameter_m;
  const tipDiameter = geometry.fin_tip_diameter_m;
  const thickness = geometry.mean_fin_thickness_m;
  const tubesPerRow = geometry.tubes_per_row;
  const tubeLength = geometry.tube_length_m;
  const totalTubeLength = tubeLength * tubesPerRow * geometry.tube_rows;
  const finFraction = finsPerM * thickness;
  const finFaceArea = Math.PI * (tipDiameter ** 2 - rootDiameter ** 2) / 4;
  const finTipArea = Math.PI * tipDiameter * thickness;
  const tubeArea = Math.PI * geometry.tube_od_m * (1 - finFraction) * totalTubeLength;
  const finArea = (2 * finFaceArea + finTipArea) * finsPerM * totalTubeLength;
  const blockedWidth = geometry.tube_od_m * (1 - finFraction) + tipDiameter * finFraction;
  return {
    exteriorM2: tubeArea + finArea,
    projectedMinimumM2: (geometry.transverse_pitch_m - blockedWidth) * tubesPerRow * tubeLength,
  };
}

const { geometry, bundles } = fixture.inline_g_fins;
for (const bundle of bundles) {
  const { exteriorM2, projectedMinimumM2 } = areas(geometry, bundle.fins_per_m);
  // Compare to the displayed precision in Table 3.8.
  assert.equal(Number(exteriorM2.toFixed(2)), bundle.published_exterior_area_m2);

  // From McIlwain Eq. 3.23. Use the core tapping points and minimum-area
  // velocity basis. Installation losses to the fan rating boundaries vary.
  const rows = bundle.observations.map(([, re, reUncertainty, friction, fUncertainty, j, jUncertainty]) => ({
    re,
    reUncertainty,
    coreK: geometry.tube_rows * friction,
    kUncertainty: geometry.tube_rows * fUncertainty,
    j,
    jUncertainty,
  }));
  const low = rows[0];
  const high = rows.at(-1);
  assert.ok(low.re + low.reUncertainty < high.re - high.reUncertainty);
  assert.ok(low.coreK - low.kUncertainty > high.coreK + high.kUncertainty);
  assert.ok(low.j - low.jUncertainty > high.j + high.jUncertainty);
  console.log(
    `Inline bundle ${bundle.bundle_id}: ${exteriorM2.toFixed(5)} m² exterior, ` +
    `${projectedMinimumM2.toFixed(6)} m² projected minimum. ` +
    `Core K falls from ${low.coreK.toFixed(3)} to ${high.coreK.toFixed(3)} across the measured span.`,
  );
}
