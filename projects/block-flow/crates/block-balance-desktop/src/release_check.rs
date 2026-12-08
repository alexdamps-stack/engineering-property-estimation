use std::fmt::Write as _;
use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use block_balance::{
    Chart, Document, EnergySpec, FlowSpec, MassSpec, Quantity, Role, Status, write_atomically,
};

pub fn performance_check(report: &Path) -> Result<(), String> {
    let document = fixture()?;
    let mut samples = [Duration::ZERO; 5];
    // Warm up the same workload before collecting the five reported samples.
    let _ = measure(&document)?;
    for sample in &mut samples {
        *sample = measure(&document)?;
    }
    samples.sort_unstable();
    let median = samples[2];
    let mut summary = format!(
        "{} blocks, {} links\nMedian evaluation and both Sankey layouts: {:.3} ms\n",
        document.blocks.len(),
        document.flows.len(),
        median.as_secs_f64() * 1000.0,
    );
    for sample in samples {
        let _ = writeln!(summary, "Sample: {:.3} ms", sample.as_secs_f64() * 1000.0);
    }
    write_atomically(report, summary.as_bytes()).map_err(|error| error.to_string())?;
    if median >= Duration::from_secs(1) {
        return Err("The fixed-rate performance fixture exceeded the one-second gate.".into());
    }
    Ok(())
}

fn measure(document: &Document) -> Result<Duration, String> {
    let start = Instant::now();
    let evaluation = document.evaluate();
    let mass = Chart::new(document, &evaluation, Quantity::Mass);
    let energy = Chart::new(document, &evaluation, Quantity::Energy);
    let elapsed = start.elapsed();
    for chart in black_box([mass, energy]) {
        if chart.status != Status::Closed || chart.ribbons.len() != 300 {
            return Err("The 300-link performance fixture did not produce a closed chart.".into());
        }
    }
    Ok(elapsed)
}

fn fixture() -> Result<Document, String> {
    let mut document = Document::default();
    document.energy_enabled = true;
    document.energy_reference = "Fixed-rate performance fixture".into();
    let blocks = (0..100)
        .map(|index| {
            let role = match index {
                0 => Role::Source,
                99 => Role::Sink,
                _ => Role::Process,
            };
            document.add_block(role, format!("Block {}", index + 1), [0.0; 2])
        })
        .collect::<Result<Vec<_>, _>>()?;
    let transfers = blocks.windows(2).flat_map(|edge| [(edge[0], edge[1]); 3]);
    let recycle = [
        (blocks[1], blocks[2]),
        (blocks[2], blocks[3]),
        (blocks[3], blocks[1]),
    ];
    for (index, (from, to)) in transfers.chain(recycle).enumerate() {
        document.add_flow(
            from,
            to,
            format!("Transfer {}", index + 1),
            FlowSpec::Material {
                mass: Some(MassSpec::Fixed(1.0)),
                energy: Some(EnergySpec::Fixed(360_000.0)),
            },
        )?;
    }
    Ok(document)
}
