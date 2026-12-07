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
}

impl<'a> StageLayout<'a> {
    pub fn new(document: &'a Document) -> Self {
        Self {
            document,
            membership: document.stage_membership(),
        }
    }

    pub fn stage_of(&self, block: Id) -> Option<&'a Stage> {
        self.membership.get(&block).copied()
    }

    pub fn blocks(&self) -> Vec<Cow<'a, Block>> {
        let mut positions = BTreeMap::<Id, [f64; 2]>::new();
        let mut blocks = Vec::new();
        for block in &self.document.blocks {
            if let Some(stage) = self.stage_of(block.id).filter(|stage| stage.collapsed) {
                let center = positions.entry(stage.id).or_default();
                for (sum, position) in center.iter_mut().zip(block.position) {
                    *sum += f64::from(position);
                }
            } else {
                blocks.push(Cow::Borrowed(block));
            }
        }
        blocks.extend(self.document.stages.iter().filter_map(|stage| {
            let position = positions.get(&stage.id)?;
            Some(Cow::Owned(Block {
                id: stage.id,
                name: stage.name.clone(),
                role: Role::Process,
                position: position.map(|sum| (sum / stage.members.len() as f64) as f32),
                template: None,
            }))
        }));
        blocks
    }

    pub fn endpoints(&self, flow: &Flow) -> Option<[Endpoint; 2]> {
        let endpoint = |id, port| {
            self.stage_of(id)
                .filter(|stage| stage.collapsed)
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
