//! What a call may touch and how to stop it.
use crate::{CommandError, Effect, commands, run::err};
use cc_model::Cancel;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, atomic::AtomicUsize};

#[derive(Clone, Debug, Default)]
pub struct Access {
    /// `None`: unlimited (the user's own action). Otherwise only inside these directories.
    pub roots: Option<Vec<PathBuf>>,
    pub cancel: Cancel,
    /// Simulations done and to do, for whoever waits.
    pub progress: Arc<[AtomicUsize; 2]>,
}
impl Access {
    /// Returns the path with symlinks resolved; fails if it is outside the limit.
    pub fn check(&self, path: &Path) -> Result<PathBuf, CommandError> {
        let Some(roots) = &self.roots else {
            return Ok(path.to_owned());
        };
        let refuse = || CommandError {
            field: Some("path".into()),
            ..err(
                "outside_allowed",
                format!(
                    "Path is outside the allowed directories: {}. Use a path inside one of them",
                    path.display()
                ),
            )
        };
        let real = resolve(path).ok_or_else(refuse)?;
        let inside = roots
            .iter()
            .filter_map(|r| r.canonicalize().ok())
            .any(|r| real.starts_with(r));
        inside.then_some(real).ok_or_else(refuse)
    }
    /// `check` for a project folder: no link in it may lead a read or a write outside the limit.
    pub fn check_project(&self, path: &Path) -> Result<PathBuf, CommandError> {
        let dir = self.check(path)?;
        if self.roots.is_none() {
            return Ok(dir);
        }
        for d in [dir.clone(), dir.join("sheets"), dir.join("parts")] {
            for entry in std::fs::read_dir(d).into_iter().flatten().flatten() {
                if entry.file_type().is_ok_and(|t| t.is_symlink()) {
                    self.check(&entry.path())?;
                }
            }
        }
        Ok(dir)
    }
}
/// Resolves the deepest existing ancestor and appends the rest. `..` or a dangling link in the rest is rejected.
fn resolve(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    let mut base = path.as_path();
    loop {
        if let Ok(real) = base.canonicalize() {
            let rest = path.strip_prefix(base).ok()?;
            let plain = rest.components().all(|c| matches!(c, Component::Normal(_)));
            return plain.then(|| {
                if rest.as_os_str().is_empty() {
                    real
                } else {
                    real.join(rest)
                }
            });
        }
        if base.symlink_metadata().is_ok() {
            return None;
        }
        base = base.parent()?;
    }
}
/// The command's effect with these parameters; overwriting is destructive.
pub fn effect(id: &str, params: &Value) -> Option<Effect> {
    let e = commands().iter().find(|c| c.id == id)?.effect;
    Some(if e == Effect::File && params["overwrite"] == true {
        Effect::Destructive
    } else {
        e
    })
}
