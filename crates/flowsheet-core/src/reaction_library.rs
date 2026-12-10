//! Project-owned reactions and ordered sets, independent of the editor.

use std::collections::BTreeMap;
use std::fmt;

use crate::{
    EquilibriumReaction, KineticReaction, Kinetics, LiquidVolumeBasis, MAX_IDENTIFIER, RateLaw,
    Reaction, ReactionExtent, SpecIssue, SpecProblem, UnitSpec,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReactionId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReactionSetId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactionKind {
    Conversion,
    Equilibrium,
    Kinetic,
}

impl fmt::Display for ReactionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Conversion => "Conversion",
            Self::Equilibrium => "Equilibrium",
            Self::Kinetic => "Kinetic",
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReactionDefinition {
    Conversion(Vec<(String, f64)>),
    Equilibrium(EquilibriumReaction),
    Kinetic(KineticReaction),
}

impl ReactionDefinition {
    pub fn kind(&self) -> ReactionKind {
        match self {
            Self::Conversion(_) => ReactionKind::Conversion,
            Self::Equilibrium(_) => ReactionKind::Equilibrium,
            Self::Kinetic(_) => ReactionKind::Kinetic,
        }
    }

    pub fn coefficients(&self) -> &[(String, f64)] {
        match self {
            Self::Conversion(coefficients) => coefficients,
            Self::Equilibrium(reaction) => &reaction.coefficients,
            Self::Kinetic(reaction) => &reaction.coefficients,
        }
    }

    pub fn coefficients_mut(&mut self) -> &mut Vec<(String, f64)> {
        match self {
            Self::Conversion(coefficients) => coefficients,
            Self::Equilibrium(reaction) => &mut reaction.coefficients,
            Self::Kinetic(reaction) => &mut reaction.coefficients,
        }
    }

    pub fn is_reversible(&self) -> bool {
        match self {
            Self::Conversion(_) => false,
            Self::Equilibrium(_) => true,
            Self::Kinetic(reaction) => match &reaction.rate {
                RateLaw::PowerLaw { reverse, .. } => reverse.is_some(),
                RateLaw::Lhhw {
                    driving_reverse, ..
                } => driving_reverse.is_some(),
            },
        }
    }

    /// Applying an equation changes the direction of a kinetic rate law.
    /// Conversion and equilibrium definitions have fixed direction semantics.
    pub fn set_kinetic_reversible(&mut self, reversible: bool) {
        let Self::Kinetic(reaction) = self else {
            return;
        };
        fn update<T: Default>(term: &mut Option<T>, reversible: bool) {
            if reversible {
                term.get_or_insert_with(T::default);
            } else {
                *term = None;
            }
        }
        match &mut reaction.rate {
            RateLaw::PowerLaw { reverse, .. } => update(reverse, reversible),
            RateLaw::Lhhw {
                driving_reverse, ..
            } => update(driving_reverse, reversible),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NamedReaction {
    pub name: String,
    /// Source of the copied catalog entry, when present.
    pub source: Option<String>,
    pub definition: ReactionDefinition,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReactionSet {
    pub name: String,
    pub kind: ReactionKind,
    /// Application order, also used to label result extents.
    pub reactions: Vec<ReactionId>,
}

/// Kinetic inputs on an individual reactor. The liquid-volume basis is a
/// property-package choice for that vessel's phase volumes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct KineticOptions {
    pub catalyst_bulk_density_kg_m3: Option<f64>,
    pub liquid_volume: LiquidVolumeBasis,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReactionLibrary {
    reactions: BTreeMap<ReactionId, NamedReaction>,
    sets: BTreeMap<ReactionSetId, ReactionSet>,
    next_reaction: u64,
    next_set: u64,
}

impl ReactionLibrary {
    pub fn restore(
        reactions: BTreeMap<ReactionId, NamedReaction>,
        sets: BTreeMap<ReactionSetId, ReactionSet>,
    ) -> Self {
        let next_reaction = reactions
            .keys()
            .copied()
            .chain(sets.values().flat_map(|set| set.reactions.iter().copied()))
            .map(|id| id.0)
            .max()
            .unwrap_or_default();
        let next_set = sets.keys().next_back().map_or(0, |id| id.0);
        Self {
            reactions,
            sets,
            next_reaction,
            next_set,
        }
    }

    pub(crate) fn reserve_references(&mut self, spec: &UnitSpec) {
        if let Some((_, Some(id))) = spec.reaction_set() {
            self.next_set = self.next_set.max(id.0);
        }
        if let UnitSpec::ConversionReactor { extents, .. } = spec
            && let Some(id) = extents.keys().next_back()
        {
            self.next_reaction = self.next_reaction.max(id.0);
        }
    }

    pub(crate) fn preserve_allocations(&mut self, previous: &Self) {
        self.next_reaction = self.next_reaction.max(previous.next_reaction);
        self.next_set = self.next_set.max(previous.next_set);
    }

    pub(crate) fn allocation_floors(&self) -> [u64; 2] {
        [self.next_reaction, self.next_set]
    }

    pub(crate) fn reserve_identifiers(&mut self, [reaction, reaction_set]: [u64; 2]) {
        self.next_reaction = self.next_reaction.max(reaction.min(MAX_IDENTIFIER));
        self.next_set = self.next_set.max(reaction_set.min(MAX_IDENTIFIER));
    }

    pub fn reactions(&self) -> &BTreeMap<ReactionId, NamedReaction> {
        &self.reactions
    }

    pub fn sets(&self) -> &BTreeMap<ReactionSetId, ReactionSet> {
        &self.sets
    }

    pub fn add_reaction(&mut self, reaction: NamedReaction) -> Option<ReactionId> {
        if self.next_reaction >= MAX_IDENTIFIER {
            return None;
        }
        self.next_reaction += 1;
        let id = ReactionId(self.next_reaction);
        self.reactions.insert(id, reaction);
        Some(id)
    }

    pub fn add_set(&mut self, name: String, kind: ReactionKind) -> Option<ReactionSetId> {
        if self.next_set >= MAX_IDENTIFIER {
            return None;
        }
        self.next_set += 1;
        let id = ReactionSetId(self.next_set);
        self.sets.insert(
            id,
            ReactionSet {
                name,
                kind,
                reactions: Vec::new(),
            },
        );
        Some(id)
    }

    pub fn reaction_mut(&mut self, id: ReactionId) -> Option<&mut NamedReaction> {
        self.reactions.get_mut(&id)
    }

    pub fn rename_set(&mut self, id: ReactionSetId, name: String) {
        if let Some(set) = self.sets.get_mut(&id) {
            set.name = name;
        }
    }

    pub fn include(&mut self, set_id: ReactionSetId, reaction_id: ReactionId) -> bool {
        if let (Some(set), Some(reaction)) =
            (self.sets.get_mut(&set_id), self.reactions.get(&reaction_id))
            && set.kind == reaction.definition.kind()
            && !set.reactions.contains(&reaction_id)
        {
            set.reactions.push(reaction_id);
            return true;
        }
        false
    }

    pub fn exclude(&mut self, set: ReactionSetId, reaction: ReactionId) {
        if let Some(set) = self.sets.get_mut(&set) {
            set.reactions.retain(|&id| id != reaction);
        }
    }

    pub fn move_reaction(
        &mut self,
        set: ReactionSetId,
        reaction: ReactionId,
        offset: isize,
    ) -> bool {
        let Some(set) = self.sets.get_mut(&set) else {
            return false;
        };
        let Some(from) = set.reactions.iter().position(|&id| id == reaction) else {
            return false;
        };
        let Some(to) = from
            .checked_add_signed(offset)
            .filter(|&i| i < set.reactions.len())
        else {
            return false;
        };
        set.reactions.swap(from, to);
        true
    }

    pub fn remove_reaction(&mut self, reaction: ReactionId) {
        self.reactions.remove(&reaction);
        for set in self.sets.values_mut() {
            set.reactions.retain(|&id| id != reaction);
        }
    }

    pub fn remove_set(&mut self, set: ReactionSetId) {
        self.sets.remove(&set);
    }

    pub fn resolve_set(
        &self,
        kind: ReactionKind,
        id: Option<ReactionSetId>,
    ) -> Result<&ReactionSet, SpecIssue> {
        let issue = |field, problem| SpecIssue { field, problem };
        let set = id
            .and_then(|id| self.sets.get(&id))
            .ok_or_else(|| issue("reaction set", SpecProblem::Missing))?;
        if set.kind != kind {
            return Err(issue("reaction set", SpecProblem::WrongReactionType));
        }
        if set.reactions.is_empty() {
            return Err(issue("reaction set", SpecProblem::Empty));
        }
        let mut seen = std::collections::BTreeSet::new();
        for id in &set.reactions {
            let reaction = self
                .reactions
                .get(id)
                .ok_or_else(|| issue("reaction in set", SpecProblem::Missing))?;
            if reaction.definition.kind() != kind {
                return Err(issue("reaction in set", SpecProblem::WrongReactionType));
            }
            if !seen.insert(id) {
                return Err(issue("reaction in set", SpecProblem::Duplicate));
            }
        }
        Ok(set)
    }

    pub fn names_for(&self, spec: &UnitSpec) -> Vec<String> {
        spec.reaction_set()
            .and_then(|(kind, id)| self.resolve_set(kind, id).ok())
            .map_or_else(Vec::new, |set| {
                set.reactions
                    .iter()
                    .map(|id| self.reactions[id].name.clone())
                    .collect()
            })
    }

    pub fn resolve(&self, spec: &UnitSpec) -> Result<ResolvedReactions, SpecIssue> {
        let Some((kind, set)) = spec.reaction_set() else {
            return Ok(ResolvedReactions::None);
        };
        let set = self.resolve_set(kind, set)?;
        let definitions = set
            .reactions
            .iter()
            .map(|id| (id, &self.reactions[id].definition));
        Ok(match spec {
            UnitSpec::ConversionReactor { extents, .. } => ResolvedReactions::Conversion(
                definitions
                    .map(|(id, definition)| Reaction {
                        coefficients: definition.coefficients().to_vec(),
                        extent: extents.get(id).cloned().unwrap_or_default(),
                    })
                    .collect(),
            ),
            UnitSpec::EquilibriumReactor { .. } => ResolvedReactions::Equilibrium(
                definitions
                    .map(|(_, definition)| match definition {
                        ReactionDefinition::Equilibrium(reaction) => reaction.clone(),
                        _ => unreachable!("checked reaction type"),
                    })
                    .collect(),
            ),
            UnitSpec::Cstr { kinetics, .. }
            | UnitSpec::PlugFlow { kinetics, .. }
            | UnitSpec::Batch { kinetics, .. } => ResolvedReactions::Kinetic(Kinetics {
                reactions: definitions
                    .map(|(_, definition)| match definition {
                        ReactionDefinition::Kinetic(reaction) => reaction.clone(),
                        _ => unreachable!("checked reaction type"),
                    })
                    .collect(),
                catalyst_bulk_density_kg_m3: kinetics.catalyst_bulk_density_kg_m3,
                liquid_volume: kinetics.liquid_volume,
            }),
            _ => unreachable!("only set-consuming reactors return a set"),
        })
    }
}

/// Calculation inputs assembled from an ordered set and one vessel's options.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedReactions {
    None,
    Conversion(Vec<Reaction>),
    Equilibrium(Vec<EquilibriumReaction>),
    Kinetic(Kinetics),
}

impl Default for ReactionExtent {
    fn default() -> Self {
        Self::Conversion {
            key: None,
            fraction: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DiagnosticKind, Flowsheet, UnitKind};

    #[test]
    fn a_reaction_can_be_shared_while_each_reactor_has_its_own_extent() {
        let mut library = ReactionLibrary::default();
        let first = library
            .add_set("First".into(), ReactionKind::Conversion)
            .unwrap();
        let second = library
            .add_set("Second".into(), ReactionKind::Conversion)
            .unwrap();
        let wrong = library
            .add_set("Equilibrium".into(), ReactionKind::Equilibrium)
            .unwrap();
        let reaction = library
            .add_reaction(NamedReaction {
                source: None,
                name: "Hydrogen oxidation".into(),
                definition: ReactionDefinition::Conversion(vec![
                    ("hydrogen".into(), -2.0),
                    ("oxygen".into(), -1.0),
                    ("water".into(), 2.0),
                ]),
            })
            .unwrap();
        assert!(library.include(first, reaction));
        assert!(library.include(second, reaction));
        assert!(!library.include(first, reaction));
        assert!(!library.include(wrong, reaction));
        let spec = |set, extent| UnitSpec::ConversionReactor {
            reaction_set: Some(set),
            extents: [(reaction, ReactionExtent::MolarExtent(Some(extent)))].into(),
            thermal: crate::SeparatorThermal::Adiabatic,
            pressure_drop_pa: 0.0,
            sizing: None,
        };
        let resolve = |set, extent| {
            let ResolvedReactions::Conversion(reactions) =
                library.resolve(&spec(set, extent)).unwrap()
            else {
                panic!("conversion set expected")
            };
            reactions.into_iter().next().unwrap()
        };
        let a = resolve(first, 1.0);
        let b = resolve(second, 2.0);
        assert_eq!(a.coefficients, b.coefficients);
        assert_eq!(a.extent, ReactionExtent::MolarExtent(Some(1.0)));
        assert_eq!(b.extent, ReactionExtent::MolarExtent(Some(2.0)));
    }

    #[test]
    fn missing_wrong_type_and_empty_sets_name_the_reactor() {
        let mut fs = Flowsheet::new();
        let id = fs.add_unit(UnitKind::Cstr);
        fs.rename_unit(id, "Test vessel");
        let mut library = ReactionLibrary::default();
        let wrong = library
            .add_set("Wrong".into(), ReactionKind::Conversion)
            .unwrap();
        let empty = library
            .add_set("Empty".into(), ReactionKind::Kinetic)
            .unwrap();
        fs.set_reactions(library);
        for (set, problem, text) in [
            (ReactionSetId(99), SpecProblem::Missing, "missing"),
            (wrong, SpecProblem::WrongReactionType, "wrong type"),
            (empty, SpecProblem::Empty, "empty"),
        ] {
            let mut spec = fs.unit(id).unwrap().spec.clone();
            spec.set_reaction_set(Some(set));
            fs.set_spec(id, spec);
            assert!(fs.spec_issues(fs.unit(id).unwrap()).contains(&SpecIssue {
                field: "reaction set",
                problem
            }));
            assert!(fs.diagnostics().iter().any(|d| {
                matches!(d.kind, DiagnosticKind::MissingSpecification(unit, _) | DiagnosticKind::InvalidSpecification(unit, _) if unit == id)
                    && d.message.contains("Test vessel") && d.message.contains("reaction set") && d.message.contains(text)
            }));
        }
    }
}
