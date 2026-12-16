//! Portable sub-flowsheets. Reuse project records for persistence and
//! clipboard edits for detaching and inserting the graph.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

use flowsheet_core::units::simple_logical::CutterDestination;
use flowsheet_core::{
    Flowsheet, ReactionId, ReactionLibrary, ReactionSetId, RecycleSolver, UnitId, UnitSpec,
};
use serde::{Deserialize, Serialize};

use super::{
    DisplayRecord, FeedRecord, LayoutRecord, ModuleLayoutRecord, ProjectFile,
    ReactionLibraryRecord, StreamRecord, SubflowsheetRecord, UnitRecord, check_topology_size,
};
use crate::{
    DisplayUnitSet, EditInputs, FORMAT_VERSION, LibraryPackage, MAX_PROJECT_FILE_BYTES, PackageId,
    PackageSelection, Project, ProjectPackageLibrary, SubflowsheetTree, cutter_destination,
    write_atomically,
};

const TEMPLATE_VERSION: u64 = 1;
const MAX_TEMPLATE_BYTES: u64 = MAX_PROJECT_FILE_BYTES;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateFile {
    format_version: u64,
    // Supplies the original component order for feeds in inheriting scopes.
    source_default: PackageSelection,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scope_packages: BTreeMap<u64, LibraryPackage>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    cutter_packages: BTreeMap<u64, LibraryPackage>,
    #[serde(default, skip_serializing_if = "ReactionLibraryRecord::is_empty")]
    reaction_library: ReactionLibraryRecord,
    units: Vec<UnitRecord>,
    streams: Vec<StreamRecord>,
    feeds: Vec<FeedRecord>,
    layout: Vec<LayoutRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    module_layout: Vec<ModuleLayoutRecord>,
    subflowsheets: Vec<SubflowsheetRecord>,
}

/// A detached, structurally validated template. An open boundary is a free
/// port on the copied equipment.
#[derive(Debug)]
pub struct SubflowsheetTemplate(Project);

#[derive(Debug)]
pub struct TemplateInsertion {
    pub tag: u64,
    pub renamed_reactions: Vec<(String, String)>,
    pub renamed_sets: Vec<(String, String)>,
}

impl SubflowsheetTemplate {
    pub fn capture(inputs: &EditInputs, tag: u64) -> Result<Self, String> {
        let default = inputs
            .package
            .as_ref()
            .ok_or("Choose a project property package first.")?;
        let tree = SubflowsheetTree::new(&inputs.subflowsheets);
        let root = tree.by_tag(tag).ok_or("Select a sub-flowsheet to save.")?;
        let members: Vec<_> = tree.units(root).collect();
        let inherited_package = tree.package_scope(root).and_then(|window| window.package);
        let mut clipboard = inputs
            .copy_with_subflowsheets(&members, [root])
            .ok_or("The sub-flowsheet has no equipment.")?;
        clipboard.map_scope_packages(|scope, package| {
            if scope == tag {
                inherited_package
            } else {
                package
            }
        });
        let mut detached = EditInputs {
            flowsheet: Flowsheet::new(),
            package: Some(default.clone()),
            package_library: inputs.package_library.clone(),
            recycle_solver: RecycleSolver::default(),
            feeds: BTreeMap::new(),
            layout: BTreeMap::new(),
            subflowsheets: Vec::new(),
            module_layout: BTreeMap::new(),
            control_valve_sizing: BTreeMap::new(),
            utilities: Default::default(),
            inventory_control: None,
        };
        detached
            .flowsheet
            .set_reactions(subset_reactions(&inputs.flowsheet, &members)?);
        let pasted = detached.paste(&clipboard, [0.0, 0.0])?;
        // The intermediate clipboard paste detaches links. Keep the saved tags
        // as the source tags so the final paste can allocate fresh names.
        for (&old, &new) in &pasted {
            let unit = inputs
                .flowsheet
                .unit(old)
                .ok_or("Invalid sub-flowsheet member.")?;
            detached.flowsheet.rename_unit(new, unit.name.clone());
        }
        let tags: BTreeMap<_, _> = detached
            .subflowsheets
            .iter()
            .map(|w| w.tag)
            .zip(
                tree.subtree(root)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(|index| inputs.subflowsheets[index].tag),
            )
            .collect();
        for window in &mut detached.subflowsheets {
            window.tag = tags[&window.tag];
            window.parent = window.parent.map(|parent| tags[&parent]);
        }

        let mut project = Project::new(default.clone());
        project.flowsheet = detached.flowsheet;
        project.package_library = detached.package_library;
        project.feeds = detached.feeds;
        project.layout = detached.layout;
        project.subflowsheets = detached.subflowsheets;
        project.module_layout = detached.module_layout;
        project.control_valve_sizing = detached.control_valve_sizing;
        // Validate the portable representation, including only the referenced packages.
        Self::from_file(Self(project).to_file()?)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomically(path, self.to_json()?.as_bytes()).map_err(|error| error.to_string())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
        if file.metadata().map_err(|error| error.to_string())?.len() > MAX_TEMPLATE_BYTES {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        file.take(MAX_TEMPLATE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_TEMPLATE_BYTES {
            return Err(too_large());
        }
        Self::from_json(std::str::from_utf8(&bytes).map_err(|error| error.to_string())?)
    }

    pub fn to_json(&self) -> Result<String, String> {
        let mut text =
            serde_json::to_string_pretty(&self.to_file()?).map_err(|error| error.to_string())?;
        text.push('\n');
        if text.len() as u64 > MAX_TEMPLATE_BYTES {
            return Err(too_large());
        }
        Ok(text)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() as u64 > MAX_TEMPLATE_BYTES {
            return Err(too_large());
        }
        #[derive(Deserialize)]
        struct Version {
            format_version: u64,
        }
        let version: Version = serde_json::from_str(text)
            .map_err(|error| format!("Invalid template file: {error}"))?;
        if version.format_version != TEMPLATE_VERSION {
            return Err(format!(
                "Sub-flowsheet template format version {} is not supported (expected {TEMPLATE_VERSION}).",
                version.format_version
            ));
        }
        let file = serde_json::from_str(text)
            .map_err(|error| format!("Invalid template file: {error}"))?;
        Self::from_file(file)
    }

    fn to_file(&self) -> Result<TemplateFile, String> {
        let mut project = self.0.clone();
        let mut scope_packages = BTreeMap::new();
        for window in &mut project.subflowsheets {
            if let Some(id) = window.package.take() {
                scope_packages.insert(
                    window.tag,
                    package_reference(&project.package, &project.package_library, id)?,
                );
            }
        }
        let mut cutter_packages = BTreeMap::new();
        for (unit, id) in cutter_packages_for(&project.flowsheet) {
            cutter_packages.insert(
                unit.0,
                package_reference(&project.package, &project.package_library, id)?,
            );
            set_cutter_package(&mut project.flowsheet, unit, None)?;
        }
        project.package_library.clear();
        let file = project.to_file(None).map_err(|error| error.to_string())?;
        Ok(TemplateFile {
            format_version: TEMPLATE_VERSION,
            source_default: file.package,
            scope_packages,
            cutter_packages,
            reaction_library: file.reaction_library,
            units: file.units,
            streams: file.streams,
            feeds: file.feeds,
            layout: file.layout,
            module_layout: file.module_layout,
            subflowsheets: file.subflowsheets,
        })
    }

    fn from_file(mut file: TemplateFile) -> Result<Self, String> {
        let mut packages = BTreeMap::new();
        for window in &mut file.subflowsheets {
            let tag = window
                .tag
                .ok_or("Every template sub-flowsheet needs a tag.")?;
            if window.package.is_some() {
                return Err("Template sub-flowsheets must refer to packages by descriptor.".into());
            }
            if let Some(package) = file.scope_packages.remove(&tag) {
                window.package = Some(import_package(
                    &file.source_default,
                    &mut packages,
                    package,
                    PackageId::LEGACY_ALTERNATE,
                )?);
            }
        }
        if !file.scope_packages.is_empty() {
            return Err("A template package refers to an unknown sub-flowsheet.".into());
        }
        let cutter_packages = file
            .cutter_packages
            .into_iter()
            .map(|(unit, package)| {
                import_package(
                    &file.source_default,
                    &mut packages,
                    package,
                    PackageId::LEGACY_ALTERNATE,
                )
                .map(|id| (UnitId(unit), id))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut project = Project::from_file(
            ProjectFile {
                format_version: FORMAT_VERSION,
                generator: String::new(),
                package: file.source_default,
                package_library: packages,
                reaction_library: file.reaction_library,
                units: file.units,
                streams: file.streams,
                feeds: file.feeds,
                layout: file.layout,
                module_layout: file.module_layout,
                subflowsheets: file.subflowsheets,
                allocation_floors: None,
                display: DisplayRecord {
                    unit_set: DisplayUnitSet::default(),
                },
                recycle_solver: RecycleSolver::default(),
                results: None,
                inventory_control: None,
                utilities: Default::default(),
            },
            FORMAT_VERSION,
        )
        .map_err(|error| error.to_string())?;
        if !cutter_packages_for(&project.flowsheet).is_empty() {
            return Err("Template stream cutters must refer to packages by descriptor.".into());
        }
        for (unit, package) in cutter_packages {
            set_cutter_package(&mut project.flowsheet, unit, Some(package))?;
        }
        let tree = SubflowsheetTree::new(&project.subflowsheets);
        let root = root_index(&project.subflowsheets)?;
        let members: Vec<_> = tree.units(root).collect();
        if members.len() != project.flowsheet.units().count() {
            return Err("Every template unit must belong to the template sub-flowsheet.".into());
        }
        project
            .flowsheet
            .set_reactions(subset_reactions(&project.flowsheet, &members)?);
        Ok(Self(project))
    }

    /// Validates and places the template with the given canvas offset.
    /// The caller can commit the resulting edit as a single history entry.
    pub fn insert(
        &self,
        target: &mut EditInputs,
        offset: [f32; 2],
    ) -> Result<TemplateInsertion, String> {
        let default = target
            .package
            .as_ref()
            .ok_or("Choose a project property package before inserting a template.")?;
        validate_package(default, default.variant.descriptor().display_name)?;
        let source = &self.0;
        let source_tree = SubflowsheetTree::new(&source.subflowsheets);
        if source.flowsheet.units().any(|unit| {
            source_tree
                .innermost(unit.id)
                .is_some_and(|index| source_tree.package_scope(index).is_none())
        }) {
            check_components(&source.package, default)?;
        }
        check_topology_size(
            target.flowsheet.units().count() + source.flowsheet.units().count(),
            target.flowsheet.streams().count() + source.flowsheet.streams().count(),
        )
        .map_err(|error| error.to_string())?;
        let mut candidate = target.clone();
        let package_floor = target
            .flowsheet
            .units()
            .filter_map(|unit| cutter_destination(&unit.spec).map(CutterDestination::package_id))
            .chain(
                target
                    .subflowsheets
                    .iter()
                    .filter_map(|scope| scope.package),
            )
            .filter(|id| id.0 <= flowsheet_core::MAX_IDENTIFIER)
            .max()
            .unwrap_or(PackageId::LEGACY_ALTERNATE);
        let cutters = cutter_packages_for(&source.flowsheet);
        let references: BTreeSet<_> = source
            .subflowsheets
            .iter()
            .filter_map(|scope| scope.package)
            .chain(cutters.iter().map(|&(_, id)| id))
            .collect();
        let packages = references
            .into_iter()
            .map(|id| {
                let package = package_reference(&source.package, &source.package_library, id)?;
                check_components(&package.selection, default)?;
                import_package(
                    default,
                    &mut candidate.package_library,
                    package,
                    package_floor,
                )
                .map(|mapped| (id, mapped))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;

        let root = root_index(&source.subflowsheets)?;
        let members: Vec<_> = source.flowsheet.units().map(|unit| unit.id).collect();
        // Capture the clipboard while it still has the source package mappings
        // so its feed rosters retain their original canonical order.
        let mut clipboard_source = EditInputs {
            flowsheet: source.flowsheet.clone(),
            package: Some(source.package.clone()),
            package_library: source.package_library.clone(),
            recycle_solver: source.recycle_solver,
            feeds: source.feeds.clone(),
            layout: source.layout.clone(),
            subflowsheets: source.subflowsheets.clone(),
            module_layout: source.module_layout.clone(),
            control_valve_sizing: source.control_valve_sizing.clone(),
            utilities: Default::default(),
            inventory_control: None,
        };
        for (unit, id) in cutters {
            set_cutter_package(&mut clipboard_source.flowsheet, unit, Some(packages[&id]))?;
        }
        let mut reactions = candidate.flowsheet.reactions().clone();
        let (mut insertion, ids) = merge_reactions(source.flowsheet.reactions(), &mut reactions)?;
        for unit in source.flowsheet.units() {
            if let Some((_, Some(set))) = unit.spec.reaction_set() {
                let mut spec = unit.spec.clone();
                spec.set_reaction_set(Some(ids.sets[&set]));
                if let UnitSpec::ConversionReactor { extents, .. } = &mut spec {
                    let members = &source.flowsheet.reactions().sets()[&set].reactions;
                    *extents = std::mem::take(extents)
                        .into_iter()
                        .filter(|(id, _)| members.contains(id))
                        .map(|(id, value)| (ids.reactions[&id], value))
                        .collect();
                }
                clipboard_source
                    .flowsheet
                    .try_set_spec(unit.id, spec)
                    .map_err(|error| error.to_string())?;
            }
        }
        candidate.flowsheet.set_reactions(reactions);
        let mut clipboard = clipboard_source
            .copy_with_subflowsheets(&members, [root])
            .ok_or("The template has no equipment.")?;
        clipboard.map_scope_packages(|_, package| package.map(|id| packages[&id]));
        let first = candidate.subflowsheets.len();
        let inserted = candidate.paste(&clipboard, offset)?;
        if inserted
            .values()
            .any(|id| candidate.layout[id].iter().any(|value| !value.is_finite()))
        {
            return Err("Template positions must be finite.".into());
        }
        insertion.tag = candidate.subflowsheets[first + root].tag;
        *target = candidate;
        Ok(insertion)
    }

    /// Bounds of equipment positions for placing the template on a canvas.
    pub fn layout_bounds(&self) -> ([f32; 2], [f32; 2]) {
        let mut min = [f32::INFINITY; 2];
        let mut max = [f32::NEG_INFINITY; 2];
        for unit in self.0.flowsheet.units() {
            let position = self.0.layout.get(&unit.id).copied().unwrap_or_default();
            for axis in 0..2 {
                min[axis] = min[axis].min(position[axis]);
                max[axis] = max[axis].max(position[axis]);
            }
        }
        (min, max)
    }
}

fn root_index(windows: &[crate::Subflowsheet]) -> Result<usize, String> {
    let mut roots = windows
        .iter()
        .enumerate()
        .filter(|(_, window)| window.parent.is_none());
    match (roots.next(), roots.next()) {
        (Some((index, _)), None) => Ok(index),
        _ => Err("A template must contain exactly one top-level sub-flowsheet.".into()),
    }
}

fn too_large() -> String {
    format!(
        "Sub-flowsheet templates cannot exceed {} MiB.",
        MAX_TEMPLATE_BYTES / (1024 * 1024)
    )
}

fn check_components(source: &PackageSelection, target: &PackageSelection) -> Result<(), String> {
    let missing: Vec<_> = source
        .components
        .iter()
        .filter(|id| !target.components.contains(id))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "The project is missing template components: {}.",
            missing.join(", ")
        ));
    }
    for pseudo in &source.pseudo_components {
        if !target.pseudo_components.contains(pseudo) {
            return Err(format!(
                "Template pseudo-component '{}' has different characterization in this project.",
                pseudo.id
            ));
        }
    }
    Ok(())
}

fn package_reference(
    default: &PackageSelection,
    library: &ProjectPackageLibrary,
    id: PackageId,
) -> Result<LibraryPackage, String> {
    let selection = match id {
        PackageId::DEFAULT => default.clone(),
        PackageId::LEGACY_ALTERNATE => default
            .prepare()
            .and_then(|package| {
                package
                    .cutter_alternate()
                    .map(|alternate| alternate.selection().clone())
            })
            .map_err(|error| error.to_string())?,
        _ => {
            return library
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("Template property package {} is missing.", id.0));
        }
    };
    Ok(LibraryPackage {
        name: None,
        selection,
    })
}

fn import_package(
    default: &PackageSelection,
    library: &mut ProjectPackageLibrary,
    package: LibraryPackage,
    floor: PackageId,
) -> Result<PackageId, String> {
    if package.selection == *default {
        return Ok(PackageId::DEFAULT);
    }
    if let Some((&id, _)) = library
        .iter()
        .find(|(_, existing)| existing.selection == package.selection)
    {
        return Ok(id);
    }
    validate_package(&package.selection, package.display_name())?;
    let id = crate::next_package_id(library, [floor])?;
    library.insert(id, package);
    Ok(id)
}

fn validate_package(selection: &PackageSelection, name: &str) -> Result<(), String> {
    let unavailable = |error| format!("Template package '{name}' is unavailable: {error}");
    selection
        .build()
        .map_err(|error| unavailable(error.to_string()))?
        .require_flowsheet_equilibrium()
        .map_err(|error| unavailable(error.to_string()))
}

fn cutter_packages_for(fs: &Flowsheet) -> Vec<(UnitId, PackageId)> {
    fs.units()
        .filter_map(|unit| {
            cutter_destination(&unit.spec).map(|destination| (unit.id, destination.package_id()))
        })
        .collect()
}

fn set_cutter_package(
    fs: &mut Flowsheet,
    id: UnitId,
    package: Option<PackageId>,
) -> Result<(), String> {
    use flowsheet_core::units::SimpleLogicalSpec;
    let Some(UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(mut spec))) =
        fs.unit(id).map(|unit| unit.spec.clone())
    else {
        return Err(format!(
            "Template package refers to {id}, which is not a stream cutter."
        ));
    };
    spec.destination = package.map(|id| match id {
        PackageId::DEFAULT => CutterDestination::Project,
        _ => CutterDestination::Package(id),
    });
    fs.try_set_spec(
        id,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)),
    )
    .map_err(|error| error.to_string())
}

fn subset_reactions(fs: &Flowsheet, units: &[UnitId]) -> Result<ReactionLibrary, String> {
    let library = fs.reactions();
    let mut sets = BTreeMap::new();
    let mut reactions = BTreeMap::new();
    for id in units {
        let unit = fs
            .unit(*id)
            .ok_or_else(|| format!("Missing template unit {id}."))?;
        let Some((kind, Some(id))) = unit.spec.reaction_set() else {
            continue;
        };
        let set = library
            .sets()
            .get(&id)
            .filter(|set| set.kind == kind)
            .ok_or_else(|| {
                format!(
                    "{} refers to a missing or incompatible reaction set.",
                    unit.name
                )
            })?;
        if sets.contains_key(&id) {
            continue;
        }
        let mut seen = BTreeSet::new();
        for id in &set.reactions {
            let reaction = library
                .reactions()
                .get(id)
                .filter(|reaction| reaction.definition.kind() == kind && seen.insert(*id))
                .ok_or_else(|| format!("Reaction set '{}' has an invalid member.", set.name))?;
            reactions.insert(*id, reaction.clone());
        }
        sets.insert(id, set.clone());
    }
    Ok(ReactionLibrary::restore(reactions, sets))
}

struct ReactionIds {
    reactions: BTreeMap<ReactionId, ReactionId>,
    sets: BTreeMap<ReactionSetId, ReactionSetId>,
}

fn merge_reactions(
    source: &ReactionLibrary,
    target: &mut ReactionLibrary,
) -> Result<(TemplateInsertion, ReactionIds), String> {
    let mut insertion = TemplateInsertion {
        tag: 0,
        renamed_reactions: Vec::new(),
        renamed_sets: Vec::new(),
    };
    let mut ids = ReactionIds {
        reactions: BTreeMap::new(),
        sets: BTreeMap::new(),
    };
    let mut names = target
        .reactions()
        .values()
        .map(|r| r.name.clone())
        .collect();
    for (&id, reaction) in source.reactions() {
        let mut imported = reaction.clone();
        imported.name = unique_name(&mut names, &reaction.name, &mut insertion.renamed_reactions);
        let new = target
            .add_reaction(imported)
            .ok_or("There are no reaction IDs left in this project.")?;
        ids.reactions.insert(id, new);
    }
    let mut names = target.sets().values().map(|set| set.name.clone()).collect();
    for (&id, set) in source.sets() {
        let name = unique_name(&mut names, &set.name, &mut insertion.renamed_sets);
        let new = target
            .add_set(name, set.kind)
            .ok_or("There are no reaction set IDs left in this project.")?;
        for reaction in &set.reactions {
            if !target.include(new, ids.reactions[reaction]) {
                return Err(format!("Could not import reaction set '{}'.", set.name));
            }
        }
        ids.sets.insert(id, new);
    }
    Ok((insertion, ids))
}

fn unique_name(
    names: &mut BTreeSet<String>,
    name: &str,
    renamed: &mut Vec<(String, String)>,
) -> String {
    if names.insert(name.to_owned()) {
        return name.to_owned();
    }
    let new = (2..)
        .map(|suffix| format!("{name} ({suffix})"))
        .find(|candidate| names.insert(candidate.clone()))
        .expect("available reaction name");
    renamed.push((name.to_owned(), new.clone()));
    new
}

#[cfg(test)]
mod tests {
    use flowsheet_core::{
        NamedReaction, PortRef, ReactionDefinition, ReactionExtent, SeparatorThermal, UnitKind,
    };

    use super::*;
    use crate::{BlockSolveSettings, PackageChoice, Subflowsheet};

    fn inputs(components: &[&str]) -> EditInputs {
        EditInputs {
            flowsheet: Flowsheet::new(),
            package: Some(PackageSelection::zero_interactions(
                PackageChoice::PengRobinson,
                components.iter().map(|id| (*id).into()).collect(),
                "Zero interactions for template tests.",
            )),
            package_library: BTreeMap::new(),
            recycle_solver: RecycleSolver::default(),
            feeds: BTreeMap::new(),
            layout: BTreeMap::new(),
            subflowsheets: Vec::new(),
            module_layout: BTreeMap::new(),
            control_valve_sizing: BTreeMap::new(),
            utilities: Default::default(),
            inventory_control: None,
        }
    }

    fn add_reaction(fs: &mut Flowsheet) -> (ReactionSetId, ReactionId) {
        let mut library = fs.reactions().clone();
        let definition = ReactionDefinition::Conversion(vec![
            ("methane".into(), -2.0),
            ("ethane".into(), 1.0),
            ("hydrogen".into(), 1.0),
        ]);
        let set = library
            .add_set("Conversion".into(), definition.kind())
            .unwrap();
        let id = library
            .add_reaction(NamedReaction {
                name: "Ethane formation".into(),
                source: None,
                definition,
            })
            .unwrap();
        assert!(library.include(set, id));
        fs.set_reactions(library);
        (set, id)
    }

    fn source() -> EditInputs {
        let mut source = inputs(&["methane", "ethane", "hydrogen"]);
        let default = source.package.as_ref().unwrap();
        source.package_library.insert(
            PackageId(41),
            LibraryPackage {
                name: Some("Boston–Mathias".into()),
                selection: PackageSelection {
                    variant: PackageChoice::PengRobinsonBostonMathias,
                    ..default.clone()
                },
            },
        );
        let fs = &mut source.flowsheet;
        let feed = fs.add_unit(UnitKind::Feed);
        let reactor = fs.add_unit(UnitKind::ConversionReactor);
        let cooler = fs.add_unit(UnitKind::Cooler);
        let product = fs.add_unit(UnitKind::Product);
        let cutter = fs.add_unit(UnitKind::StreamCutter);
        set_cutter_package(fs, cutter, Some(PackageId(41))).unwrap();
        let (set, reaction) = add_reaction(fs);
        add_reaction(fs);
        fs.try_set_spec(
            reactor,
            UnitSpec::ConversionReactor {
                reaction_set: Some(set),
                extents: BTreeMap::from([(reaction, ReactionExtent::MolarExtent(Some(1.0)))]),
                thermal: SeparatorThermal::Adiabatic,
                pressure_drop_pa: 0.0,
                sizing: None,
            },
        )
        .unwrap();
        for (from, to, port) in [
            (feed, reactor, 0),
            (reactor, cooler, 1),
            (cooler, product, 1),
        ] {
            fs.connect(PortRef::new(from, port), PortRef::new(to, 0))
                .unwrap();
        }
        source.feeds.insert(feed, vec![0.7, 0.2, 0.1]);
        source.layout.insert(feed, [10.0, 20.0]);
        source.subflowsheets = vec![
            Subflowsheet {
                units: vec![reactor, cooler],
                minimized: true,
                tag: 5,
                name: Some("Reaction section".into()),
                parent: Some(3),
                solve_as_block: None,
                package: Some(PackageId(41)),
            },
            Subflowsheet {
                units: vec![feed, cutter],
                minimized: false,
                tag: 3,
                name: Some("Ethane section".into()),
                parent: None,
                solve_as_block: Some(BlockSolveSettings {
                    maximum_iterations: 60,
                    ..Default::default()
                }),
                package: None,
            },
        ];
        source
    }

    #[test]
    fn scope_import_reserves_legacy_id_and_normalizes_project_cutters() {
        let source = source();
        let template = SubflowsheetTemplate::capture(&source, 3).unwrap();
        let mut target = inputs(&["methane", "ethane", "hydrogen"]);
        let feed = target.flowsheet.add_unit(UnitKind::Feed);
        target.subflowsheets.push(Subflowsheet {
            tag: 1,
            units: vec![feed],
            parent: None,
            package: Some(PackageId::DEFAULT),
            ..source.subflowsheets[0].clone()
        });
        template.insert(&mut target, [0.0, 0.0]).unwrap();
        assert_eq!(
            target.package_library.keys().copied().collect::<Vec<_>>(),
            [PackageId(2)]
        );
        let mut target = inputs(&["methane", "ethane", "hydrogen"]);
        target.package = Some(source.package_library[&PackageId(41)].selection.clone());
        template.insert(&mut target, [0.0, 0.0]).unwrap();
        let cutter = target
            .flowsheet
            .units()
            .find(|u| u.kind == UnitKind::StreamCutter)
            .unwrap();
        assert_eq!(
            cutter_destination(&cutter.spec),
            Some(CutterDestination::Project)
        );
    }

    #[test]
    fn round_trip_preserves_scopes_and_remaps_reactions_components_and_packages() {
        let source = source();
        let template = SubflowsheetTemplate::capture(&source, 3).unwrap();
        let encoded = template.to_json().unwrap();
        let file: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(file["format_version"], 1);
        assert!(file.get("package_library").is_none());
        assert!(file["subflowsheets"][0].get("package").is_none());
        assert!(file["scope_packages"]["5"]["selection"].is_object());
        let template = SubflowsheetTemplate::from_json(&encoded).unwrap();
        let mut destination = inputs(&["hydrogen", "methane", "ethane"]);
        let occupied = destination.flowsheet.add_unit(UnitKind::Feed);
        let (old_set, _) = add_reaction(&mut destination.flowsheet);
        let alternate = source.package_library[&PackageId(41)].clone();
        destination
            .package_library
            .insert(PackageId(72), alternate.clone());

        let inserted = template.insert(&mut destination, [100.0, -20.0]).unwrap();
        assert_ne!(inserted.tag, 3);
        assert_eq!(
            inserted.renamed_sets,
            [("Conversion".into(), "Conversion (2)".into())]
        );
        assert_eq!(
            inserted.renamed_reactions,
            [("Ethane formation".into(), "Ethane formation (2)".into())]
        );
        assert_eq!(destination.package_library.len(), 1);
        let child = &destination.subflowsheets[0];
        let root = &destination.subflowsheets[1];
        assert_eq!(child.parent, Some(root.tag));
        assert_eq!(child.package, Some(PackageId(72)));
        assert!(child.minimized);
        assert_eq!(root.solve_as_block, source.subflowsheets[1].solve_as_block);
        assert_eq!(root.name, source.subflowsheets[1].name);
        let fs = &destination.flowsheet;
        let find = |kind| {
            fs.units()
                .find(|u| u.kind == kind && u.id != occupied)
                .unwrap()
        };
        let feed = find(UnitKind::Feed);
        assert_eq!(destination.feeds[&feed.id], [0.1, 0.7, 0.2]);
        assert_eq!(destination.layout[&feed.id], [110.0, 0.0]);
        assert_eq!(fs.streams().count(), 2);
        assert!(
            fs.stream_at(PortRef::new(find(UnitKind::Cooler).id, 1))
                .is_none()
        );
        assert_eq!(
            cutter_destination(&find(UnitKind::StreamCutter).spec),
            Some(CutterDestination::Package(PackageId(72))),
        );
        let reactor = find(UnitKind::ConversionReactor);
        let UnitSpec::ConversionReactor {
            reaction_set: Some(set),
            extents,
            ..
        } = &reactor.spec
        else {
            panic!("expected conversion reactor with a reaction set");
        };
        assert_ne!(*set, old_set);
        let library = fs.reactions();
        assert_eq!(library.sets().len(), 2);
        let reaction = library.sets()[set].reactions[0];
        assert_eq!(extents[&reaction], ReactionExtent::MolarExtent(Some(1.0)));

        let mut destination = inputs(&["methane", "ethane", "hydrogen"]);
        template.insert(&mut destination, [0.0; 2]).unwrap();
        assert_eq!(
            destination.package_library.values().next(),
            Some(&alternate)
        );
    }

    #[test]
    fn missing_components_and_invalid_placement_leave_the_destination_unchanged() {
        let template = SubflowsheetTemplate::capture(&source(), 3).unwrap();
        let mut destination = inputs(&["methane", "ethane"]);
        let before = destination.clone();
        let error = template.insert(&mut destination, [0.0; 2]).unwrap_err();
        assert!(
            error.contains("missing template components: hydrogen"),
            "{error}"
        );
        assert!(destination == before);

        let mut destination = inputs(&["methane", "ethane", "hydrogen"]);
        let before = destination.clone();
        assert!(
            template
                .insert(&mut destination, [f32::INFINITY; 2])
                .is_err()
        );
        assert!(destination == before);
    }

    #[test]
    fn rejects_unavailable_package_unknown_version_and_nonportable_refs() {
        let template = SubflowsheetTemplate::capture(&source(), 3).unwrap();
        let mut file: serde_json::Value =
            serde_json::from_str(&template.to_json().unwrap()).unwrap();
        file["scope_packages"]["5"]["selection"]["kij"] = serde_json::json!([[0.0]]);
        let error = SubflowsheetTemplate::from_json(&file.to_string()).unwrap_err();
        assert!(
            error.contains("Template package 'Boston–Mathias' is unavailable"),
            "{error}"
        );
        file["format_version"] = 100.into();
        let error = SubflowsheetTemplate::from_json(&file.to_string()).unwrap_err();
        assert!(
            error.contains("template format version 100 is not supported"),
            "{error}"
        );
        file["format_version"] = TEMPLATE_VERSION.into();
        file["subflowsheets"][0]["package"] = 41.into();
        let error = SubflowsheetTemplate::from_json(&file.to_string()).unwrap_err();
        assert!(error.contains("refer to packages by descriptor"), "{error}");
    }
}
