// SPDX-License-Identifier: GPL-3.0-or-later
//! Undo and redo. A step holds the whole state after an edit; the cells the edit did not touch are
//! shared with the other steps, so a step costs as much as the cells it changed.

use std::sync::Arc;

use crate::State;

/// Most steps kept.
pub const MAX_STEPS: usize = 256;
/// Most shapes and placements held by cells that only the history still needs: some hundred
/// megabytes. The last edit can be undone whatever its size.
pub const MAX_ITEMS: usize = 4_000_000;

#[derive(Debug, Clone)]
pub(crate) struct Step {
    /// Never used twice, so a host can tell whether the saved state is the current one.
    id: u64,
    label: String,
    pub state: State,
    /// Shapes and placements in the cells that differ from the step before.
    items: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct History {
    steps: Vec<Step>,
    at: usize,
    next_id: u64,
}

impl History {
    pub fn new(state: State) -> Self {
        Self {
            steps: vec![Step {
                id: 0,
                label: "Open".to_owned(),
                state,
                items: 0,
            }],
            at: 0,
            next_id: 1,
        }
    }

    pub fn current(&self) -> u64 {
        self.steps.get(self.at).map_or(0, |s| s.id)
    }

    /// Remember how the current step was left: the cell shown and what was selected.
    pub fn leave(&mut self, state: &State) {
        if let Some(step) = self.steps.get_mut(self.at) {
            step.state = state.clone();
        }
    }

    pub fn push(&mut self, label: String, state: State) {
        self.steps.truncate(self.at + 1);
        let items = self
            .steps
            .last()
            .map_or(0, |s| changed_items(&s.state, &state));
        self.steps.push(Step {
            id: self.next_id,
            label,
            state,
            items,
        });
        self.next_id += 1;
        let mut held: usize = self.steps.iter().map(|s| s.items).sum();
        let mut drop = 0;
        while self.steps.len() - drop > 2
            && (self.steps.len() - drop > MAX_STEPS || held > MAX_ITEMS)
        {
            drop += 1;
            // Without the step before it, what the next step changed is no longer held twice.
            held -= self.steps.get(drop).map_or(0, |s| s.items);
            if let Some(first) = self.steps.get_mut(drop) {
                first.items = 0;
            }
        }
        self.steps.drain(..drop);
        self.at = self.steps.len() - 1;
    }

    /// Go back to the steps of `before` and take another way from there. No number is used again.
    pub fn join(&mut self, before: &Self, way: impl FnOnce(&mut Self)) {
        let next_id = self.next_id;
        *self = Self {
            next_id,
            ..before.clone()
        };
        way(self);
    }

    pub fn undo(&mut self) -> Option<&Step> {
        self.at = self.at.checked_sub(1)?;
        self.steps.get(self.at)
    }

    pub fn redo(&mut self) -> Option<&Step> {
        if self.at + 1 >= self.steps.len() {
            return None;
        }
        self.at += 1;
        self.steps.get(self.at)
    }

    pub fn undo_label(&self) -> Option<&str> {
        (self.at > 0)
            .then(|| self.steps.get(self.at))
            .flatten()
            .map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.steps.get(self.at + 1).map(|s| s.label.as_str())
    }
}

fn changed_items(before: &State, after: &State) -> usize {
    after
        .layout
        .cells
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            before
                .layout
                .cells
                .get(*i)
                .is_none_or(|b| !Arc::ptr_eq(b, c))
        })
        .map(|(_, c)| c.shapes.len() + c.refs.len())
        .sum()
}
