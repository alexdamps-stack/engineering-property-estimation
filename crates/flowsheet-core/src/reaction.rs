//! Reactor chemistry: element and formation data in package order, conversion
//! and yield calculations, and the reacting terms of the unit balances.
//!
//! The package caloric scale is zero for every pure ideal gas at 298.15 K and
//! 1 bar (`thermo_models::IDEAL_GAS_CALORIC_REFERENCE_ID`), so stream
//! enthalpies carry no formation contribution. A reactor therefore adds the
//! ideal-gas standard formation enthalpies of what it generates and consumes:
//!
//! `n_out h_out - n_in h_in + sum_i g_i dHf_i = Q`,
//!
//! where `g_i` is the net generation of component `i` (mol/s) and `dHf_i` is
//! `thermo_data::Component::standard_formation_enthalpy`. Non-reacting units
//! have `g = 0` and keep their usual balance. Packages on another caloric
//! reference (GERG-2008, EOS-CG-2021) supply no formation components, so their
//! reactors fail explicitly ([`FlowsheetPackage::formation_components`]).

use crate::{Reaction, ReactionExtent};
use property_packages::FlowsheetPackage;
use thermo_types::CalculationError;

/// Relative tolerance on the element balance of one reaction,
/// `|sum_i nu_i a_ik| <= tol * max(1, sum_i |nu_i a_ik|)`.
pub(crate) const ELEMENT_BALANCE_TOLERANCE: f64 = 1e-9;
/// Relative tolerance on the closure of total mass across a yield reactor.
/// Conversion reactors conserve elements instead: the tabulated molar masses
/// are not atom-consistent beyond about 1e-6 relative.
pub(crate) const MASS_BALANCE_TOLERANCE: f64 = 1e-8;
/// Scaled element imbalance above which a yield reactor reports a warning.
pub(crate) const YIELD_ELEMENT_WARNING: f64 = 1e-6;

/// Element, formation and mass data of the package components, in package order.
#[derive(Debug, Clone)]
pub(crate) struct Chemistry {
    ids: Vec<String>,
    formation_j_mol: Vec<f64>,
    molar_mass_kg_mol: Vec<f64>,
    elements: Vec<String>,
    /// `atoms[i][k]`: atoms of element `k` in one molecule of component `i`.
    atoms: Vec<Vec<f64>>,
}

impl Chemistry {
    /// Chemistry of the package components. Packages without the
    /// formation-compatible caloric reference fail explicitly.
    pub(crate) fn of(package: &dyn FlowsheetPackage) -> Result<Self, CalculationError> {
        let components = package.formation_components()?;
        let mut elements: Vec<String> = Vec::new();
        let parsed: Vec<_> = components.iter().map(|c| c.elements()).collect();
        for (symbol, _) in parsed.iter().flatten() {
            if !elements.contains(symbol) {
                elements.push(symbol.clone());
            }
        }
        let atoms = parsed
            .iter()
            .map(|counts| {
                elements
                    .iter()
                    .map(|e| {
                        counts
                            .iter()
                            .find(|(s, _)| s == e)
                            .map_or(0.0, |(_, n)| f64::from(*n))
                    })
                    .collect()
            })
            .collect();
        Ok(Self {
            ids: components.iter().map(|c| c.id().to_owned()).collect(),
            formation_j_mol: components
                .iter()
                .map(|c| c.standard_formation_enthalpy())
                .collect(),
            molar_mass_kg_mol: components.iter().map(|c| c.molar_mass().value()).collect(),
            elements,
            atoms,
        })
    }

    pub(crate) fn molar_masses(&self) -> &[f64] {
        &self.molar_mass_kg_mol
    }

    pub(crate) fn component_ids(&self) -> &[String] {
        &self.ids
    }

    /// Atoms of element `k` per molecule of each component.
    pub(crate) fn element_column(&self, k: usize) -> Vec<f64> {
        self.atoms.iter().map(|a| a[k]).collect()
    }

    pub(crate) fn elements(&self) -> &[String] {
        &self.elements
    }

    pub(crate) fn index(&self, id: &str) -> Result<usize, String> {
        self.ids
            .iter()
            .position(|c| c == id)
            .ok_or_else(|| format!("component {id:?} is not in the property package"))
    }

    /// Dense coefficients in package order; rejects unknown components and
    /// reactions that do not conserve every element.
    pub(crate) fn stoichiometry(
        &self,
        number: usize,
        coefficients: &[(String, f64)],
    ) -> Result<Vec<f64>, String> {
        let mut nu = vec![0.0; self.ids.len()];
        for (id, v) in coefficients {
            nu[self
                .index(id)
                .map_err(|e| format!("reaction {number}: {e}"))?] += v;
        }
        for (k, element) in self.elements.iter().enumerate() {
            let (net, scale) = nu
                .iter()
                .zip(&self.atoms)
                .fold((0.0, 0.0), |(net, scale), (v, a)| {
                    (net + v * a[k], scale + (v * a[k]).abs())
                });
            if net.abs() > ELEMENT_BALANCE_TOLERANCE * scale.max(1.0) {
                return Err(format!(
                    "reaction {number} does not conserve {element}: {net:+.6} atoms per unit extent"
                ));
            }
        }
        Ok(nu)
    }

    /// Standard formation enthalpy flow of a generation vector, W.
    pub(crate) fn formation_flow_w(&self, generation: &[f64]) -> f64 {
        generation
            .iter()
            .zip(&self.formation_j_mol)
            .map(|(g, h)| g * h)
            .sum()
    }

    /// Reporting only. A kinetic or fixed-extent reaction uses its first
    /// listed reactant unless the conversion specification supplies a key.
    pub(crate) fn reaction_detail(
        &self,
        nu: &[f64],
        extent: f64,
        key: Option<(&str, usize, &[f64])>,
    ) -> ReactionDetail {
        ReactionDetail {
            standard_enthalpy_j_mol: self.formation_flow_w(nu),
            key_reactant: key.map(|(id, _, _)| id.to_owned()),
            key_conversion: key.and_then(|(_, j, inlet)| {
                let conversion = -nu[j] * extent / inlet[j];
                (inlet[j] > 0.0 && conversion.is_finite()).then_some(conversion)
            }),
        }
    }

    pub(crate) fn first_reactant(&self, coefficients: &[(String, f64)]) -> Option<(&str, usize)> {
        let (id, _) = coefficients.iter().find(|(_, nu)| *nu < 0.0)?;
        let j = self.index(id).ok()?;
        Some((&self.ids[j], j))
    }

    /// Mass flow of component flows, kg/s.
    pub(crate) fn mass_flow_kg_s(&self, flows: &[f64]) -> f64 {
        flows
            .iter()
            .zip(&self.molar_mass_kg_mol)
            .map(|(n, m)| n * m)
            .sum()
    }

    /// Atom flow per element, mol/s.
    pub(crate) fn element_flows(&self, flows: &[f64]) -> Vec<f64> {
        (0..self.elements.len())
            .map(|k| flows.iter().zip(&self.atoms).map(|(n, a)| n * a[k]).sum())
            .collect()
    }
}

/// Reacting terms of one reactor calculation, retained with its result so
/// that recycle closure can re-evaluate the balance.
#[derive(Debug, Clone, PartialEq)]
pub struct ReactionTerms {
    /// Net generation per component in package order, mol/s
    /// (negative when consumed).
    pub generation_mol_s: Vec<f64>,
    /// Extent of each listed reaction, mol/s; empty for yield and Gibbs reactors.
    pub extents_mol_s: Vec<f64>,
    /// Reporting quantities in the same order as the extents.
    pub details: Vec<ReactionDetail>,
    /// `sum_i g_i dHf_i` at 298.15 K, W: the standard heat of reaction of the
    /// generation, negative when exothermic.
    pub standard_reaction_enthalpy_w: f64,
    /// Whether the reactor conserves elements (stoichiometric, equilibrium,
    /// Gibbs and kinetic reactors) or only mass (yield reactor).
    pub element_balanced: bool,
}

/// Reporting quantities of one listed reaction.
#[derive(Debug, Clone, PartialEq)]
pub struct ReactionDetail {
    /// Ideal-gas standard heat of reaction at 298.15 K, J/mol of extent.
    pub standard_enthalpy_j_mol: f64,
    /// Key component for conversion and kinetic reactions.
    pub key_reactant: Option<String>,
    /// Consumption attributable to this reaction divided by the key's inlet
    /// flow (at the start of this step for a conversion reactor).
    pub key_conversion: Option<f64>,
}

/// Molar flows of one component at a solved reactor's ports.
#[derive(Debug, Clone, PartialEq)]
pub struct ReactionComponentFlow {
    pub component: String,
    pub inlet_mol_s: f64,
    pub outlet_mol_s: f64,
}

/// Reacting part of a reactor [`crate::Balance`].
#[derive(Debug, Clone, PartialEq)]
pub struct ReactionBalance {
    /// The terms the component and energy residuals account for.
    pub terms: ReactionTerms,
    /// Outlet minus inlet mass flow, kg/s.
    pub mass_residual_kg_s: f64,
    /// Element symbols of the package components, in first-appearance order.
    pub elements: Vec<String>,
    /// Outlet minus inlet atom flow per element, mol/s.
    pub element_residuals_mol_s: Vec<f64>,
    /// Largest absolute element residual relative to the larger of its inlet
    /// and outlet atom flows.
    pub max_scaled_element_residual: f64,
    /// Actual port flows in package order.
    pub component_flows: Vec<ReactionComponentFlow>,
}

/// Applies the reactions in order to the inlet component flows.
pub(crate) fn convert(
    chemistry: &Chemistry,
    reactions: &[Reaction],
    inlet: &[f64],
) -> Result<(Vec<f64>, ReactionTerms), String> {
    let total: f64 = inlet.iter().sum();
    let mut flows = inlet.to_vec();
    let mut extents = Vec::with_capacity(reactions.len());
    let mut details = Vec::with_capacity(reactions.len());
    for (k, r) in reactions.iter().enumerate() {
        let number = k + 1;
        let nu = chemistry.stoichiometry(number, &r.coefficients)?;
        let (extent, key) = match &r.extent {
            ReactionExtent::Conversion {
                key: Some(key),
                fraction: Some(x),
            } => {
                let j = chemistry.index(key)?;
                if nu[j] >= 0.0 {
                    return Err(format!("reaction {number}: key {key} is not a reactant"));
                }
                (x * flows[j] / -nu[j], Some((key.as_str(), j)))
            }
            ReactionExtent::MolarExtent(Some(e)) => (*e, chemistry.first_reactant(&r.coefficients)),
            _ => {
                return Err(format!(
                    "reaction {number}: incomplete extent specification"
                ));
            }
        };
        details.push(chemistry.reaction_detail(
            &nu,
            extent,
            key.map(|(id, j)| (id, j, &flows[..])),
        ));
        for (n, v) in flows.iter_mut().zip(&nu) {
            *n += v * extent;
        }
        // Complete conversion of a key can leave a rounding residue of either
        // sign; anything beyond it is a genuine shortage.
        for (i, n) in flows.iter_mut().enumerate() {
            if *n < 0.0 {
                if *n >= -1e-12 * total {
                    *n = 0.0;
                } else {
                    return Err(format!(
                        "reaction {number} consumes more {} than is available ({:.6e} mol/s short)",
                        chemistry.ids[i], -*n
                    ));
                }
            }
        }
        extents.push(extent);
    }
    let generation: Vec<f64> = flows.iter().zip(inlet).map(|(o, i)| o - i).collect();
    let terms = ReactionTerms {
        standard_reaction_enthalpy_w: chemistry.formation_flow_w(&generation),
        generation_mol_s: generation,
        extents_mol_s: extents,
        details,
        element_balanced: true,
    };
    Ok((flows, terms))
}

/// Distributes the mass of the non-inert inlet components over the yield
/// components; inerts pass through. Returns outlet flows, terms and warnings.
pub(crate) fn yields(
    chemistry: &Chemistry,
    mass_yields: &[(String, f64)],
    inerts: &[String],
    inlet: &[f64],
) -> Result<(Vec<f64>, ReactionTerms, Vec<String>), String> {
    let mut inert = vec![false; inlet.len()];
    for id in inerts {
        inert[chemistry.index(id)?] = true;
    }
    let mut weight = vec![0.0; inlet.len()];
    for (id, y) in mass_yields {
        weight[chemistry.index(id)?] += y;
    }
    let weight_sum: f64 = weight.iter().sum();
    if !(weight_sum.is_finite() && weight_sum > 0.0) {
        return Err("mass yields must have a positive finite sum".into());
    }
    let reacting_mass: f64 = inlet
        .iter()
        .zip(&chemistry.molar_mass_kg_mol)
        .zip(&inert)
        .filter(|(_, inert)| !**inert)
        .map(|((n, m), _)| n * m)
        .sum();
    let mut warnings = Vec::new();
    let flows: Vec<f64> = (0..inlet.len())
        .map(|i| {
            if inert[i] {
                inlet[i]
            } else {
                reacting_mass * weight[i] / weight_sum / chemistry.molar_mass_kg_mol[i]
            }
        })
        .collect();
    if reacting_mass == 0.0 {
        warnings.push(
            "No reacting mass: the feed contains only inert components and passes through unchanged."
                .into(),
        );
    }
    let generation: Vec<f64> = flows.iter().zip(inlet).map(|(o, i)| o - i).collect();
    let net = chemistry.element_flows(&generation);
    let entering = chemistry.element_flows(inlet);
    let leaving = chemistry.element_flows(&flows);
    let unbalanced: Vec<String> = chemistry
        .elements
        .iter()
        .enumerate()
        .filter_map(|(k, e)| {
            let scale = entering[k].max(leaving[k]);
            (scale > 0.0 && net[k].abs() > YIELD_ELEMENT_WARNING * scale)
                .then(|| format!("{e} {:+.3} %", 100.0 * net[k] / scale))
        })
        .collect();
    if !unbalanced.is_empty() {
        warnings.push(format!(
            "Mass yields conserve mass but not elements (outlet minus inlet atoms: {}); adjust the yields if the products must be atom-balanced.",
            unbalanced.join(", ")
        ));
    }
    let terms = ReactionTerms {
        standard_reaction_enthalpy_w: chemistry.formation_flow_w(&generation),
        generation_mol_s: generation,
        extents_mol_s: Vec::new(),
        details: Vec::new(),
        element_balanced: false,
    };
    Ok((flows, terms, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_reports_each_steps_heat_and_key_consumption() {
        let chemistry = Chemistry {
            ids: ["a", "b", "c"].map(String::from).to_vec(),
            formation_j_mol: vec![-10.0, -40.0, -90.0],
            molar_mass_kg_mol: vec![0.01; 3],
            elements: vec!["X".into()],
            atoms: vec![vec![1.0]; 3],
        };
        let reactions = [
            Reaction {
                coefficients: vec![("a".into(), -2.0), ("b".into(), 2.0)],
                extent: ReactionExtent::MolarExtent(Some(1.0)),
            },
            Reaction {
                coefficients: vec![("b".into(), -1.0), ("c".into(), 1.0)],
                extent: ReactionExtent::Conversion {
                    key: Some("b".into()),
                    fraction: Some(0.5),
                },
            },
        ];
        let (outlet, terms) = convert(&chemistry, &reactions, &[4.0, 0.0, 0.0]).unwrap();
        assert_eq!(outlet, [2.0, 1.0, 1.0]);
        assert_eq!(terms.extents_mol_s, [1.0, 1.0]);
        assert_eq!(terms.details[0].key_reactant.as_deref(), Some("a"));
        assert_eq!(terms.details[1].key_reactant.as_deref(), Some("b"));
        assert_eq!(terms.details[0].key_conversion, Some(0.5));
        assert_eq!(terms.details[1].key_conversion, Some(0.5));
        assert_eq!(terms.details[0].standard_enthalpy_j_mol, -60.0);
        assert_eq!(terms.details[1].standard_enthalpy_j_mol, -50.0);
        assert_eq!(terms.standard_reaction_enthalpy_w, -110.0);

        assert_eq!(
            chemistry
                .reaction_detail(&[-2.0, 2.0, 0.0], -1.0, Some(("a", 0, &[4.0])))
                .key_conversion,
            Some(-0.5),
        );
        assert_eq!(
            chemistry
                .reaction_detail(&[-2.0, 2.0, 0.0], 0.0, Some(("a", 0, &[0.0])))
                .key_conversion,
            None,
        );
    }
}
