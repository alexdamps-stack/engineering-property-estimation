#!/usr/bin/env python3
"""Compare A4/A10 potential derivatives with B1/B12 at one synthetic state."""

from decimal import Decimal as D, localcontext


def main():
    with localcontext() as context:
        context.prec = 50
        pi = D("3.1415926535897932384626433832795028841971693993751")
        t = D("323.15")
        n = list(map(D, (".55", ".18", ".05", ".08", ".02", ".07", ".05")))
        charges = (0, 0, 0, 1, 2, -1, -1)
        molar_masses = [D(".01802"), D(".06108")]
        dielectric = [
            D(78) + D(30500) * (1 / t - 1 / D(298)),
            D(33) + D(14500) * (1 / t - 1 / D(298)),
        ]
        densities = [D(1005) - D(".21") * t, D(1090) - D(".31") * t]
        molar_volumes = [mass / rho for mass, rho in zip(molar_masses, densities)]
        ion_inventory = sum(moles * z**2 for moles, z in zip(n, charges)) / 2
        closest_approach = D("14.9")
        born_prefactor_k = D(27850)

        def solvent(n_mea):
            water, mea = n[0], n_mea
            masses = [water * molar_masses[0], mea * molar_masses[1]]
            volume = water * molar_volumes[0] + mea * molar_volumes[1]
            epsilon = sum(m * e for m, e in zip(masses, dielectric)) / sum(masses)
            length = D("1.602e-19") ** 2 / (
                4 * pi * D("8.854e-12") * epsilon * D("1.381e-23") * t
            )
            a_x = (2 * pi * D("6.022137e23") * (water + mea) / volume).sqrt() * length * length.sqrt() / 3
            return epsilon, a_x

        def extensive_terms(n_mea):
            epsilon, a_x = solvent(n_mea)
            total = sum(n) + n_mea - n[1]
            strength = ion_inventory / total
            factor = 1 + closest_approach * strength.sqrt()
            pdh = -4 * a_x * ion_inventory * factor.ln() / closest_approach
            born = born_prefactor_k * 2 * ion_inventory * (1 / epsilon - 1 / dielectric[0]) / t
            return pdh, born

        _, a_x = solvent(n[1])
        strength = ion_inventory / sum(n)
        # B12 evaluated for a neutral solvent and B1's omitted Born contribution.
        b12 = 2 * a_x * strength * strength.sqrt() / (1 + closest_approach * strength.sqrt())
        step = D("1e-14")
        low = extensive_terms(n[1] - step)
        high = extensive_terms(n[1] + step)
        a4_derivative, a10_derivative = [(b - a) / (2 * step) for a, b in zip(low, high)]
        ax_low, ax_high = solvent(n[1] - step)[1], solvent(n[1] + step)[1]
        expected_chain_term = extensive_terms(n[1])[0] / a_x * (ax_high - ax_low) / (2 * step)
        assert abs(a4_derivative - b12 - expected_chain_term) < D("1e-24")
        assert abs(a4_derivative - b12) > D("0.1")
        assert abs(a10_derivative) > D("0.1")
        print(f"PDH MEA ln(gamma): A4 derivative {a4_derivative:+.9f}, B12 {b12:+.9f}")
        print(f"Born MEA ln(gamma): A10 derivative {a10_derivative:+.9f}, B1 zero")
        for denominator in (800, 8):
            prefactor = D("1.602e-19") ** 2 / (
                denominator * pi * D("8.854e-12") * D("3e-10") * D("1.381e-23")
            )
            print(f"3 angstrom radius in SI, denominator {denominator} pi: {prefactor:.3f} K")


if __name__ == "__main__":
    main()
