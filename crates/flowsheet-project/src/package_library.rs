//! Project-local property package selections and their prepared models.

use std::collections::BTreeMap;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{CutterDestination, check_package_compatibility};
use flowsheet_core::{Calculation, Flowsheet, PackageLibrary, StreamId, UnitId, UnitSpec};
use serde::{Deserialize, Serialize};

use crate::{PackageId, PackageSelection, PreparedPackage, ProjectError};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryPackage {
    /// Optional user name. The model descriptor supplies the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub selection: PackageSelection,
}

impl LibraryPackage {
    pub fn display_name(&self) -> &str {
        self.name
            .as_deref()
            .unwrap_or(self.selection.variant.descriptor().display_name)
    }
}

pub type ProjectPackageLibrary = BTreeMap<PackageId, LibraryPackage>;

/// Allocate above existing entries and references, including unresolved cutters.
pub fn next_package_id(
    library: &ProjectPackageLibrary,
    references: impl IntoIterator<Item = PackageId>,
) -> Result<PackageId, String> {
    let highest = references
        .into_iter()
        .chain(library.keys().copied())
        .filter(|id| id.0 <= flowsheet_core::MAX_IDENTIFIER)
        .fold(PackageId::LEGACY_ALTERNATE, PackageId::max);
    highest
        .0
        .checked_add(1)
        .filter(|&id| id <= flowsheet_core::MAX_IDENTIFIER)
        .map(PackageId)
        .ok_or_else(|| "There are no property package IDs left in this project.".into())
}

pub(crate) fn validate_library_ids(library: &ProjectPackageLibrary) -> Result<(), ProjectError> {
    if let Some(id) = library
        .keys()
        .find(|&&id| id <= PackageId::LEGACY_ALTERNATE || id.0 > flowsheet_core::MAX_IDENTIFIER)
    {
        return Err(ProjectError::Invalid(format!(
            "Invalid library package ID {}.",
            id.0
        )));
    }
    Ok(())
}

/// Static boundary compatibility. Calculated streams also have to satisfy
/// the contract's composition and thermodynamic domain.
pub fn package_compatibility(
    source: &PackageSelection,
    destination: &PackageSelection,
) -> Result<(), String> {
    let source = source.prepare().map_err(|error| error.to_string())?;
    let destination = destination.prepare().map_err(|error| error.to_string())?;
    check_package_compatibility(source.package(), destination.package()).map_err(str::to_owned)
}

pub fn cutter_destination(spec: &UnitSpec) -> Option<CutterDestination> {
    match spec {
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) => spec.destination,
        _ => None,
    }
}

pub fn package_is_used(fs: &Flowsheet, id: PackageId) -> bool {
    fs.units().any(|unit| {
        cutter_destination(&unit.spec).is_some_and(|destination| destination.package_id() == id)
    })
}

pub(crate) fn uses_legacy_cutter_packages(fs: &Flowsheet) -> bool {
    package_is_used(fs, PackageId::LEGACY_ALTERNATE)
        || (fs
            .units()
            .any(|u| u.kind == flowsheet_core::UnitKind::StreamCutter)
            && !fs.units().any(|u| {
                matches!(
                    cutter_destination(&u.spec),
                    Some(CutterDestination::Package(_))
                )
            }))
}

/// Models for the explicit library plus the reserved entry used by old cutters.
pub struct PreparedPackageLibrary<'a> {
    pub(crate) default: &'a PreparedPackage,
    pub(crate) additional: BTreeMap<PackageId, PreparedPackage>,
}

impl<'a> PreparedPackageLibrary<'a> {
    pub fn prepare(
        default: &'a PreparedPackage,
        library: &ProjectPackageLibrary,
        fs: &Flowsheet,
    ) -> Result<Self, ProjectError> {
        let mut additional = prepare_additional(library)?;
        if package_is_used(fs, PackageId::LEGACY_ALTERNATE)
            || (library.is_empty() && uses_legacy_cutter_packages(fs))
        {
            additional.insert(
                PackageId::LEGACY_ALTERNATE,
                default.cutter_alternate()?.clone(),
            );
        }
        Ok(Self {
            default,
            additional,
        })
    }

    pub fn models(&self) -> PackageLibrary<'_> {
        self.additional
            .iter()
            .map(|(id, package)| (*id, package.package()))
            .collect()
    }

    pub(crate) fn for_unit(&self, calc: &Calculation, unit: UnitId) -> &PreparedPackage {
        self.get(calc.unit_package(unit).unwrap_or(PackageId::DEFAULT))
            .expect("assigned package")
    }

    pub(crate) fn for_stream(&self, calc: &Calculation, stream: StreamId) -> &PreparedPackage {
        self.get(calc.stream_package(stream).expect("solved material stream"))
            .expect("assigned package")
    }

    pub(crate) fn get(&self, id: PackageId) -> Option<&PreparedPackage> {
        if id == PackageId::DEFAULT {
            Some(self.default)
        } else {
            self.additional.get(&id)
        }
    }
}

pub(crate) fn prepare_additional(
    library: &ProjectPackageLibrary,
) -> Result<BTreeMap<PackageId, PreparedPackage>, ProjectError> {
    validate_library_ids(library)?;
    library
        .iter()
        .map(|(&id, entry)| {
            let package = entry.selection.prepare().map_err(|error| {
                ProjectError::Package(format!("{}: {error}", entry.display_name()))
            })?;
            Ok((id, package))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_library_ids_cannot_overwrite_a_draft() {
        let mut project = crate::demonstration(crate::PackageChoice::PengRobinson);
        let path = std::env::temp_dir().join(format!("library-id-{}.json", std::process::id()));
        project.save(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        for id in [0, 1, flowsheet_core::MAX_IDENTIFIER + 1] {
            project.package_library.clear();
            project.package_library.insert(
                PackageId(id),
                LibraryPackage {
                    name: None,
                    selection: project.package.clone(),
                },
            );
            assert!(project.save(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
        std::fs::remove_file(path).unwrap();
    }
}
