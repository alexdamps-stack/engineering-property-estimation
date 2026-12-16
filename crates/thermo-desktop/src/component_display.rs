//! Catalog-backed labels for UI presentation. Calculations and selections use IDs.

use std::borrow::Cow;
use std::sync::OnceLock;

use thermo_data::{Component, ComponentDatabase, kcl_water::KCL_COMPONENT_ID};

pub(crate) const SUBSCRIPTS: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];

pub(crate) fn component_record(id: &str) -> Option<&'static Component> {
    static DATABASE: OnceLock<Option<ComponentDatabase>> = OnceLock::new();
    DATABASE
        .get_or_init(|| ComponentDatabase::simulation().ok())
        .as_ref()
        .and_then(|database| database.get(id).ok())
}

pub(crate) struct ComponentDisplay<'a> {
    pub name: Cow<'a, str>,
    pub formula: &'a str,
    pub source: &'static str,
}

impl<'a> ComponentDisplay<'a> {
    pub(crate) fn new(id: &'a str) -> Self {
        let component = component_record(id);
        let (source, slug) = if let Some(slug) = id.strip_prefix("aspen:") {
            ("Local Aspen catalog", slug)
        } else if let Some(slug) = id.strip_prefix("pseudo:") {
            ("Project pseudo-component", slug)
        } else {
            ("Built-in", id)
        };
        let name = match (
            id.starts_with("aspen:"),
            component.and_then(Component::source_name),
            slug,
        ) {
            (true, Some(name), _) => name.into(),
            (_, _, "1-3-butadiene") => "1,3-butadiene".into(),
            (_, _, "r114") => "R-114".into(),
            (_, _, slug)
                if slug.starts_with(|c: char| c.is_ascii_digit())
                    || ["n-", "cis-", "trans-"]
                        .iter()
                        .any(|prefix| slug.starts_with(prefix)) =>
            {
                slug.into()
            }
            _ if slug.contains(['-', '_']) => slug.replace(['-', '_'], " ").into(),
            _ => slug.into(),
        };
        let formula = component.map_or_else(
            // Some built-in model rosters do not have a shared cubic record.
            || match id {
                KCL_COMPONENT_ID => "KCl",
                "ammonia" => "NH3",
                "chlorine" => "Cl2",
                "hydrogen-sulfide" => "H2S",
                "monoethanolamine" => "C2H7NO",
                "diethanolamine" => "C4H11NO2",
                "methyldiethanolamine" => "C5H13NO2",
                _ => "",
            },
            Component::formula,
        );
        Self {
            name,
            formula,
            source,
        }
    }

    pub(crate) fn label(&self) -> Cow<'_, str> {
        if self.formula.is_empty() {
            return Cow::Borrowed(&self.name);
        }
        format!("{} ({})", self.name, formula_subscripts(self.formula)).into()
    }
}

pub(crate) fn formula_subscripts(formula: &str) -> String {
    formula
        .chars()
        .map(|c| c.to_digit(10).map_or(c, |digit| SUBSCRIPTS[digit as usize]))
        .collect()
}

/// Diagnostics from the engine are strings. Replace complete component IDs
/// so longer identifiers and other hyphenated words keep their spelling.
pub(crate) fn diagnostic_component_names(message: &str) -> String {
    message
        .split_inclusive(|c: char| !c.is_ascii_alphanumeric() && !"_-.:".contains(c))
        .map(|part| {
            let id = part.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            let suffix = &part[id.len()..];
            if id.contains(['-', '_', ':'])
                && (component_record(id).is_some()
                    || id == KCL_COMPONENT_ID
                    || id.starts_with("pseudo:")
                    || id.starts_with("aspen:"))
            {
                format!("{}{suffix}", ComponentDisplay::new(id).name).into()
            } else {
                Cow::Borrowed(part)
            }
        })
        .collect()
}

pub(crate) fn species_label(id: &str) -> &str {
    match id {
        "aqueous:water" => "Water (H₂O)",
        "aqueous:carbon-dioxide" => "Dissolved CO₂",
        "aqueous:hydrogen-ion" => "Hydrogen ion (H⁺)",
        "aqueous:hydroxide" => "Hydroxide (OH⁻)",
        "aqueous:bicarbonate" => "Bicarbonate (HCO₃⁻)",
        "aqueous:carbonate" => "Carbonate (CO₃²⁻)",
        "aqueous:monoethanolamine" => "Monoethanolamine (MEA)",
        "aqueous:monoethanolammonium" => "Protonated MEA (MEAH⁺)",
        "aqueous:mea-carbamate" => "MEA carbamate (MEACOO⁻)",
        _ => id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_labels_preserve_chemical_case_and_format_subscripts() {
        assert_eq!(
            ComponentDisplay::new("carbon-dioxide").label(),
            "carbon dioxide (CO₂)"
        );
        assert_eq!(
            ComponentDisplay::new(KCL_COMPONENT_ID).label(),
            "potassium chloride (KCl)"
        );
        assert_eq!(
            ComponentDisplay::new("pseudo:light-cut").label(),
            "light cut"
        );
        assert_eq!(formula_subscripts("C10H22"), "C₁₀H₂₂");
    }

    #[test]
    fn diagnostic_names_match_whole_ids() {
        assert_eq!(
            diagnostic_component_names(
                "Feed-1: component 'carbon-dioxide' or potassium_chloride. pseudo:light-cut; carbon-dioxide-extra."
            ),
            "Feed-1: component 'carbon dioxide' or potassium chloride. light cut; carbon-dioxide-extra."
        );
    }
}
