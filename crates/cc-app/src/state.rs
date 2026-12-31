use cc_engine::{Access, CommandError, Effect, Session};
use cc_model::{Cancel, Project};
use serde_json::Value;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

type Outcome = Result<Vec<Value>, CommandError>;
/// Who receives the result of a finished background job?
pub enum Done {
    Route,
    Sim,
    Agent(cc_mcp::bridge::Request),
}
/// A job running on a copy of the session, so the UI never waits.
pub struct Work {
    pub label: String,
    pub cancel: Cancel,
    cmds: Vec<(String, Value)>,
    base: Arc<Project>,
    revision: u64,
    done: Done,
    rx: Receiver<(Session, Outcome)>,
}
/// State shared by all workspaces. The project changes only through engine commands.
pub struct AppState {
    pub session: Session,
    pub schematic: cc_canvas::schematic::State,
    pub board: cc_canvas::board::State,
    pub sim: crate::simulate::Sim,
    pub chat: crate::chat::Chat,
    pub notice: Option<String>,
    pub work: Option<Work>,
    /// The folder the project is saved in; none if it was never saved.
    pub path: Option<std::path::PathBuf>,
    pub saved_revision: u64,
}
impl Work {
    pub fn done(&self) -> &Done {
        &self.done
    }
}
impl AppState {
    pub fn new(session: Session) -> Self {
        let mut board = cc_canvas::board::State::default();
        board.tool = "select".into();
        let mut schematic = cc_canvas::schematic::State::default();
        schematic.tool = "select".into();
        AppState {
            path: None,
            saved_revision: session.revision(),
            session,
            schematic,
            board,
            sim: Default::default(),
            chat: Default::default(),
            notice: None,
            work: None,
        }
    }
    /// Runs a command; an error becomes a notice.
    pub fn run(&mut self, id: &str, params: serde_json::Value) -> Option<serde_json::Value> {
        match self.session.execute(id, &params) {
            Ok(v) => Some(v),
            Err(e) => {
                self.notice = Some(e.message);
                None
            }
        }
    }
    /// Starts a job in the background; `poll_work` collects the result.
    pub fn start(
        &mut self,
        label: &str,
        cmds: Vec<(String, Value)>,
        batch: bool,
        mut access: Access,
        done: Done,
    ) {
        if self.work.is_some() {
            self.notice =
                Some("Another job is running. Wait for it to finish or cancel it.".into());
            return;
        }
        let cancel = Cancel::default();
        access.cancel = cancel.clone();
        let mut copy = self.session.clone();
        let (tx, rx) = channel();
        let list = cmds.clone();
        std::thread::spawn(move || {
            let r = if batch {
                copy.batch_with(&list, &access)
            } else {
                list.iter()
                    .map(|(id, p)| copy.execute_with(id, p, &access))
                    .collect()
            };
            let _ = tx.send((copy, r));
        });
        self.work = Some(Work {
            label: label.into(),
            cancel,
            cmds,
            base: self.session.project().clone(),
            revision: self.session.revision(),
            done,
            rx,
        });
    }
    /// Applies a finished job. If the project changed meanwhile, the job's changes are discarded.
    pub fn poll_work(&mut self) {
        let Some(w) = &self.work else { return };
        let got = match w.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
            Ok(r) => Some(r),
        };
        let Some(w) = self.work.take() else { return };
        let fault = |code: &str, message: &str| CommandError {
            code: code.into(),
            message: message.into(),
            field: None,
        };
        let r = match got {
            None => Err(fault("failed", "The job stopped unexpectedly. Try again.")),
            Some((session, r)) => {
                let changed = !Arc::ptr_eq(session.project(), &w.base);
                if changed && !Arc::ptr_eq(&w.base, self.session.project()) {
                    Err(fault(
                        "stale",
                        "The project changed during the job, so the result was discarded. Run it again.",
                    ))
                } else {
                    if changed {
                        self.session = session;
                    }
                    if r.is_ok() {
                        self.track_files(&w.cmds);
                    }
                    r
                }
            }
        };
        match w.done {
            Done::Agent(request) => request.answer(r),
            Done::Route => {
                self.notice = Some(match r {
                    Ok(v) => {
                        let failed = v.first().and_then(|v| v["failed"].as_array());
                        let n = failed.map_or(0, Vec::len);
                        format!("Routing finished; unrouted nets: {n}")
                    }
                    Err(e) => e.message,
                });
            }
            Done::Sim => match r {
                Ok(v) => {
                    crate::simulate::finish(self, v.first().unwrap_or(&Value::Null), w.revision)
                }
                Err(e) => self.notice = Some(e.message),
            },
        }
    }
    /// Updates the path and the "saved" state after commands that open, save or replace the project.
    fn track_files(&mut self, cmds: &[(String, Value)]) {
        for (id, p) in cmds {
            match id.as_str() {
                "project.new" | "project.sample" => self.path = None,
                "project.open" | "project.save" => {
                    self.path = p["path"].as_str().map(Into::into);
                }
                _ => {
                    if !matches!(cc_engine::effect(id, p), Some(Effect::Read | Effect::File)) {
                        // Edited since then: it differs from the copy on disk.
                        self.saved_revision = u64::MAX;
                    }
                    continue;
                }
            }
            self.saved_revision = self.session.revision();
        }
    }
    pub fn dirty(&self) -> bool {
        self.session.revision() != self.saved_revision
    }
    /// Without a path, picks an unused folder name under `~/Documents/CircuitCraft`.
    pub fn save(&mut self) {
        let path = match &self.path {
            Some(p) => p.clone(),
            None => {
                let Some(dir) = projects_dir() else {
                    self.notice = Some("The project was not saved: no home folder was found. Set HOME and try again.".into());
                    return;
                };
                free_path(&dir, &self.session.project().name)
            }
        };
        // Overwriting is allowed only in the project's own folder.
        let params =
            serde_json::json!({ "path": path.to_string_lossy(), "overwrite": self.path.is_some() });
        if self.run("project.save", params).is_some() {
            self.saved_revision = self.session.revision();
            self.notice = Some(format!("Saved: {}", path.display()));
            self.path = Some(path);
        }
    }
}
pub fn projects_dir() -> Option<std::path::PathBuf> {
    Some(std::env::home_dir()?.join("Documents/CircuitCraft"))
}
/// An unused name, so another project with the same name is not overwritten: "name", "name 2", "name 3"…
fn free_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let name = name.replace(['/', '\\', ':'], "-");
    let name = match name.trim().trim_start_matches('.') {
        "" => "Untitled",
        n => n,
    };
    let mut path = dir.join(name);
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name} {n}"));
        n += 1;
    }
    path
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn finish(s: &mut AppState) {
        for _ in 0..500 {
            s.poll_work();
            if s.work.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the job did not finish");
    }
    fn route(s: &mut AppState) {
        let cmds = vec![("route.auto".to_string(), json!({}))];
        s.start("r", cmds, false, Access::default(), Done::Route);
    }
    #[test]
    fn work_applies_unless_stale_or_cancelled() {
        let tracks = |s: &AppState| s.session.project().board.as_ref().unwrap().tracks.len();
        let mut s = AppState::new(Session::new(cc_model::samples::divider()));
        route(&mut s);
        s.work.as_ref().unwrap().cancel.cancel();
        finish(&mut s);
        assert_eq!(
            (tracks(&s), s.notice.take().unwrap().as_str()),
            (0, "Cancelled")
        );
        route(&mut s);
        s.run(
            "board.outline",
            json!({"width": 60_000_000, "height": 50_000_000}),
        );
        finish(&mut s);
        assert_eq!(tracks(&s), 0);
        assert!(s.notice.take().unwrap().contains("discarded"));
        route(&mut s);
        finish(&mut s);
        assert!(tracks(&s) > 0 && s.dirty());
        s.run("edit.undo", json!({}));
        assert_eq!(tracks(&s), 0);
    }
    #[test]
    fn free_path_stays_inside_and_never_reuses() {
        let dir = std::env::temp_dir().join(format!("cc-app-{}", std::process::id()));
        assert_eq!(free_path(&dir, "../a/b"), dir.join("-a-b"));
        assert_eq!(free_path(&dir, " "), dir.join("Untitled"));
        std::fs::create_dir_all(dir.join("x")).unwrap();
        assert_eq!(free_path(&dir, "x"), dir.join("x 2"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
