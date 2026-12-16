//! Scaled, simultaneous Broyden updates for material tear streams.
use super::{MaterialStream, TearStates, TearVariables, WegsteinUpdate, molar_thermal_scale};
use crate::StreamId;
use property_packages::FlowsheetPackage;

#[derive(Default)]
pub(super) struct BroydenUpdate {
    scales: Vec<f64>,
    inverse_diagonal: Vec<f64>,
    // Each pair represents an outer product added to the inverse Jacobian.
    // Applying these factors avoids a dense matrix over every component and tear.
    corrections: Vec<(Vec<f64>, Vec<f64>)>,
}

impl BroydenUpdate {
    pub(super) fn propose<'a>(
        &mut self,
        wegstein: &WegsteinUpdate,
        inputs: &TearStates,
        outputs: &TearStates,
        package_for: impl Fn(StreamId) -> &'a dyn FlowsheetPackage,
    ) -> Option<TearStates> {
        let stack = |values: &mut Vec<_>, variables: &TearVariables| {
            values.extend_from_slice(&variables.components);
            values.extend([variables.enthalpy_flow, variables.pressure.unwrap_or(0.0)]);
        };
        // Refresh the initial inverse periodically to bound the number of
        // stored corrections and avoid accumulating stale secant estimates.
        if self.corrections.len() == 12 {
            *self = Self::default();
        }
        let mut x0 = Vec::new();
        let mut g0 = Vec::new();
        let mut x1 = Vec::new();
        let mut g1 = Vec::new();
        let mut floors = Vec::new();
        for (&id, input) in inputs {
            let count = package_for(id).component_ids().len();
            let output = &outputs[&id];
            let previous = wegstein.history.get(&id)?;
            let x = TearVariables::from_stream(input, count);
            let g = TearVariables::from_stream(output, count);
            let flowing = g.pressure.is_some();
            if [
                x.pressure,
                previous.input.pressure,
                previous.output.pressure,
            ]
            .iter()
            .any(|p| p.is_some() != flowing)
            {
                return None;
            }
            stack(&mut x0, &previous.input);
            stack(&mut g0, &previous.output);
            stack(&mut x1, &x);
            stack(&mut g1, &g);
            if self.scales.is_empty() {
                let carrier_thermal = |s: &MaterialStream| {
                    s.state
                        .as_ref()
                        .map_or(0.0, |state| s.molar_flow_mol_s * molar_thermal_scale(state))
                };
                floors.extend(std::iter::repeat_n(1.0, count));
                floors.extend([carrier_thermal(input).max(carrier_thermal(output)), 1.0]);
            }
        }
        if self.scales.is_empty() {
            for (i, floor) in floors.into_iter().enumerate() {
                self.scales.push(
                    x0[i]
                        .abs()
                        .max(g0[i].abs())
                        .max(x1[i].abs())
                        .max(g1[i].abs())
                        .max(floor)
                        .max(1.0),
                );
                // F(x) = x - G(x). For bounded Wegstein q = s/(s - 1),
                // the inverse of the initial diagonal 1 - s is 1 - q.
                self.inverse_diagonal
                    .push(1.0 - wegstein.factor(x0[i], g0[i], x1[i], g1[i]).unwrap_or(0.0));
            }
        }
        let scaled_difference = |a: &[f64], b: &[f64]| -> Vec<f64> {
            a.iter()
                .zip(b)
                .zip(&self.scales)
                .map(|((&a, &b), &scale)| (a - b) / scale)
                .collect()
        };
        let s = scaled_difference(&x1, &x0);
        let residual = scaled_difference(&x1, &g1);
        let old_residual = scaled_difference(&x0, &g0);
        let y: Vec<_> = residual
            .iter()
            .zip(old_residual)
            .map(|(f, old)| f - old)
            .collect();
        self.update(&s, &y)?;
        let step = self.apply(&residual, false);
        let proposed: Vec<_> = x1
            .iter()
            .zip(step)
            .zip(&self.scales)
            .map(|((&x, step), &scale)| x - step * scale)
            .collect();
        if proposed == x1 || proposed.iter().any(|x| !x.is_finite()) {
            return None;
        }
        let mut offset = 0;
        inputs
            .keys()
            .map(|&id| {
                let package = package_for(id);
                let count = package.component_ids().len();
                let point = &proposed[offset..offset + count + 2];
                offset += count + 2;
                let output = &outputs[&id];
                let proposal = if output.molar_flow_mol_s == 0.0 {
                    output.clone()
                } else {
                    TearVariables {
                        components: point[..count].to_vec(),
                        enthalpy_flow: point[count],
                        pressure: Some(point[count + 1]),
                    }
                    .flash(output, package)?
                };
                Some((id, proposal))
            })
            .collect()
    }

    fn apply(&self, v: &[f64], transpose: bool) -> Vec<f64> {
        let mut result: Vec<_> = self
            .inverse_diagonal
            .iter()
            .zip(v)
            .map(|(d, x)| d * x)
            .collect();
        for (left, right) in &self.corrections {
            let (left, right) = if transpose {
                (right, left)
            } else {
                (left, right)
            };
            let weight = dot(right, v);
            for (result, left) in result.iter_mut().zip(left) {
                *result += weight * left;
            }
        }
        result
    }

    fn update(&mut self, s: &[f64], y: &[f64]) -> Option<()> {
        // Inverse form of Broyden's Jacobian update, with B the inverse:
        // B_new = B + (s - B y) (s^T B) / (s^T B y).
        let by = self.apply(y, false);
        let denominator = dot(s, &by);
        let scale = dot(s, s).sqrt() * dot(&by, &by).sqrt();
        if !denominator.is_finite()
            || !scale.is_finite()
            || denominator.abs() <= 32.0 * f64::EPSILON * scale
        {
            return None;
        }
        let right = self.apply(s, true);
        let left: Vec<_> = s
            .iter()
            .zip(by)
            .map(|(s, by)| (s - by) / denominator)
            .collect();
        self.corrections.push((left, right));
        Some(())
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_a_stalled_or_singular_secant_and_applies_a_coupled_secant() {
        let mut update = BroydenUpdate {
            inverse_diagonal: vec![1.0, 1.0],
            ..Default::default()
        };
        assert!(update.update(&[0.0, 0.0], &[1.0, 1.0]).is_none());
        assert!(update.update(&[1.0, 0.0], &[0.0, 1.0]).is_none());
        assert!(update.corrections.is_empty());
        update.update(&[2.0, 1.0], &[1.0, 0.0]).unwrap();
        assert_eq!(update.apply(&[1.0, 0.0], false), [2.0, 1.0]);
    }
}
