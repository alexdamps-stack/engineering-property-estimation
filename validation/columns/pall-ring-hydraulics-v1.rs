//! Measured hydraulic comparisons for 50 mm metal Pall rings (#241).
//! See `pall-ring-hydraulics-v1.md` for source pages and digitization.

// Build the production hydraulic module directly so this comparison can
// run with rustc and the standard library alone.
#[cfg(test)]
#[path = "."]
mod units {
    #[path = "../../crates/flowsheet-core/src/units/columns"]
    pub mod columns {
        #[allow(dead_code)] // This harness links only the hydraulic consumers.
        mod packing_data;

        use packing_data::{
            FilmProperties, Packing, StichlmairBed, billet_schultes_pressure_drop_pa_m,
            flooding_fraction, robbins_pressure_drop_pa_m,
        };

        const PACKING: Packing = Packing::MetalPallRing50;

        fn film(flux: f64, density: f64, viscosity: f64) -> FilmProperties {
            FilmProperties {
                mass_flux_kg_m2_s: flux,
                density_kg_m3: density,
                viscosity_pa_s: viscosity,
            }
        }

        fn with_error(predicted: f64, measured: f64) -> String {
            assert!(predicted.is_finite() && predicted > 0.0);
            format!(
                "{predicted:.3} ({:+.0}%)",
                100.0 * (predicted / measured - 1.0)
            )
        }

        #[test]
        fn fri_pressure_drop_through_loading() {
            // Schultes (2002), Fig. 5, cross markers. (F_V in sqrt(Pa), mbar/m).
            let points = [
                (0.25_f64, 0.070),
                (0.49, 0.345),
                (0.73, 0.552),
                (0.97, 0.756),
                (1.44, 1.87),
                (1.82, 4.34),
                (2.18, 10.0),
            ];
            let pressure_pa = 165_000.0;
            let diameter_m = 1.22;
            let gas_density = 5.44_f64;
            println!(
                "F_V | measured Pa/m | Robbins | Billet–Schultes | Stichlmair | G/G_flood (Kister–Gill, Stichlmair)"
            );
            for (f_v, drop_mbar_m) in points {
                let flux = f_v * gas_density.sqrt();
                let gas = film(flux, gas_density, 8.33e-6);
                let liquid = film(flux, 658.0, 2.48e-4);
                let measured = drop_mbar_m * 100.0;
                let bed = StichlmairBed::new(PACKING, gas, &liquid).unwrap();
                let stichlmair_fraction = bed.flooding_fraction().unwrap();
                let kister_gill_fraction =
                    flooding_fraction(&PACKING.data(), &gas, &liquid, pressure_pa).unwrap();
                let billet = if stichlmair_fraction <= 0.70 {
                    let drop = billet_schultes_pressure_drop_pa_m(
                        PACKING.billet_schultes_data(),
                        &gas,
                        &liquid,
                        diameter_m,
                    )
                    .unwrap();
                    with_error(drop, measured)
                } else {
                    "pre-loading guard".to_owned()
                };
                let robbins =
                    robbins_pressure_drop_pa_m(&PACKING.data(), &gas, &liquid, pressure_pa)
                        .unwrap();
                let stichlmair = bed
                    .irrigated_hydraulics()
                    .map_or_else(|error| error, |(drop, _)| with_error(drop, measured));
                println!(
                    "{f_v:.2} | {measured:.1} | {} | {billet} | {stichlmair} | {kister_gill_fraction:.3}, {stichlmair_fraction:.3}",
                    with_error(robbins, measured),
                );
            }
        }

        #[test]
        fn billet_measured_flood_capacity() {
            // Billet (1967) measurements replotted in Maćkowiak (2010), Fig. 2-4b.
            // (p [Pa], rho_V, rho_L [kg/m³], mu_V, mu_L [Pa s], F*_V,flood [m/s],
            //  X_flood for the alternative liquid load if the chart and L/V disagree).
            let cases = [
                (160_000.0, 4.74_f64, 682.9, 8.33e-6, 2.85e-4, 0.092, None),
                (
                    1_160_000.0,
                    32.2,
                    477.0,
                    9.62e-6,
                    8.3e-5,
                    0.073,
                    Some(0.233),
                ),
            ];
            println!(
                "p (bar) | liquid flux | observed gas flux | Kister–Gill gas flux | Stichlmair gas flux"
            );
            for (pressure_pa, rho_g, rho_l, mu_g, mu_l, normalized_flood, chart_x) in cases {
                let measured_flux = normalized_flood * (rho_g * (rho_l - rho_g)).sqrt();
                let gas = film(measured_flux, rho_g, mu_g);
                let chart_ratio = chart_x.map(|x| x / (rho_g / rho_l).sqrt());
                for ratio in [1.0].into_iter().chain(chart_ratio) {
                    let liquid = film(measured_flux * ratio, rho_l, mu_l);
                    let bed = StichlmairBed::new(PACKING, gas, &liquid).unwrap();
                    let stichlmair = measured_flux / bed.flooding_fraction().unwrap();
                    let kister_gill =
                        flooding_fraction(&PACKING.data(), &gas, &liquid, pressure_pa);
                    let capacity = if pressure_pa > 300_000.0 {
                        assert!(kister_gill.unwrap_err().contains("3 bar absolute"));
                        assert!(
                            robbins_pressure_drop_pa_m(&PACKING.data(), &gas, &liquid, pressure_pa)
                                .unwrap_err()
                                .contains("3 bar absolute")
                        );
                        assert!(
                            billet_schultes_pressure_drop_pa_m(
                                PACKING.billet_schultes_data(),
                                &gas,
                                &liquid,
                                1.2,
                            )
                            .unwrap_err()
                            .contains("28.0 kg/m³")
                        );
                        "3 bar guard".to_owned()
                    } else {
                        with_error(measured_flux / kister_gill.unwrap(), measured_flux)
                    };
                    println!(
                        "{:.2} | {:.3} | {measured_flux:.3} | {capacity} | {}",
                        pressure_pa / 1e5,
                        liquid.mass_flux_kg_m2_s,
                        with_error(stichlmair, measured_flux),
                    );
                }
            }
        }
    }
}
