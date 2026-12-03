// Tsai (2010), Table B.9, pp. 324–325, SRP 0617, baseline, packing configuration 1.
// Liquid load [m³/(m²·h)], gas F-factor [Pa½], air inlet, liquid inlet,
// and air outlet temperatures [°C], measured pressure gradient [Pa/m], hold-up [%].
const measurements = [
  [0, 0.532, 24.5, 25.2, 25.1, 9.7, 0],
  [0, 1.067, 24.5, 24.6, 25.0, 34.6, 0],
  [0, 1.783, 25.2, 25.0, 24.9, 92.4, 0],
  [0, 2.849, 28.0, 25.1, 25.3, 222.2, 0],
  [0, 3.914, 32.4, 24.9, 25.7, 396.9, 0],
  [24.45, 0.530, 27.0, 27.2, 27.0, 13.7, 6.17],
  [24.44, 1.065, 27.4, 27.7, 27.2, 45.9, 6.25],
  [24.44, 1.775, 29.0, 28.2, 27.5, 122.9, 6.50],
  [24.43, 2.126, 29.7, 28.1, 27.5, 175.9, 6.68],
  [24.46, 2.483, 31.0, 28.6, 27.4, 239.9, 6.85],
  [24.43, 2.838, 32.3, 28.5, 27.5, 421.7, 7.74],
  [24.44, 3.194, 34.7, 28.5, 27.4, 946.8, 10.31],
  [24.46, 3.197, 31.0, 24.6, 26.0, 1016.8, 10.83],
];

const voidFraction = 0.95;
const corrugationAngle = Math.PI / 4;
const channelSideM = 0.017;
const nominalPressurePa = 101325;
const airGasConstant = 287.05; // J/(kg K)

console.log('| L (m³/m²·h) | F_G (Pa½) | Air in (°C) | Water in (°C) | Air out (°C) | h_L (%) | Measured (Pa/m) | Calculated (Pa/m) | Error (%) |');
console.log('|---:|---:|---:|---:|---:|---:|---:|---:|---:|');
for (const [liquidLoad, gasFactor, airInC, liquidInC, airOutC, measuredGradient, holdupPercent] of measurements) {
  const airTemperatureK = 273.15 + (airInC + airOutC) / 2;
  const airDensity = nominalPressurePa / (airGasConstant * airTemperatureK);
  const airViscosity = 1.716e-5 * (airTemperatureK / 273) ** 1.5 * (273 + 111) / (airTemperatureK + 111);

  // Rocha, Bravo and Fair (1993), Eqs. 20–23 and 29, with measured hold-up.
  const superficialVelocity = gasFactor / Math.sqrt(airDensity);
  const channelVelocity = superficialVelocity / (voidFraction * Math.sin(corrugationAngle));
  const reynolds = airDensity * channelVelocity * channelSideM / airViscosity;
  const dryGradient = (0.177 + 88.774 / reynolds) * airDensity * channelVelocity ** 2 / channelSideM;
  const holdupFactor = 1 - (0.614 + 71.35 * channelSideM) * holdupPercent / 100;
  const calculatedGradient = dryGradient / holdupFactor ** 5;
  const errorPercent = 100 * (calculatedGradient / measuredGradient - 1);

  const columns = [
    liquidLoad.toFixed(2), gasFactor.toFixed(3), airInC.toFixed(1), liquidInC.toFixed(1),
    airOutC.toFixed(1), holdupPercent.toFixed(2), measuredGradient.toFixed(1),
    calculatedGradient.toFixed(1), errorPercent.toFixed(1),
  ];
  console.log(`| ${columns.join(' | ')} |`);
}
