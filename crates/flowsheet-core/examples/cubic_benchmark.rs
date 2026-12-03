//! Release-mode comparison for the cubic hot path and the A8 flowsheet.
mod support;

use std::hint::black_box;
use std::time::Instant;
use thermo_models::{CubicVariant, RootSelection};
use thermo_types::{Pressure, Temperature};

fn measure(label: &str, iterations: u32, mut run: impl FnMut()) {
    run();
    let mut samples = [0.0; 7];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..iterations {
            run();
        }
        *sample = start.elapsed().as_secs_f64() * 1e6 / f64::from(iterations);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{label}: {:.3} us/op (range {:.3} to {:.3}, {iterations} operations per sample)",
        samples[3], samples[0], samples[6]
    );
}

fn main() {
    let (flowsheet, package, feeds) =
        support::demonstration(CubicVariant::PengRobinsonBostonMathias, 1.0);
    let model = package.model();
    let composition = [0.70, 0.15, 0.13, 0.01, 0.01];
    let temperature = Temperature::new(300.0).unwrap();
    let pressure = Pressure::new(3e6).unwrap();

    measure("with_fractions", 100_000, || {
        black_box(model.with_fractions(black_box(&composition)).unwrap());
    });
    let model = model.with_fractions(&composition).unwrap();
    measure("ln_fugacity", 100_000, || {
        black_box(
            model
                .ln_fugacity(
                    black_box(temperature),
                    black_box(pressure),
                    RootSelection::MinimumGibbs,
                )
                .unwrap(),
        );
    });
    measure("A8 flowsheet", 100, || {
        black_box(flowsheet.solve(&package, &feeds).unwrap());
    });
}
