use cc_engine::{Access, CommandError, Effect, Session};
use cc_model::{Cancel, Project};
use cc_ui::shell::Tone;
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
/// In the order of the top bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workspace {
    Schematic,
    Pcb,
    Simulate,
    View3d,
    Library,
}
/// State shared by all workspaces. The project changes only through engine commands.
pub struct AppState {
    pub session: Session,
    pub schematic: cc_canvas::schematic::State,
    pub board: cc_canvas::board::State,
    pub sim: crate::simulate::Sim,
    pub chat: crate::chat::Chat,
    pub board3d: cc_canvas::board3d::State,
    pub library: crate::library::Library,
    pub parts: crate::parts_panel::PartsPanel,
    pub prefs: crate::prefs::Prefs,
    pub notice: Option<String>,
    /// What the notice is; `None` is information. Set beside it, or by `warn` and `fail`.
    pub tone: Option<Tone>,
    /// A button for the notice: its label and the command it runs.
    pub action: Option<(&'static str, &'static str)>,
    /// Set by a workspace to open another one; the shell switches after drawing and clears it.
    pub go: Option<Workspace>,
    /// What an import left out or changed; the shell shows it and clears it.
    pub notes: Vec<String>,
    /// Why the last autorouting left connections open, for the button on its notice.
    pub unrouted: Vec<String>,
    pub libraries: Libraries,
    pub work: Option<Work>,
    /// The file dialogs; none in tests, where a path is typed instead.
    pub picker: Option<crate::pick::Picker>,
    /// The folder the project is saved in; none if it was never saved.
    pub path: Option<std::path::PathBuf>,
    pub saved_revision: u64,
    /// Counts the saves into `path`, whoever asked for them.
    pub saves: u32,
    /// The assistant's changes since the last prompt: undo depth before them, revision after them.
    turn: Option<(usize, u64)>,
    /// What the user was last warned about losing: the action, the revision and the part drafts.
    warned: Option<(&'static str, u64, Vec<cc_model::Part>)>,
}
/// The installed part libraries: which folders are used and the thread that indexes them.
#[derive(Default)]
pub struct Libraries {
    /// The folders found on this computer; `None` until the first look is over.
    pub detected: Option<cc_library::Folders>,
    /// Why the last run failed.
    pub problem: Option<String>,
    job: Option<(Cancel, Receiver<Indexing>)>,
}
enum Indexing {
    Detected(cc_library::Folders),
    Done(Result<(), String>),
}
impl Libraries {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    /// Reads the libraries again on a worker thread; a run that is still going on is stopped.
    pub fn start(&mut self, own: &cc_library::Folders, wake: impl Fn() + Send + 'static) {
        if let Some((cancel, _)) = self.job.take() {
            cancel.cancel();
        }
        let (cancel, (tx, rx)) = (Cancel::default(), channel());
        self.job = Some((cancel.clone(), rx));
        self.problem = None;
        let own = own.clone();
        std::thread::spawn(move || {
            let mut all = cc_library::Folders::detect();
            let _ = tx.send(Indexing::Detected(all.clone()));
            all.symbols.extend(own.symbols);
            all.footprints.extend(own.footprints);
            let _ = tx.send(Indexing::Done(cc_library::open_shared(&all, &cancel)));
            wake();
        });
    }
    /// Called every frame.
    pub fn poll(&mut self) {
        while let Some((_, rx)) = &self.job {
            match rx.try_recv() {
                Ok(Indexing::Detected(f)) => self.detected = Some(f),
                Ok(Indexing::Done(r)) => {
                    self.problem = r.err();
                    self.job = None;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.problem = Some("Reading the libraries stopped unexpectedly.".into());
                    self.job = None;
                }
            }
        }
    }
}
/// What kind of library folder is this? Looks at the files in it; an error says what was expected.
pub fn library_folder(path: &std::path::Path) -> Result<cc_library::Folders, String> {
    let entries = std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = cc_library::Folders::default();
    for e in entries.flatten() {
        let kind = e.path().extension().map(|x| x.to_owned());
        if kind.as_ref().is_some_and(|x| x == "kicad_sym") && out.symbols.is_empty() {
            out.symbols.push(path.into());
        } else if kind.is_some_and(|x| x == "pretty") && out.footprints.is_empty() {
            out.footprints.push(path.into());
        }
    }
    if out == cc_library::Folders::default() {
        return Err(format!(
            "{} has no .kicad_sym files and no .pretty folders.",
            path.display()
        ));
    }
    Ok(out)
}
impl Work {
    pub fn done(&self) -> &Done {
        &self.done
    }
}
/// The open pins of an autorouting with their reasons, then what else it had to say.
fn why_open(v: &Value) -> Vec<String> {
    let pins = v["open"].as_array().into_iter().flatten().map(|o| {
        let text = |k: &str| o[k].as_str().unwrap_or_default().to_string();
        let net = match text("net") {
            n if n == "0" => "GND".into(),
            n => n,
        };
        format!("{} ({net}): {}", text("pin"), text("why"))
    });
    let more = v["messages"].as_array().into_iter().flatten();
    pins.chain(more.filter_map(|m| Some(m.as_str()?.to_string())))
        .collect()
}
impl AppState {
    pub fn new(session: Session) -> Self {
        let mut s = AppState {
            path: None,
            picker: None,
            notes: Vec::new(),
            unrouted: Vec::new(),
            saved_revision: session.revision(),
            session,
            schematic: Default::default(),
            board: Default::default(),
            sim: Default::default(),
            chat: Default::default(),
            board3d: Default::default(),
            library: Default::default(),
            parts: Default::default(),
            prefs: Default::default(),
            notice: None,
            tone: None,
            saves: 0,
            action: None,
            go: None,
            libraries: Default::default(),
            work: None,
            turn: None,
            warned: None,
        };
        s.schematic.tool = "select".into();
        s.board.tool = "select".into();
        s
    }
    /// Merges the assistant's changes so far into one undo step. If the user changed the project
    /// since then, the steps are no longer on top and stay as they are.
    fn squash_turn(&mut self) {
        if let Some((depth, revision)) = self.turn
            && revision == self.session.revision()
            && self.session.undo_depth() > depth + 1
        {
            self.session.squash(depth);
        }
    }
    /// The assistant finished answering; its next change starts a new undo step.
    pub fn end_turn(&mut self) {
        self.squash_turn();
        self.turn = None;
    }
    /// Is the project between two steps of the assistant's turn? They become one undo step when it ends.
    pub fn in_turn(&self) -> bool {
        self.turn
            .is_some_and(|(_, revision)| revision == self.session.revision())
    }
    /// Something the user should know before going on.
    pub fn warn(&mut self, text: impl Into<String>) {
        (self.notice, self.tone) = (Some(text.into()), Some(Tone::Warning));
    }
    /// Something did not work.
    pub fn fail(&mut self, text: impl Into<String>) {
        (self.notice, self.tone) = (Some(text.into()), Some(Tone::Error));
    }
    /// Runs a command; an error becomes a notice.
    pub fn run(&mut self, id: &str, params: serde_json::Value) -> Option<serde_json::Value> {
        if !matches!(cc_engine::effect(id, &params), Some(Effect::Read)) {
            self.squash_turn();
        }
        match self.session.execute(id, &params) {
            Ok(v) => Some(v),
            Err(e) => {
                self.fail(e.message);
                None
            }
        }
    }
    /// Runs several commands as one undo step; an error becomes a notice and changes nothing.
    pub fn batch(&mut self, cmds: &[(String, Value)]) -> Option<Vec<Value>> {
        if cmds
            .iter()
            .any(|(id, p)| !matches!(cc_engine::effect(id, p), Some(Effect::Read)))
        {
            self.squash_turn();
        }
        self.session
            .batch(cmds)
            .map_err(|e| self.fail(e.message))
            .ok()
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
            self.warn("Another job is running. Wait for it to finish or cancel it.");
            return;
        }
        if !matches!(done, Done::Agent(_)) {
            self.squash_turn();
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
                        if matches!(w.done, Done::Agent(_)) {
                            let depth = match self.turn {
                                Some((d, revision)) if revision == self.session.revision() => d,
                                _ => self.session.undo_depth(),
                            };
                            // The assistant may have undone steps older than its own.
                            let depth = depth.min(session.undo_depth());
                            self.turn = Some((depth, session.revision()));
                        }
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
                if r.as_ref().is_err_and(|e| e.code == "stale") {
                    self.action = Some(("Run again", "route.auto"));
                }
                self.tone = Some(match &r {
                    Ok(v)
                        if v.first().is_some_and(|v| {
                            v["failed"].as_array().is_some_and(|f| !f.is_empty())
                        }) =>
                    {
                        Tone::Warning
                    }
                    Ok(_) => Tone::Good,
                    Err(e) if e.message == "Cancelled" => Tone::Plain,
                    Err(_) => Tone::Error,
                });
                self.notice = Some(match r {
                    Ok(v) => {
                        self.unrouted = v.first().map(why_open).unwrap_or_default();
                        if !self.unrouted.is_empty() {
                            self.action = Some(("Show details", "app.unrouted"));
                        }
                        let failed = v.first().and_then(|v| v["failed"].as_array());
                        let n = failed.map_or(0, Vec::len);
                        match n {
                            0 => "Routing finished".into(),
                            1 => "Routing finished, 1 net is still open".into(),
                            n => format!("Routing finished, {n} nets are still open"),
                        }
                    }
                    Err(e) => e.message,
                });
            }
            Done::Sim => match r {
                Ok(v) => {
                    crate::simulate::finish(self, v.first().unwrap_or(&Value::Null), w.revision)
                }
                Err(e) => {
                    if e.code == "stale" {
                        self.action = Some(("Run again", "sim.run"));
                    }
                    self.fail(e.message);
                }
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
                    if let Some(path) = &self.path {
                        self.prefs.remember(path);
                    }
                    self.saves += u32::from(id == "project.save");
                }
                _ => {
                    if !matches!(cc_engine::effect(id, p), Some(Effect::Read | Effect::File)) {
                        // Edited since then: it differs from the copy on disk.
                        self.saved_revision = u64::MAX;
                    }
                    continue;
                }
            }
            // Undo must not bring another project back: the next save would write it into this one's folder.
            if id != "project.save" {
                self.session.forget_history();
            }
            self.saved_revision = self.session.revision();
        }
    }
    pub fn dirty(&self) -> bool {
        self.session.revision() != self.saved_revision
    }
    /// Asks the user for a path; `None` if they cancel or there are no dialogs.
    pub fn pick(&self, what: crate::pick::Pick) -> Option<std::path::PathBuf> {
        let near = self.path.as_ref().and_then(|p| Some(p.parent()?.into()));
        let start = near.or_else(projects_dir).unwrap_or_default();
        if what == crate::pick::Pick::SaveAs {
            // The dialog falls back to another folder if this one is missing.
            let _ = std::fs::create_dir_all(&start);
        }
        self.picker?(what, &start)
    }
    /// Saves into a new folder, which becomes the project's own.
    pub fn save_as(&mut self) {
        let Some(path) = self.pick(crate::pick::Pick::SaveAs) else {
            return;
        };
        // The dialog has asked before replacing a project.
        let replace = path.join("project.ccraft").exists();
        if replace && Some(&path) == self.path.as_ref() {
            return self.save();
        }
        self.save_to(path, replace);
    }
    /// Writes the project to another folder and goes on with this one.
    pub fn save_copy(&mut self) {
        let Some(path) = self.pick(crate::pick::Pick::SaveAs) else {
            return;
        };
        if Some(&path) == self.path.as_ref() {
            return self.warn("That is the project itself. Choose another name for the copy.");
        }
        // Not in this session: a project without a name would take the one of the copy.
        let mut copy = self.session.clone();
        let q = serde_json::json!({
            "path": path.to_string_lossy(),
            // The dialog has asked before replacing a project.
            "overwrite": path.join("project.ccraft").exists(),
        });
        match copy.execute("project.save", &q) {
            Ok(_) => {
                self.notice = Some(format!("Copy saved: {}", path.display()));
                self.tone = Some(Tone::Good);
            }
            Err(e) => self.fail(e.message),
        }
    }
    /// The first save asks for a place; without dialogs it takes an unused name under `~/Documents/CircuitCraft`.
    pub fn save(&mut self) {
        if self.path.is_none() && self.picker.is_some() {
            return self.save_as();
        }
        let path = match &self.path {
            Some(p) => p.clone(),
            None => {
                let Some(dir) = projects_dir() else {
                    self.fail("The project was not saved: no home folder was found. Set HOME and try again.");
                    return;
                };
                free_path(&dir, &self.session.project().name)
            }
        };
        // Overwriting is allowed only in the project's own folder.
        self.save_to(path, self.path.is_some());
    }
    fn save_to(&mut self, path: std::path::PathBuf, overwrite: bool) {
        let params = serde_json::json!({ "path": path.to_string_lossy(), "overwrite": overwrite });
        if self.run("project.save", params).is_some() {
            self.saved_revision = self.session.revision();
            self.notice = Some(format!("Saved: {}", path.display()));
            self.tone = Some(Tone::Good);
            self.saves += 1;
            self.prefs.remember(&path);
            self.path = Some(path);
        }
    }
    /// Are there parts to search? `None` while the libraries are read.
    pub fn has_libraries(&self) -> Option<bool> {
        let filled = || cc_library::shared().is_some_and(|x| !x.entries.is_empty());
        (!self.libraries.busy()).then(filled)
    }
    /// `true` if the same action was already refused once for exactly the same unsaved work.
    pub fn warned(&mut self, action: &'static str) -> bool {
        let now = (
            action,
            self.session.revision(),
            crate::library::unsaved(self),
        );
        self.warned.replace(now.clone()) == Some(now)
    }
    /// Replaces the project (`project.new`, `project.sample`, `project.open`, `project.import_kicad`) unless it has
    /// unsaved changes.
    pub fn replace(&mut self, id: &str, params: Value) -> bool {
        if self.dirty() {
            self.warn("Save the project first (Cmd+S).");
            return false;
        }
        if !crate::library::unsaved(self).is_empty() && !self.warned("replace") {
            self.warn(
                "A part in the Library has unsaved changes. Save it there; trying again discards it.",
            );
            return false;
        }
        let import = id == "project.import_kicad";
        let path = params["path"].as_str().filter(|_| !import);
        let path = path.map(std::path::PathBuf::from);
        let Some(reply) = self.run(id, params) else {
            return false;
        };
        if let Some(path) = &path {
            self.prefs.remember(path);
        }
        self.path = path;
        self.session.forget_history();
        self.saved_revision = self.session.revision();
        if import {
            // It is not saved as a project of ours yet.
            self.saved_revision = u64::MAX;
            let notes = reply["warnings"].as_array().into_iter().flatten();
            self.notes = notes
                .filter_map(|n| Some(n.as_str()?.to_string()))
                .collect();
        }
        self.library = Default::default();
        self.schematic.selected.clear();
        (self.schematic.fitted, self.schematic.page) = (false, false);
        self.board.selected.clear();
        self.board.fitted = false;
        true
    }
}
/// Project folders in `dir`, sorted by name.
pub fn projects_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut out: Vec<_> = entries
        .map(|e| e.path())
        .filter(|p| p.join("project.ccraft").is_file())
        .collect();
    out.sort();
    out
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
    fn open_replaces_only_a_saved_project() {
        let dir = std::env::temp_dir().join(format!("cc-app-open-{}", std::process::id()));
        let (path, missing) = (dir.join("demo"), dir.join("missing"));
        let mut s = AppState::new(Session::new(cc_model::samples::divider()));
        s.path = Some(path.clone());
        s.save();
        std::fs::create_dir_all(dir.join("not a project")).unwrap();
        assert_eq!(projects_in(&dir), std::slice::from_ref(&path));
        assert!(!s.replace("project.open", json!({"path": missing})));
        assert_eq!((s.path.clone(), s.dirty()), (Some(path.clone()), false));
        assert!(s.replace("project.new", json!({})) && s.path.is_none());
        s.schematic.fitted = true;
        assert!(s.replace("project.open", json!({"path": path})));
        assert_eq!((s.path.clone(), s.dirty()), (Some(path.clone()), false));
        assert!(!s.schematic.fitted);
        assert_eq!(s.prefs.recent, [path.to_string_lossy()]);
        s.run(
            "board.outline",
            json!({"width": 60_000_000, "height": 50_000_000}),
        );
        assert!(!s.replace("project.new", json!({})) && s.dirty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn library_folders_are_recognized_and_read_in_the_background() {
        let dir = std::env::temp_dir().join(format!("cc-app-lib-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("R.pretty")).unwrap();
        let found = library_folder(&dir).unwrap();
        assert_eq!((found.symbols.len(), found.footprints.len()), (0, 1));
        std::fs::remove_dir(dir.join("R.pretty")).unwrap();
        assert!(library_folder(&dir).is_err() && library_folder(&dir.join("no")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        let mut l = Libraries::default();
        let (tx, rx) = channel();
        l.job = Some((Cancel::default(), rx));
        l.poll();
        assert!(l.busy());
        tx.send(Indexing::Detected(found.clone())).unwrap();
        tx.send(Indexing::Done(Err("no space".into()))).unwrap();
        l.poll();
        assert_eq!(
            (l.detected, l.problem),
            (Some(found), Some("no space".into()))
        );
        assert!(l.job.is_none());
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
