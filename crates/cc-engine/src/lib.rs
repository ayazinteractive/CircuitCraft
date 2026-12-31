//! Session and commands. `Session::execute` is the only way to change the project.
mod access;
mod agent_ops;
mod board_ops;
mod channels;
mod edit_ops;
mod finish;
mod harness;
mod import;
mod integrity;
mod jobs;
mod layout;
mod library;
mod outputs;
mod panel;
mod parts;
mod rules;
mod run;
mod sheets;
mod sim_ops;
mod table;
mod tracks;
mod variants;
pub use access::{Access, effect};
use cc_model::Project;
pub use layout::{added_fault, default_limits, exposed_pads, unplaced};
use serde_json::Value;
use std::sync::Arc;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Read,
    Edit,
    File,
    Destructive,
}
#[derive(Clone, Debug)]
pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub shortcut: Option<&'static str>,
    pub effect: Effect,
    /// JSON Schema text
    pub input: &'static str,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub field: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Session {
    project: Arc<Project>,
    undo: Vec<Arc<Project>>,
    redo: Vec<Arc<Project>>,
    revision: u64,
}
impl Session {
    pub fn new(p: Project) -> Self {
        Session {
            project: Arc::new(p),
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
        }
    }
    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Number of undo steps; pair with `squash`.
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }
    /// Merges every step made since `undo_depth()` returned `depth` into one.
    pub fn squash(&mut self, depth: usize) {
        self.undo.truncate(depth + 1);
    }
    /// Drops the undo history, as when another project takes this one's place.
    pub fn forget_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    fn commit(&mut self, next: Arc<Project>) {
        self.undo.push(std::mem::replace(&mut self.project, next));
        self.redo.clear();
        self.revision += 1;
    }
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value, CommandError> {
        self.execute_with(id, params, &Access::default())
    }
    /// Runs with file limits and a cancel flag.
    pub fn execute_with(
        &mut self,
        id: &str,
        params: &Value,
        access: &Access,
    ) -> Result<Value, CommandError> {
        if id == "edit.undo" || id == "edit.redo" {
            run::parse::<run::Empty>(params)?;
            let (from, to) = if id == "edit.undo" {
                (&mut self.undo, &mut self.redo)
            } else {
                (&mut self.redo, &mut self.undo)
            };
            let p = from
                .pop()
                .ok_or_else(|| run::err("nothing_to_do", "There is no step to undo or redo"))?;
            to.push(std::mem::replace(&mut self.project, p));
            self.revision += 1;
            return Ok(serde_json::json!({}));
        }
        let mut next = self.project.clone();
        let mut out = run::run(id, params, &mut next, self.revision + 1, access)?;
        channels::sources_follow(id, &self.project, &mut next);
        channels::own::tidy(&mut next);
        channels::say_nets(id, &self.project, &next, &mut out);
        layout::follow(id, &self.project, &mut next, &mut out)?;
        layout::redraw(&self.project, &mut next, &mut out);
        // These leave fresh fills behind.
        if ![
            "pour.fill",
            "project.open",
            "project.import_kicad",
            "route.auto",
        ]
        .contains(&id)
        {
            let was = zones_wait(&self.project);
            expire_fills(&self.project, &mut next);
            // Said once, by the step that made them old; in the app they are poured by themselves after it.
            if !was
                && zones_wait(&next)
                && let Some(o) = out.as_object_mut()
            {
                o.insert("stale_zones".into(), layout::STALE.into());
            }
        }
        if !Arc::ptr_eq(&next, &self.project) && next != self.project {
            self.commit(next);
        }
        Ok(out)
    }
    /// All or nothing; one undo step. Files written to disk are not rolled back.
    pub fn batch(&mut self, cmds: &[(String, Value)]) -> Result<Vec<Value>, CommandError> {
        self.batch_with(cmds, &Access::default())
    }
    pub fn batch_with(
        &mut self,
        cmds: &[(String, Value)],
        access: &Access,
    ) -> Result<Vec<Value>, CommandError> {
        let mut work = Session {
            project: self.project.clone(),
            undo: Vec::new(),
            redo: Vec::new(),
            revision: self.revision,
        };
        let mut out = Vec::with_capacity(cmds.len());
        for (i, (id, p)) in cmds.iter().enumerate() {
            if id == "edit.undo" || id == "edit.redo" {
                return Err(run::err(
                    "not_in_batch",
                    format!("Step {i}: {id} cannot be used in a batch; call it on its own"),
                ));
            }
            out.push(work.execute_with(id, p, access).map_err(|mut e| {
                e.message = format!("Step {i} ({id}): {}", e.message);
                e
            })?);
        }
        if !zones_wait(&work.project) {
            for o in out.iter_mut().filter_map(Value::as_object_mut) {
                o.remove("stale_zones");
            }
        }
        if work.project != self.project {
            self.commit(work.project);
            // The working revision, not the step count: the fills' `filled_at` depends on it.
            self.revision = work.revision;
        }
        Ok(out)
    }
}
/// Is there a zone whose copper is missing or old?
pub(crate) fn zones_wait(p: &Project) -> bool {
    let zones = p.board.iter().flat_map(|b| b.zones.values());
    zones
        .into_iter()
        .any(|z| !z.keepout && z.filled_at.is_none())
}
/// Drawings that take room from the zones.
fn solid(b: &cc_model::Board) -> impl Iterator<Item = (&cc_model::ShapeId, &cc_model::Drawing)> {
    let cuts = |l: cc_model::LayerId| l <= cc_model::B_CU || l == cc_model::EDGE;
    b.drawings.iter().filter(move |d| cuts(d.1.layer))
}
/// If copper, outline or rules changed, every fill is stale.
fn expire_fills(old: &Project, next: &mut Arc<Project>) {
    let Some(b) = &next.board else { return };
    if b.zones.values().all(|z| z.filled_at.is_none()) {
        return;
    }
    let same = old.classes == next.classes
        && old.rules == next.rules
        && old.board.as_ref().is_some_and(|a| {
            a.footprints == b.footprints
                && a.tracks == b.tracks
                && a.vias == b.vias
                && a.outline == b.outline
                && a.layers == b.layers
                && a.zones == b.zones
                && solid(a).eq(solid(b))
        });
    if !same && let Some(b) = &mut Arc::make_mut(next).board {
        for z in b.zones.values_mut() {
            z.filled_at = None;
        }
    }
}
pub fn commands() -> &'static [CommandSpec] {
    static ALL: std::sync::LazyLock<Vec<CommandSpec>> = std::sync::LazyLock::new(|| {
        [
            table::COMMANDS,
            agent_ops::COMMANDS,
            edit_ops::COMMANDS,
            board_ops::COMMANDS,
            parts::COMMANDS,
            library::COMMANDS,
            outputs::COMMANDS,
            panel::COMMANDS,
            jobs::COMMANDS,
            import::COMMANDS,
            variants::COMMANDS,
            finish::COMMANDS,
            layout::COMMANDS,
            sim_ops::COMMANDS,
            channels::COMMANDS,
            harness::COMMANDS,
            integrity::COMMANDS,
            layout::MORE,
        ]
        .concat()
    });
    &ALL
}
#[cfg(test)]
mod tests;
