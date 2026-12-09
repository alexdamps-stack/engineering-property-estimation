//! Sparse LU in the original equation and variable order. Global partial
//! pivoting gives the same pivot choices as DenseFactor, including ties.
use std::ops::Range;

use crate::numerics::dense_pivot_floor;

pub(super) type Row = Vec<(usize, f64)>;

/// Jacobian assembly pattern, indexed by variable. A column can have a
/// local stencil, extra rows where a side stream couples two cascades, and
/// dense border rows for the column specifications.
pub(in super::super) struct Pattern {
    columns: Vec<Vec<Range<usize>>>,
}

impl Pattern {
    pub(in super::super) fn new(size: usize, stage_width: usize) -> Self {
        // Binary-column matrices cross over earlier than wider petroleum
        // blocks. Keep the dense path for both small and relatively wide
        // systems using the measured lower bound and width allowance.
        let sparse = size >= 120 && size >= 18 * stage_width;
        Self {
            columns: if sparse {
                vec![Vec::new(); size]
            } else {
                Vec::new()
            },
        }
    }

    pub(in super::super) fn add(&mut self, columns: Range<usize>, rows: Range<usize>) {
        if self.is_sparse() && !rows.is_empty() {
            for column in &mut self.columns[columns] {
                column.push(rows.clone());
            }
        }
    }

    pub(super) fn is_sparse(&self) -> bool {
        !self.columns.is_empty()
    }

    pub(super) fn finish(&mut self) {
        for column in &mut self.columns {
            column.sort_unstable_by_key(|r| r.start);
            let mut size = 0;
            for next in 0..column.len() {
                if size > 0 && column[next].start <= column[size - 1].end {
                    column[size - 1].end = column[size - 1].end.max(column[next].end);
                } else {
                    column[size] = column[next].clone();
                    size += 1;
                }
            }
            column.truncate(size);
        }
    }

    pub(super) fn rows(&self, column: usize) -> impl Iterator<Item = usize> + '_ {
        self.columns[column].iter().cloned().flatten()
    }
}

pub(super) struct Factor {
    // Both triangular factors refer to the original row identities.
    // Each pivot step stores the affected rows in L and the pivot row in U.
    lower: Vec<Row>,
    upper: Vec<Row>,
    pivots: Vec<usize>,
}

impl Factor {
    pub(super) fn new(mut rows: Vec<Row>) -> Option<Self> {
        let n = rows.len();
        let mut columns = vec![Vec::new(); n];
        let mut scale = 0.0_f64;
        for (row, entries) in rows.iter_mut().enumerate() {
            for &(col, value) in entries.iter() {
                if !value.is_finite() {
                    return None;
                }
                columns[col].push(row);
                scale = scale.max(value.abs());
            }
            // Reverse the active rows so a column can be eliminated by
            // popping the last entry. Upper rows go back to ascending order.
            entries.reverse();
        }
        // Defer weak pivots to the original dense solver. It retains its
        // original floor and can still accept a usable, ill-scaled step.
        let floor = 100.0 * dense_pivot_floor(scale);
        let mut positions: Vec<_> = (0..n).collect();
        let mut order = positions.clone();
        let mut lower = Vec::with_capacity(n);
        let mut upper = Vec::with_capacity(n);
        let mut pivots = Vec::with_capacity(n);
        for col in 0..n {
            let affected = std::mem::take(&mut columns[col]);
            let pivot = affected
                .iter()
                .copied()
                .filter_map(|row| rows[row].last().map(|&(_, value)| (row, value)))
                .max_by(|&(i, a), &(j, b)| {
                    a.abs()
                        .total_cmp(&b.abs())
                        .then(positions[i].cmp(&positions[j]))
                })?;
            let (pivot, diagonal) = pivot;
            if diagonal.abs() <= floor {
                return None;
            }
            let position = positions[pivot];
            positions[order[col]] = position;
            positions[pivot] = col;
            order.swap(col, position);
            let mut pivot_row = std::mem::take(&mut rows[pivot]);
            let trailing = &pivot_row[..pivot_row.len() - 1];
            let mut multipliers = Vec::with_capacity(affected.len() - 1);
            for row in affected {
                // Pivoted rows are already empty, including this pivot.
                let Some((_, entry)) = rows[row].pop() else {
                    continue;
                };
                let multiplier = entry / diagonal;
                if multiplier != 0.0 {
                    update_row(&mut rows[row], trailing, multiplier, row, &mut columns)?;
                    multipliers.push((row, multiplier));
                }
            }
            pivot_row.reverse();
            lower.push(multipliers);
            upper.push(pivot_row);
            pivots.push(pivot);
        }
        Some(Self {
            lower,
            upper,
            pivots,
        })
    }

    pub(super) fn solve(&self, mut rhs: Vec<f64>) -> Option<Vec<f64>> {
        for (&pivot, multipliers) in self.pivots.iter().zip(&self.lower) {
            let value = rhs[pivot];
            for &(row, l) in multipliers {
                rhs[row] -= l * value;
            }
        }
        let mut x = vec![0.0; rhs.len()];
        for (k, (&pivot, row)) in self.pivots.iter().zip(&self.upper).enumerate().rev() {
            let sum: f64 = row[1..].iter().map(|&(col, u)| u * x[col]).sum();
            x[k] = (rhs[pivot] - sum) / row[0].1;
        }
        x.iter().all(|v| v.is_finite()).then_some(x)
    }
}

/// Update only the columns of the pivot row. Keep entries that cancel to
/// zero so the inverse index needs additions only, one per fill entry.
fn update_row(
    row: &mut Row,
    pivot: &[(usize, f64)],
    multiplier: f64,
    row_id: usize,
    columns: &mut [Vec<usize>],
) -> Option<()> {
    let mut next = row.len();
    for &(col, source) in pivot.iter().rev().filter(|&&(_, value)| value != 0.0) {
        while next > 0 && row[next - 1].0 < col {
            next -= 1;
        }
        let change = multiplier * source;
        if next > 0 && row[next - 1].0 == col {
            next -= 1;
            row[next].1 -= change;
            if !row[next].1.is_finite() {
                return None;
            }
        } else {
            if !change.is_finite() {
                return None;
            }
            if change != 0.0 {
                row.insert(next, (col, -change));
                columns[col].push(row_id);
            }
        }
    }
    Some(())
}
