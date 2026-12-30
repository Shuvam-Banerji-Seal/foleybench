//! Undo, by keeping whole projects. Unchanged parts are shared, so a step
//! costs little more than the clips it touched.

use crate::Project;
use std::sync::Arc;

const LIMIT: usize = 1000;

pub struct History {
    now: Arc<Project>,
    past: Vec<(String, Arc<Project>)>,
    future: Vec<(String, Arc<Project>)>,
    /// The project as it was when the current drag began.
    drag: Option<Arc<Project>>,
    saved: Arc<Project>,
}

impl History {
    pub fn new(project: Project) -> Self {
        let now = Arc::new(project);
        History { saved: now.clone(), now, past: vec![], future: vec![], drag: None }
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.now
    }

    /// Makes one undoable change. Nothing is recorded if nothing changed.
    pub fn edit<R>(&mut self, name: &str, change: impl FnOnce(&mut Project) -> R) -> R {
        self.finish_drag("Change");
        let mut next = (*self.now).clone();
        let out = change(&mut next);
        if next != *self.now {
            let before = std::mem::replace(&mut self.now, Arc::new(next));
            self.push(name, before);
        }
        out
    }

    /// Shows a change while the pointer is down. Each call starts again from
    /// the project as it was before the drag, so rounding never adds up.
    pub fn drag<R>(&mut self, change: impl FnOnce(&mut Project) -> R) -> R {
        let base = self.drag.get_or_insert_with(|| self.now.clone()).clone();
        let mut next = (*base).clone();
        let out = change(&mut next);
        self.now = Arc::new(next);
        out
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Turns the whole drag into one undo step.
    pub fn finish_drag(&mut self, name: &str) {
        if let Some(base) = self.drag.take()
            && *base != *self.now
        {
            self.push(name, base);
        }
    }

    pub fn cancel_drag(&mut self) {
        if let Some(base) = self.drag.take() {
            self.now = base;
        }
    }

    fn push(&mut self, name: &str, before: Arc<Project>) {
        self.past.push((name.to_string(), before));
        self.future.clear();
        if self.past.len() > LIMIT {
            self.past.remove(0);
        }
    }

    pub fn undo(&mut self) -> Option<String> {
        self.cancel_drag();
        let (name, before) = self.past.pop()?;
        self.future.push((name.clone(), std::mem::replace(&mut self.now, before)));
        Some(name)
    }

    pub fn redo(&mut self) -> Option<String> {
        self.cancel_drag();
        let (name, after) = self.future.pop()?;
        self.past.push((name.clone(), std::mem::replace(&mut self.now, after)));
        Some(name)
    }

    /// Step names, oldest first, and how many of them are applied now.
    pub fn steps(&self) -> (Vec<&str>, usize) {
        let names = self.past.iter().chain(self.future.iter().rev()).map(|s| s.0.as_str()).collect();
        (names, self.past.len())
    }

    /// Goes to the state after `n` steps.
    pub fn go_to(&mut self, n: usize) {
        while self.past.len() > n && self.undo().is_some() {}
        while self.past.len() < n && self.redo().is_some() {}
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.now.clone();
    }

    pub fn is_changed(&self) -> bool {
        !Arc::ptr_eq(&self.saved, &self.now) && *self.saved != *self.now
    }
}
