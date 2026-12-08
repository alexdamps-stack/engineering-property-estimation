use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{Block, Document, Endpoint, Flow, Id, Role};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    pub id: Id,
    pub name: String,
    pub members: BTreeSet<Id>,
    pub collapsed: bool,
}

impl Stage {
    pub fn state_label(&self) -> &'static str {
        if self.collapsed {
            "Collapsed"
        } else {
            "Expanded"
        }
    }
}

impl Document {
    pub fn stages(&self) -> &[Stage] {
        &self.stages
    }

    pub fn stage(&self, id: Id) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.id == id)
    }

    pub fn add_stage(&mut self, name: String, members: BTreeSet<Id>) -> Result<Id, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a stage name.".into());
        }
        let graph = StageGraph::new(self);
        graph.validate_members(&members)?;
        if self
            .stages
            .iter()
            .any(|stage| !stage.members.is_disjoint(&members))
        {
            return Err("A block can belong to only one stage.".into());
        }
        let id = self.assign_id()?;
        self.stages.push(Stage {
            id,
            name: name.into(),
            members,
            collapsed: true,
        });
        Ok(id)
    }

    pub fn set_stage_collapsed(&mut self, id: Id, collapsed: bool) {
        if let Some(stage) = self.stages.iter_mut().find(|stage| stage.id == id) {
            stage.collapsed = collapsed;
        }
    }

    pub(crate) fn stage_membership(&self) -> BTreeMap<Id, &Stage> {
        self.stages
            .iter()
            .flat_map(|stage| stage.members.iter().map(move |&id| (id, stage)))
            .collect()
    }
}

/// Projects the same collapsed nodes and crossing endpoints for both views.
pub struct StageLayout<'a> {
    document: &'a Document,
    membership: BTreeMap<Id, &'a Stage>,
    expanded: Option<Id>,
}

impl<'a> StageLayout<'a> {
    pub fn new(document: &'a Document) -> Self {
        Self {
            document,
            membership: document.stage_membership(),
            expanded: None,
        }
    }

    pub fn with_expanded_stage(mut self, stage: Option<Id>) -> Self {
        self.expanded = stage;
        self
    }

    pub fn stage_of(&self, block: Id) -> Option<&'a Stage> {
        self.membership.get(&block).copied()
    }

    pub fn stage_containing_item(&self, id: Id) -> Option<&'a Stage> {
        self.stage_of(id).or_else(|| {
            let flow = self.document.flows.iter().find(|flow| flow.id == id)?;
            let stage = self.stage_of(flow.from)?;
            stage.members.contains(&flow.to).then_some(stage)
        })
    }

    fn collapsed_stage_of(&self, block: Id) -> Option<&'a Stage> {
        self.stage_of(block)
            .filter(|stage| stage.collapsed && self.expanded != Some(stage.id))
    }

    pub fn blocks(&self) -> Vec<Cow<'a, Block>> {
        let mut shown = BTreeSet::new();
        self.document
            .blocks
            .iter()
            .filter_map(|block| {
                let Some(stage) = self.collapsed_stage_of(block.id) else {
                    return Some(Cow::Borrowed(block));
                };
                // Reuse a member's position so collapse cannot create a new overlap.
                shown.insert(stage.id).then(|| {
                    Cow::Owned(Block {
                        id: stage.id,
                        name: stage.name.clone(),
                        role: Role::Process,
                        position: block.position,
                        template: None,
                    })
                })
            })
            .collect()
    }

    pub fn endpoints(&self, flow: &Flow) -> Option<[Endpoint; 2]> {
        let endpoint = |id, port| {
            self.collapsed_stage_of(id)
                .map_or(Endpoint { block: id, port }, |stage| {
                    Endpoint::block(stage.id)
                })
        };
        let from = endpoint(flow.from, flow.from_port);
        let to = endpoint(flow.to, flow.to_port);
        (from.block != to.block).then_some([from, to])
    }
}

pub(crate) struct StageGraph {
    process: BTreeSet<Id>,
    neighbors: BTreeMap<Id, Vec<Id>>,
}

impl StageGraph {
    pub(crate) fn new(document: &Document) -> Self {
        let process = document
            .blocks
            .iter()
            .filter(|block| block.role == Role::Process)
            .map(|block| block.id)
            .collect();
        let mut neighbors = BTreeMap::<_, Vec<_>>::new();
        for flow in &document.flows {
            neighbors.entry(flow.from).or_default().push(flow.to);
            neighbors.entry(flow.to).or_default().push(flow.from);
        }
        Self { process, neighbors }
    }

    pub(crate) fn validate_members(&self, members: &BTreeSet<Id>) -> Result<(), &'static str> {
        if members.len() < 2 {
            return Err("Choose at least two process blocks.");
        }
        if !members.is_subset(&self.process) {
            return Err("Stage members must be existing process blocks.");
        }
        let first = *members.first().expect("at least two members");
        let mut reached = BTreeSet::from([first]);
        let mut pending = vec![first];
        while let Some(id) = pending.pop() {
            for &next in self.neighbors.get(&id).into_iter().flatten() {
                if members.contains(&next) && reached.insert(next) {
                    pending.push(next);
                }
            }
        }
        if reached.len() != members.len() {
            return Err("Connect the stage blocks to one another before grouping them.");
        }
        Ok(())
    }
}
