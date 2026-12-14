use thermo_types::CalculationError;

pub(super) type Split = ([f64; 3], [f64; 3], f64);

/// Solve equality of liquid activities in logit component allocations.
/// Each trial conserves every component, including during line search.
pub(super) fn split_from_allocations(
    feed: [f64; 3],
    gamma: &impl Fn(&[f64; 3]) -> Result<Vec<f64>, CalculationError>,
    homogeneous_g: f64,
) -> Result<Option<Split>, CalculationError> {
    let evaluate = |logit: [f64; 3]| {
        let extract_moles = std::array::from_fn(|i| feed[i] / (1.0 + (-logit[i]).exp()));
        let raffinate_moles = std::array::from_fn(|i| feed[i] - extract_moles[i]);
        let beta = extract_moles.iter().sum::<f64>();
        let extract = super::normalize(extract_moles);
        let raffinate = super::normalize(raffinate_moles);
        let extract_ln_gamma = gamma(&extract)?;
        let raffinate_ln_gamma = gamma(&raffinate)?;
        let mu_e = extract.map(f64::ln);
        let mu_r = raffinate.map(f64::ln);
        let residual = std::array::from_fn::<_, 3, _>(|i| {
            mu_e[i] + extract_ln_gamma[i] - mu_r[i] - raffinate_ln_gamma[i]
        });
        let g = (0..3)
            .map(|i| {
                extract_moles[i] * (mu_e[i] + extract_ln_gamma[i])
                    + raffinate_moles[i] * (mu_r[i] + raffinate_ln_gamma[i])
            })
            .sum::<f64>();
        let split = if extract[2] >= raffinate[2] {
            (raffinate, extract, beta)
        } else {
            (extract, raffinate, 1.0 - beta)
        };
        Ok::<_, CalculationError>((residual, g, split))
    };
    let norm = |r: [f64; 3]| r.into_iter().map(f64::abs).fold(0.0, f64::max);
    let starts: [[f64; 3]; 8] = [
        [0.35, 0.05, 0.9],
        [0.65, 0.20, 0.8],
        [0.80, 0.35, 0.95],
        [0.20, 0.02, 0.99],
        [0.55, 0.45, 0.65],
        [0.55, 0.40, 0.57],
        [0.60, 0.003, 0.98],
        [0.97, 0.03, 0.995],
    ];
    let mut best = None;
    let mut best_g = homogeneous_g - 1e-8;
    for allocation in starts {
        let mut current = allocation.map(|f| (f / (1.0 - f)).ln());
        for _ in 0..50 {
            let (residual, g, split) = evaluate(current)?;
            let error = norm(residual);
            if error < 1e-9 {
                if g < best_g {
                    best = Some(split);
                    best_g = g;
                }
                break;
            }
            let mut jacobian = [[0.0; 3]; 3];
            let step = 1e-5;
            for j in 0..3 {
                let mut probe = current;
                probe[j] += step;
                let (next, _, _) = evaluate(probe)?;
                for (i, row) in jacobian.iter_mut().enumerate() {
                    row[j] = (next[i] - residual[i]) / step;
                }
            }
            let Some(direction) = solve(jacobian, residual.map(|r| -r)) else {
                break;
            };
            let mut accepted = false;
            for backtrack in 0..15 {
                let damping = 0.5f64.powi(backtrack);
                let trial = std::array::from_fn(|i| current[i] + damping * direction[i]);
                if trial.iter().all(|u| u.abs() < 30.0) && norm(evaluate(trial)?.0) < error {
                    current = trial;
                    accepted = true;
                    break;
                }
            }
            if !accepted {
                break;
            }
        }
    }
    Ok(best)
}

fn solve(mut a: [[f64; 3]; 3], mut rhs: [f64; 3]) -> Option<[f64; 3]> {
    for col in 0..3 {
        let pivot = (col..3).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        rhs.swap(col, pivot);
        let pivot_row = a[col];
        let pivot_rhs = rhs[col];
        for (row, value) in a.iter_mut().zip(&mut rhs).skip(col + 1) {
            let scale = row[col] / pivot_row[col];
            for (entry, pivot_entry) in row.iter_mut().zip(pivot_row).skip(col) {
                *entry -= scale * pivot_entry;
            }
            *value -= scale * pivot_rhs;
        }
    }
    let mut result = [0.0; 3];
    for i in (0..3).rev() {
        let tail = (i + 1..3).map(|j| a[i][j] * result[j]).sum::<f64>();
        result[i] = (rhs[i] - tail) / a[i][i];
    }
    Some(result)
}
