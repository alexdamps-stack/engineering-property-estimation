//! Bounded snapshot history for reversible document edits.

use std::collections::VecDeque;

const HISTORY_LIMIT: usize = 100;

struct Step<T> {
    label: String,
    inputs: T,
}

/// Reversible commands represented by a bounded stack of input snapshots.
/// Only the inverse is stored. Traversing the history swaps it for the
/// current inputs, forming the inverse command for the opposite direction.
pub struct EditHistory<T, G> {
    undo: VecDeque<Step<T>>,
    redo: Vec<Step<T>>,
    group: Option<G>,
}

impl<T, G> Default for EditHistory<T, G> {
    fn default() -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            group: None,
        }
    }
}

impl<T, G: Eq> EditHistory<T, G> {
    /// Runs a command transactionally, recording an inverse only when inputs
    /// actually change. The caller installs the returned inputs on success.
    pub fn apply<R, E>(
        &mut self,
        before: T,
        group: Option<G>,
        command: impl FnOnce(&mut T) -> Result<(R, String), E>,
    ) -> Result<(R, Option<T>), E>
    where
        T: Clone + PartialEq,
    {
        let mut after = before.clone();
        let (value, label) = command(&mut after)?;
        let changed = (after != before).then(|| {
            self.record(label, before, group);
            after
        });
        Ok((value, changed))
    }

    /// Records a successful edit. Consecutive changes in the same active
    /// field keep only the snapshot from before its first change.
    pub fn record(&mut self, label: String, before: T, group: Option<G>) {
        self.redo.clear();
        if group.is_none() || group != self.group {
            if self.undo.len() == HISTORY_LIMIT {
                self.undo.pop_front();
            }
            self.undo.push_back(Step {
                label,
                inputs: before,
            });
        }
        self.group = group;
    }

    /// Ends coalescing when the active interaction changes or ends.
    pub fn keep_group(&mut self, active: Option<G>) {
        if self.group != active {
            self.group = None;
        }
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|step| step.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|step| step.label.as_str())
    }

    pub fn undo(&mut self, current: T) -> Option<T> {
        self.group = None;
        let Step { label, inputs } = self.undo.pop_back()?;
        self.redo.push(Step {
            label,
            inputs: current,
        });
        Some(inputs)
    }

    pub fn redo(&mut self, current: T) -> Option<T> {
        self.group = None;
        let Step { label, inputs } = self.redo.pop()?;
        self.undo.push_back(Step {
            label,
            inputs: current,
        });
        Some(inputs)
    }
}
