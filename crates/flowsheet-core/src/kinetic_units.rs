//! Dimensions of kinetic constants in the SI bases used by the rate solver.

use crate::{Arrhenius, ConcentrationBasis, RateBasis};

/// Exponents of the units used in kinetic expressions. Pressure is kept in Pa
/// to match the partial-pressure and fugacity input bases.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KineticUnits {
    pub mole: f64,
    pub metre: f64,
    pub kilogram: f64,
    pub second: f64,
    pub pascal: f64,
    pub kelvin: f64,
}

impl KineticUnits {
    /// Dimensions of a power-law pre-exponential factor for one direction.
    pub fn power_law(
        basis: ConcentrationBasis,
        rate: RateBasis,
        total_order: f64,
        constant: &Arrhenius,
    ) -> Self {
        let mut units = Self::lhhw_term(basis, total_order);
        units.mole += 1.0;
        units.second = -1.0;
        match rate {
            RateBasis::ReactorVolume => units.metre -= 3.0,
            RateBasis::CatalystMass => units.kilogram -= 1.0,
        }
        if constant.reference_temperature_k.is_none() {
            units.kelvin = -constant.temperature_exponent;
        }
        units
    }

    /// Dimensions of the LHHW kinetic factor's pre-exponential. The driving
    /// and adsorption sums are normalized to dimensionless quantities.
    pub fn lhhw_kinetic(rate: RateBasis, constant: &Arrhenius) -> Self {
        Self::power_law(ConcentrationBasis::MoleFraction, rate, 0.0, constant)
    }

    /// Dimensions of an LHHW driving-force or adsorption constant, whose
    /// product with the basis powers must be dimensionless.
    pub fn lhhw_term(basis: ConcentrationBasis, total_order: f64) -> Self {
        let mut units = Self::default();
        match basis {
            ConcentrationBasis::MolarConcentration => {
                units.mole = -total_order;
                units.metre = 3.0 * total_order;
            }
            ConcentrationBasis::MassConcentration => {
                units.kilogram = -total_order;
                units.metre = 3.0 * total_order;
            }
            ConcentrationBasis::MoleFraction | ConcentrationBasis::MassFraction => {}
            ConcentrationBasis::PartialPressure | ConcentrationBasis::Fugacity => {
                units.pascal = -total_order;
            }
        }
        units
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConcentrationBasis::*;
    use RateBasis::*;

    #[test]
    fn power_law_units_follow_both_bases_and_total_order() {
        // (mol, m, kg, Pa) exponents at total order 2.
        for (basis, volume, catalyst) in [
            (MolarConcentration, [-1., 3., 0., 0.], [-1., 6., -1., 0.]),
            (MassConcentration, [1., 3., -2., 0.], [1., 6., -3., 0.]),
            (MoleFraction, [1., -3., 0., 0.], [1., 0., -1., 0.]),
            (MassFraction, [1., -3., 0., 0.], [1., 0., -1., 0.]),
            (PartialPressure, [1., -3., 0., -2.], [1., 0., -1., -2.]),
            (Fugacity, [1., -3., 0., -2.], [1., 0., -1., -2.]),
        ] {
            for (rate, [mole, metre, kilogram, pascal]) in
                [(ReactorVolume, volume), (CatalystMass, catalyst)]
            {
                assert_eq!(
                    KineticUnits::power_law(basis, rate, 2.0, &Arrhenius::default()),
                    KineticUnits {
                        mole,
                        metre,
                        kilogram,
                        second: -1.0,
                        pascal,
                        kelvin: 0.0
                    }
                );
            }
        }
    }

    #[test]
    fn lhhw_factors_and_temperature_normalization() {
        let mut constant = Arrhenius {
            temperature_exponent: 1.5,
            ..Default::default()
        };
        assert_eq!(
            KineticUnits::lhhw_kinetic(CatalystMass, &constant),
            KineticUnits {
                mole: 1.0,
                kilogram: -1.0,
                second: -1.0,
                kelvin: -1.5,
                ..Default::default()
            }
        );
        constant.reference_temperature_k = Some(298.15);
        assert_eq!(
            KineticUnits::lhhw_kinetic(ReactorVolume, &constant),
            KineticUnits {
                mole: 1.0,
                metre: -3.0,
                second: -1.0,
                ..Default::default()
            }
        );
        assert_eq!(
            KineticUnits::lhhw_term(MolarConcentration, 0.5),
            KineticUnits {
                mole: -0.5,
                metre: 1.5,
                ..Default::default()
            }
        );
        assert_eq!(
            KineticUnits::lhhw_term(Fugacity, -2.0),
            KineticUnits {
                pascal: 2.0,
                ..Default::default()
            }
        );
    }
}
