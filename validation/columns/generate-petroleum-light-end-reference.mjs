// Analytical two-step TBP reference on standard-liquid-equivalent volume.
// The light-end inputs are independent NIST WebBook values (see the source
// extract). The two synthetic pseudo cuts have equal volume and 40 K spans.
const ethaneVolume = 0.20 / 11837.2442;
const propaneVolume = 0.30 / 11490.6493;
const tailVolume = 0.50 * 0.00015;
const totalVolume = ethaneVolume + propaneVolume + tailVolume;
const firstStep = 100 * ethaneVolume / totalVolume;
const secondStep = 100 * (ethaneVolume + propaneVolume) / totalVolume;
// Equal volumes over adjacent intervals [340,380] and [380,420] K
// give a single straight line over the pseudo-component volume.
const tail = percent => 340 + 80 * (percent - secondStep) / (100 - secondStep);
const tbp = [0, 5, 10, 15, 20, 30, 40, 50, 70, 90, 95, 100].map(percent => [
    percent,
    percent <= firstStep ? 184.568588 : percent <= secondStep ? 231.036248 : tail(percent),
]);
console.log(JSON.stringify({ firstStep, secondStep, tbp }, null, 2));
