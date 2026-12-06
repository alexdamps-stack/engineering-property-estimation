//! Project utility planning data. Energy duties use the flowsheet inputs.

use std::collections::{BTreeMap, BTreeSet};

use flowsheet_core::{Flowsheet, PortMedium, StreamId, UtilityService};
use serde::{Deserialize, Serialize};

use crate::ProjectError;

use property_packages::utility::UtilitySpec;
pub use property_packages::utility::{UtilityState, required_utility_package};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UtilityProfileId(u64);

/// Named supply/return state pair and composition for one utility service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UtilityProfile {
    pub name: String,
    #[serde(with = "service_key")]
    pub service: UtilityService,
    pub supply: UtilityState,
    #[serde(rename = "return")]
    pub return_state: UtilityState,
    /// kg glycol per kg of solution, shared by supply and return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glycol_mass_fraction: Option<f64>,
    #[serde(default)]
    pub project_default: bool,
}

impl UtilityProfile {
    /// Validates the input specification. Phase and operating domain checks
    /// for TP and humid air states belong to the qualified evaluator.
    pub fn validate(&self) -> Result<(), ProjectError> {
        let invalid = |message: &str| {
            ProjectError::Invalid(format!("utility profile '{}': {message}", self.name))
        };
        if self.name.trim().is_empty() {
            return Err(invalid("enter a profile name"));
        }
        self.spec().validate().map_err(|error| invalid(&error))
    }

    pub(crate) fn spec(&self) -> UtilitySpec {
        UtilitySpec {
            service: self.service,
            supply: self.supply,
            return_state: self.return_state,
            glycol_mass_fraction: self.glycol_mass_fraction,
        }
    }
}

/// How a stream with a service label selects its planning profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UtilityAssignment {
    #[default]
    ProjectDefault,
    NoProfile,
    Profile(UtilityProfileId),
}

/// Project profiles and per-stream overrides. No header values or defaults
/// exist until the user supplies them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UtilityCatalog {
    profiles: BTreeMap<UtilityProfileId, UtilityProfile>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    assignments: BTreeMap<u64, UtilityAssignment>,
}

impl UtilityCatalog {
    pub(crate) fn is_empty(&self) -> bool {
        self.profiles.is_empty() && self.assignments.is_empty()
    }

    pub fn profiles(&self) -> impl Iterator<Item = (UtilityProfileId, &UtilityProfile)> {
        self.profiles.iter().map(|(id, profile)| (*id, profile))
    }

    pub fn profile(&self, id: UtilityProfileId) -> Option<&UtilityProfile> {
        self.profiles.get(&id)
    }

    pub fn default_for(&self, service: UtilityService) -> Option<UtilityProfileId> {
        self.profiles().find_map(|(id, profile)| {
            (profile.service == service && profile.project_default).then_some(id)
        })
    }

    /// Inserts or updates a profile atomically. Setting a new default replaces
    /// the previous default for the service. An existing profile keeps its service.
    pub fn save_profile(
        &mut self,
        editing: Option<UtilityProfileId>,
        mut profile: UtilityProfile,
    ) -> Result<UtilityProfileId, ProjectError> {
        profile.name = profile.name.trim().to_owned();
        profile.validate()?;
        if self
            .profiles()
            .any(|(id, p)| Some(id) != editing && p.name.trim() == profile.name)
        {
            return Err(ProjectError::Invalid(format!(
                "utility profile '{}' already exists",
                profile.name
            )));
        }
        let id = match editing {
            Some(id)
                if self
                    .profile(id)
                    .is_some_and(|p| p.service == profile.service) =>
            {
                id
            }
            Some(_) => {
                return Err(ProjectError::Invalid(
                    "utility profile edit requires an existing profile with the same service"
                        .into(),
                ));
            }
            None => {
                let id = self.profiles.last_key_value().map_or(1, |(id, _)| id.0 + 1);
                if id > flowsheet_core::MAX_IDENTIFIER {
                    return Err(ProjectError::Invalid(
                        "utility profile identifier limit reached".into(),
                    ));
                }
                UtilityProfileId(id)
            }
        };
        if profile.project_default
            && let Some(previous) = self.default_for(profile.service)
            && let Some(previous) = self.profiles.get_mut(&previous)
        {
            previous.project_default = false;
        }
        self.profiles.insert(id, profile);
        Ok(id)
    }

    pub fn assignment(&self, stream: StreamId) -> UtilityAssignment {
        self.assignments.get(&stream.0).copied().unwrap_or_default()
    }

    pub fn effective_profile(&self, fs: &Flowsheet, stream: StreamId) -> Option<UtilityProfileId> {
        let service = fs.stream(stream)?.utility?;
        match self.assignment(stream) {
            UtilityAssignment::ProjectDefault => self.default_for(service),
            UtilityAssignment::NoProfile => None,
            UtilityAssignment::Profile(id) => self
                .profile(id)
                .filter(|profile| profile.service == service)
                .map(|_| id),
        }
    }

    pub fn set_assignment(
        &mut self,
        fs: &Flowsheet,
        stream: StreamId,
        assignment: UtilityAssignment,
    ) -> Result<(), ProjectError> {
        self.validate_assignment(fs, stream, assignment)?;
        if assignment == UtilityAssignment::ProjectDefault {
            self.assignments.remove(&stream.0);
        } else {
            self.assignments.insert(stream.0, assignment);
        }
        Ok(())
    }

    /// Changes a stream's planning label without silently dropping an explicit profile.
    pub fn set_service(
        &self,
        fs: &mut Flowsheet,
        stream: StreamId,
        service: Option<UtilityService>,
    ) -> Result<(), ProjectError> {
        if let UtilityAssignment::Profile(id) = self.assignment(stream)
            && !self.profile(id).is_some_and(|p| Some(p.service) == service)
        {
            return Err(ProjectError::Invalid(
                "clear the explicit utility profile before changing the service".into(),
            ));
        }
        if !fs.set_stream_utility(stream, service) {
            return Err(ProjectError::Invalid(format!(
                "{stream} is not an energy stream"
            )));
        }
        Ok(())
    }

    /// Deletes an unused profile. Explicit and inherited references both
    /// require the user to change the affected streams first.
    pub fn remove_profile(
        &mut self,
        fs: &Flowsheet,
        id: UtilityProfileId,
    ) -> Result<(), ProjectError> {
        let inherited_service = self
            .profile(id)
            .filter(|p| p.project_default)
            .map(|p| p.service);
        let referenced = fs
            .energy_streams()
            .find(|stream| match self.assignment(stream.id) {
                UtilityAssignment::Profile(assigned) => assigned == id,
                UtilityAssignment::ProjectDefault => {
                    inherited_service.is_some() && inherited_service == stream.utility
                }
                UtilityAssignment::NoProfile => false,
            });
        if let Some(stream) = referenced {
            return Err(ProjectError::Invalid(format!(
                "utility profile is used by {}. Change that stream's profile first",
                stream.name
            )));
        }
        self.profiles.remove(&id);
        Ok(())
    }

    /// Drops overrides after their energy streams are deleted.
    pub fn retain_existing_streams(&mut self, fs: &Flowsheet) {
        self.assignments
            .retain(|id, _| fs.stream(StreamId(*id)).is_some());
    }

    fn validate_assignment(
        &self,
        fs: &Flowsheet,
        stream: StreamId,
        assignment: UtilityAssignment,
    ) -> Result<(), ProjectError> {
        let invalid =
            |message| ProjectError::Invalid(format!("utility assignment for {stream}: {message}"));
        if fs.stream_medium(stream) != Some(PortMedium::Energy) {
            return Err(invalid("requires an existing energy stream"));
        }
        if let UtilityAssignment::Profile(id) = assignment {
            let profile = self
                .profile(id)
                .ok_or_else(|| invalid("profile does not exist"))?;
            if fs.stream(stream).and_then(|s| s.utility) != Some(profile.service) {
                return Err(invalid("profile does not match the stream's service"));
            }
        }
        Ok(())
    }

    pub(crate) fn validate(&self, fs: &Flowsheet) -> Result<(), ProjectError> {
        let mut names = BTreeSet::new();
        let mut defaults = BTreeSet::new();
        for (id, profile) in self.profiles() {
            if !(1..=flowsheet_core::MAX_IDENTIFIER).contains(&id.0) {
                return Err(ProjectError::Invalid(format!(
                    "invalid utility profile identifier {}",
                    id.0
                )));
            }
            profile.validate()?;
            if !names.insert(profile.name.trim()) {
                return Err(ProjectError::Invalid(format!(
                    "utility profile '{}' appears twice",
                    profile.name
                )));
            }
            if profile.project_default && !defaults.insert(profile.service.key()) {
                return Err(ProjectError::Invalid(format!(
                    "more than one default for {}",
                    profile.service.label()
                )));
            }
        }
        for (&id, &assignment) in &self.assignments {
            self.validate_assignment(fs, StreamId(id), assignment)?;
        }
        Ok(())
    }
}

mod service_key {
    use super::*;

    pub(super) fn serialize<S: serde::Serializer>(
        service: &UtilityService,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(service.key())
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<UtilityService, D::Error> {
        let key = String::deserialize(deserializer)?;
        UtilityService::from_key(&key)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown utility service '{key}'")))
    }
}
