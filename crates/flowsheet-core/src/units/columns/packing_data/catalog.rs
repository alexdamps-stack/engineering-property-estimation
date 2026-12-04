//! Geometry catalog for browsing and selecting rate-based packing.

use super::{Packing, rocha_bravo_fair};

/// Geometric packing family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackingFamily {
    Random,
    Structured,
}

impl PackingFamily {
    pub fn label(self) -> &'static str {
        match self {
            Self::Random => "Random",
            Self::Structured => "Structured",
        }
    }
}

/// Catalog geometry and the corresponding solver selection, when supported.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackingCatalogEntry {
    pub name: &'static str,
    pub family: PackingFamily,
    pub material: &'static str,
    pub nominal_size_m: Option<f64>,
    pub specific_area_m2_m3: f64,
    pub void_fraction: f64,
    pub source: &'static str,
    pub reference_url: Option<&'static str>,
    pub packing: Option<Packing>,
}

const SUPER_RING: PackingCatalogEntry = PackingCatalogEntry {
    name: "Super-Ring No. 0.3",
    family: PackingFamily::Random,
    material: "Metal",
    nominal_size_m: None,
    specific_area_m2_m3: 323.0,
    void_fraction: 0.959,
    source: "Cai and King (2009), measured geometry, report p. 1",
    reference_url: Some(
        "https://raschig-usa.com/wp-content/uploads/2020/pdf/RASCHIG%20SUPER-RING%200_3%20-%20FRI%20Test%20Results.pdf#page=3",
    ),
    packing: None,
};

const MELLAPAK: PackingCatalogEntry = PackingCatalogEntry {
    name: "Mellapak 250Y",
    family: PackingFamily::Structured,
    material: "Metal",
    nominal_size_m: None,
    specific_area_m2_m3: rocha_bravo_fair::AREA_M2_M3,
    void_fraction: rocha_bravo_fair::VOID_FRACTION,
    source: "Tsai (2010), standard geometry, Table 6.1",
    reference_url: Some(
        "https://sites.utexas.edu/rochelle/wp-content/uploads/sites/3310/2015/02/Mass_Transfer_Area_of_Structured_Packing.pdf",
    ),
    packing: Some(Packing::Mellapak250Y),
};

/// Return solver-ready packings followed by independently sourced reference geometry.
pub fn packing_catalog() -> impl Iterator<Item = PackingCatalogEntry> {
    Packing::ALL
        .into_iter()
        .map(|packing| {
            packing.data().map_or(MELLAPAK, |data| PackingCatalogEntry {
                name: data.name,
                family: PackingFamily::Random,
                material: "Metal",
                nominal_size_m: Some(data.nominal_size_m),
                specific_area_m2_m3: data.specific_area_m2_m3,
                void_fraction: data.void_fraction,
                source: data.source,
                reference_url: None,
                packing: Some(packing),
            })
        })
        .chain([SUPER_RING])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_the_solver_packings_and_keeps_reference_geometries_separate() {
        let entries = packing_catalog().collect::<Vec<_>>();
        assert_eq!(
            entries
                .iter()
                .filter_map(|entry| entry.packing)
                .collect::<Vec<_>>(),
            Packing::ALL
        );
        for entry in &entries {
            assert!(entry.specific_area_m2_m3 > 0.0);
            assert!((0.0..1.0).contains(&entry.void_fraction));
            if let Some(data) = entry.packing.and_then(Packing::data) {
                assert_eq!(entry.specific_area_m2_m3, data.specific_area_m2_m3);
                assert_eq!(entry.void_fraction, data.void_fraction);
            } else {
                assert!(entry.reference_url.is_some());
            }
        }
        assert!(entries.iter().any(|entry| {
            entry.family == PackingFamily::Structured
                && entry.packing == Some(Packing::Mellapak250Y)
        }));
    }
}
