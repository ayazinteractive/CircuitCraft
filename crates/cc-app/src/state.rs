use crate::keep::{Claim, Claims, content, real};
use cc_engine::{Access, CommandError, Effect, Session};
use cc_model::{Cancel, Project};
use cc_ui::shell::Tone;
use serde_json::Value;
use std::path::{Path, PathBuf};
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
    /// The project folders that the commands open or write.
    claims: Vec<Claim>,
    /// The session, the result and how many of the commands took effect.
    rx: Receiver<(Session, Outcome, usize)>,
}
/// In the order of the top bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Workspace {
    #[default]
    Schematic,
    Pcb,
    Simulate,
    View3d,
    Library,
}
impl Workspace {
    pub const ALL: [Self; 5] = [
        Self::Schematic,
        Self::Pcb,
        Self::Simulate,
        Self::View3d,
        Self::Library,
    ];
}
/// State shared by all workspaces. The project changes only through engine commands.
pub struct AppState {
    pub session: Session,
    pub schematic: cc_canvas::schematic::State,
    pub board: cc_canvas::board::State,
    pub sim: crate::simulate::Sim,
    pub chat: crate::chat::Chat,
    pub pointer: crate::pointer::Pointer,
    /// The workspace on the screen.
    pub here: Workspace,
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
    /// What was saved and where, whoever asked for it; `Keep::watch` takes it.
    pub saved: Vec<(Arc<Project>, PathBuf)>,
    /// Which project folders are open in other windows.
    pub claims: Claims,
    /// The files in `path` as this program last read or wrote them; `None` if that is not known.
    files: Option<u64>,
    /// The assistant's changes since the last prompt: undo depth before them, revision after them.
    turn: Option<(usize, u64)>,
    /// What the user was last warned about losing: the action and the revision.
    warned: Option<(&'static str, u64)>,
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
fn fault(code: &str, message: impl Into<String>) -> CommandError {
    CommandError {
        code: code.into(),
        message: message.into(),
        field: None,
    }
}
fn in_use(path: &Path) -> String {
    format!(
        "{} is open in another CircuitCraft window. Close it there first.",
        path.display()
    )
}
/// Does this command put another project in the place of this one?
fn replaces(id: &str) -> bool {
    [
        "project.new",
        "project.sample",
        "project.open",
        "project.import_kicad",
    ]
    .contains(&id)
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
        // Settled before the first command can write anywhere.
        let _ = crate::prefs::home();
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
            pointer: Default::default(),
            here: Default::default(),
            board3d: Default::default(),
            library: Default::default(),
            parts: Default::default(),
            prefs: Default::default(),
            notice: None,
            tone: None,
            saved: Vec::new(),
            claims: Default::default(),
            files: None,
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
    /// Something worked.
    pub fn good(&mut self, text: impl Into<String>) {
        (self.notice, self.tone) = (Some(text.into()), Some(Tone::Good));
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
        let (done, claims) = match done {
            Done::Agent(request) => match self.reserve(&cmds) {
                Ok(claims) => (Done::Agent(request), claims),
                Err(e) => return request.answer(Err(e)),
            },
            done => {
                self.squash_turn();
                (done, Vec::new())
            }
        };
        let cancel = Cancel::default();
        access.cancel = cancel.clone();
        let mut copy = self.session.clone();
        let (tx, rx) = channel();
        let list = cmds.clone();
        std::thread::spawn(move || {
            let mut count = 0;
            let r = if batch {
                let r = copy.batch_with(&list, &access);
                count = r.as_ref().map_or(0, Vec::len);
                r
            } else {
                let one = |(id, p): &(String, Value)| {
                    let r = copy.execute_with(id, p, &access);
                    count += usize::from(r.is_ok());
                    r
                };
                list.iter().map(one).collect()
            };
            let _ = tx.send((copy, r, count));
        });
        self.work = Some(Work {
            label: label.into(),
            cancel,
            cmds,
            base: self.session.project().clone(),
            revision: self.session.revision(),
            done,
            claims,
            rx,
        });
    }
    /// For the assistant, what the user is asked before the project is replaced or saved elsewhere: an error if work
    /// would be lost, else the claims on the folders.
    fn reserve(&self, cmds: &[(String, Value)]) -> Result<Vec<Claim>, CommandError> {
        let (mut dirty, mut claims) = (self.dirty(), Vec::<Claim>::new());
        for (id, p) in cmds {
            let save = id == "project.save";
            if !save && !replaces(id) {
                dirty |= !matches!(cc_engine::effect(id, p), Some(Effect::Read | Effect::File));
                continue;
            }
            if dirty && !save {
                return Err(fault(
                    "unsaved",
                    "The open project has unsaved changes, which would be lost. Save it first with project.save, or \
                     ask the user what to do with them.",
                ));
            }
            dirty = id == "project.import_kicad";
            let Some(path) = p["path"].as_str().map(Path::new).filter(|_| !dirty) else {
                continue;
            };
            if save && self.is_own(path) && self.changed_on_disk() {
                return Err(fault(
                    "changed",
                    "Another program changed the files of this project after they were opened. Ask the user to save the \
                     project or to go back to the files.",
                ));
            }
            if !claims.iter().any(|c| c.is_for(&self.claims, path)) {
                let claim = self.claims.get(path);
                claims.push(claim.ok_or_else(|| fault("in_use", in_use(path)))?);
            }
        }
        Ok(claims)
    }
    fn is_own(&self, path: &Path) -> bool {
        self.path.as_ref().is_some_and(|p| real(p) == real(path))
    }
    /// Did another program write into the project's folder since it was opened or saved here?
    pub fn changed_on_disk(&self) -> bool {
        let now = self.files.and(self.path.as_deref()).and_then(content);
        now.is_some() && now != self.files
    }
    /// Takes the folder in `path` as the project's own. `false` if another program has it: then this project has no
    /// folder and is not saved.
    pub fn settle(&mut self) -> bool {
        let got = self.path.as_ref().map(|p| self.claims.get(p));
        self.files = self.path.as_deref().and_then(content);
        let lost = matches!(got, Some(None));
        self.claims.held = got.flatten();
        if lost {
            (self.path, self.files, self.saved_revision) = (None, None, u64::MAX);
        }
        !lost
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
        // The user went on working, or opened another project.
        let moved = !Arc::ptr_eq(&w.base, self.session.project());
        let mut stale = false;
        let r = match got {
            None => Err(fault("failed", "The job stopped unexpectedly. Try again.")),
            Some((session, r, count)) => {
                let did = w.cmds.get(..count).unwrap_or_default();
                let changed =
                    !Arc::ptr_eq(session.project(), &w.base) || did.iter().any(|c| replaces(&c.0));
                stale = changed && moved;
                if stale {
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
                    if !moved && !self.track_files(did, w.claims) {
                        self.warn(
                            "The project's folder is open in another CircuitCraft window. Save this one elsewhere.",
                        );
                        self.action = Some(("Save as…", "app.save_as"));
                    }
                    r
                }
            }
        };
        // Files stay written when the rest of the job does not count.
        let unsure = stale || if r.is_ok() { moved } else { w.cmds.len() > 1 };
        let saves = |(id, p): &(String, Value)| {
            id == "project.save" && p["path"].as_str().is_some_and(|p| self.is_own(p.as_ref()))
        };
        if unsure && w.cmds.iter().any(saves) {
            self.saved_revision = u64::MAX;
            self.files = self.path.as_deref().and_then(content);
            self.warn(
                "The files may have another state of the project than the one here. Save it again.",
            );
            self.action = Some(("Save", "project.save"));
        }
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
    /// The program ends: stops the running job, so that nothing of it stays behind.
    pub fn stop_work(&mut self) {
        // By the clock: short sleeps take much longer on a busy computer.
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 1 {
            self.poll_work();
            let Some(w) = &self.work else { return };
            w.cancel.cancel();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    /// Updates the path and the "saved" state after commands that open, save or replace the project.
    /// `false` if its folder went to another program.
    fn track_files(&mut self, cmds: &[(String, Value)], claims: Vec<Claim>) -> bool {
        let (mut saved, mut moved) = (false, false);
        for (id, p) in cmds {
            if id != "project.save" && !replaces(id) {
                if !matches!(cc_engine::effect(id, p), Some(Effect::Read | Effect::File)) {
                    // Edited since then: it differs from the copy on disk.
                    self.saved_revision = u64::MAX;
                }
                continue;
            }
            (saved, moved) = (id == "project.save", true);
            // An import is not saved as a project of ours yet.
            let import = id == "project.import_kicad";
            self.path = p["path"].as_str().filter(|_| !import).map(Into::into);
            if let Some(path) = &self.path {
                self.prefs.remember(path);
            }
            // Undo must not bring another project back: the next save would write it into this one's folder.
            if !saved {
                self.session.forget_history();
                self.sim = Default::default();
            }
            self.saved_revision = if import {
                u64::MAX
            } else {
                self.session.revision()
            };
        }
        if !moved {
            return true;
        }
        if let Some(path) = self.path.clone() {
            if saved {
                self.chat.saved = Some(path.clone());
            }
            let claim = claims.into_iter().find(|c| c.is_for(&self.claims, &path));
            self.claims.held = claim.or(self.claims.held.take());
            if saved && !self.dirty() {
                self.saved.push((self.session.project().clone(), path));
            }
        }
        self.settle()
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
        if replace && self.is_own(&path) {
            return self.save();
        }
        self.save_to(path, replace);
    }
    /// Writes the project to another folder and goes on with this one.
    pub fn save_copy(&mut self) {
        let Some(path) = self.pick(crate::pick::Pick::SaveAs) else {
            return;
        };
        if self.is_own(&path) {
            return self.warn("That is the project itself. Choose another name for the copy.");
        }
        // Held until the copy is written.
        let Some(_claim) = self.claims.get(&path) else {
            return self.fail(in_use(&path));
        };
        // Not in this session: a project without a name would take the one of the copy.
        let mut copy = self.session.clone();
        let q = serde_json::json!({
            "path": path.to_string_lossy(),
            // The dialog has asked before replacing a project.
            "overwrite": path.join("project.ccraft").exists(),
        });
        match copy.execute("project.save", &q) {
            Ok(_) => {
                self.good(format!("Copy saved: {}", path.display()));
            }
            Err(e) => self.fail(format!("The copy was not saved: {}", e.message)),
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
    fn save_to(&mut self, path: PathBuf, overwrite: bool) {
        let own = self.is_own(&path);
        let Some(claim) = self.claims.get(&path) else {
            if own {
                self.saved_revision = u64::MAX;
            }
            self.action = Some(("Save as…", "app.save_as"));
            return self.fail(in_use(&path));
        };
        if own && self.changed_on_disk() && !self.warned("overwrite") {
            self.action = Some(("Open the files", "app.revert"));
            return self.warn(
                "Not saved: another program changed the files of this project. Saving again replaces them.",
            );
        }
        let gone = own && self.files.is_some() && !path.exists();
        let params = serde_json::json!({ "path": path.to_string_lossy(), "overwrite": overwrite });
        if let Err(e) = self.session.execute("project.save", &params) {
            if self.picker.is_some() {
                self.action = Some(("Save as…", "app.save_as"));
            }
            return self.fail(format!("The project was not saved: {}", e.message));
        }
        self.saved_revision = self.session.revision();
        let work = self.session.project().clone();
        self.saved.push((work, path.clone()));
        self.prefs.remember(&path);
        self.claims.held = Some(claim);
        self.path = Some(path.clone());
        self.chat.saved = Some(path.clone());
        if !self.settle() {
            return self.fail(in_use(&path));
        }
        if gone {
            return self.warn(format!(
                "Saved: {}. The folder was gone and was made again.",
                path.display()
            ));
        }
        self.good(format!("Saved: {}", path.display()));
    }
    /// Are there parts to search? `None` while the libraries are read.
    pub fn has_libraries(&self) -> Option<bool> {
        let filled = || cc_library::shared().is_some_and(|x| !x.entries.is_empty());
        (!self.libraries.busy()).then(filled)
    }
    /// `true` if the same action was already refused once for exactly the same unsaved work.
    pub fn warned(&mut self, action: &'static str) -> bool {
        let now = (action, self.session.revision());
        self.warned.replace(now) == Some(now)
    }
    /// Replaces the project (`project.new`, `project.sample`, `project.open`, `project.import_kicad`) unless it has
    /// unsaved changes.
    pub fn replace(&mut self, id: &str, params: Value) -> bool {
        self.swap(id, params, true)
    }
    /// Opens the project in a folder that does not become its own.
    pub fn open_copy(&mut self, dir: &Path) -> bool {
        self.swap("project.open", serde_json::json!({ "path": dir }), false)
    }
    fn swap(&mut self, id: &str, params: Value, own: bool) -> bool {
        if self.dirty() {
            self.warn("The project has unsaved changes. Save it first.");
            self.action = Some(("Save", "project.save"));
            return false;
        }
        if let Some(part) = crate::library::unsaved(self).first() {
            self.warn(format!(
                "The part {} in the Library has unsaved changes. Save it there first.",
                part.name
            ));
            self.action = Some(("Open the Library", "library.show"));
            return false;
        }
        let import = id == "project.import_kicad";
        let path = params["path"].as_str().filter(|_| own && !import);
        let path = path.map(PathBuf::from);
        let claim = path.as_ref().and_then(|p| self.claims.get(p));
        if let (Some(path), None) = (&path, &claim) {
            self.fail(in_use(path));
            return false;
        }
        let Some(reply) = self.run(id, params) else {
            return false;
        };
        if let Some(path) = &path {
            self.prefs.remember(path);
        }
        (self.path, self.claims.held) = (path, claim);
        self.session.forget_history();
        self.saved_revision = self.session.revision();
        self.settle();
        if import {
            // It is not saved as a project of ours yet.
            self.saved_revision = u64::MAX;
            let notes = reply["warnings"].as_array().into_iter().flatten();
            self.notes = notes
                .filter_map(|n| Some(n.as_str()?.to_string()))
                .collect();
        }
        // The result of a running job belongs to the project that is gone; only the assistant still gets its answer.
        if let Some(w) = &self.work {
            w.cancel.cancel();
        }
        self.work = self.work.take_if(|w| matches!(w.done, Done::Agent(_)));
        self.sim = Default::default();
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
    Some(crate::prefs::home()?.join("Documents/CircuitCraft"))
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
    fn size(width: i64) -> Value {
        json!({"width": width * 1_000_000, "height": 50_000_000})
    }
    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("cc-app-{name}-{}", std::process::id()))
    }
    /// A window with the sample, saved in `dir/name`.
    fn window(dir: &Path, name: &str) -> AppState {
        let mut s = AppState::new(Session::new(cc_model::samples::divider()));
        s.claims = Claims::new(Some(dir.join("kept")));
        s.save_to(dir.join(name), false);
        assert!(!s.dirty(), "{:?}", s.notice);
        s
    }
    /// One call of the assistant; the user does `meanwhile` while it runs.
    fn assistant(
        s: &mut AppState,
        cmds: &[(&str, Value)],
        meanwhile: impl FnOnce(&mut AppState),
    ) -> Outcome {
        use cc_mcp::Host as _;
        let server = cc_mcp::bridge::Server::start(|| {}).unwrap();
        let (addr, token) = (server.addr().to_string(), server.token().to_owned());
        let cmds: Vec<_> = cmds
            .iter()
            .map(|c| (c.0.to_string(), c.1.clone()))
            .collect();
        let agent = std::thread::spawn(move || {
            let mut r = cc_mcp::bridge::Remote::connect(&addr, &token).unwrap();
            match &cmds[..] {
                [(id, p)] => r.execute(id, p).map(|v| vec![v]),
                all => r.batch(all),
            }
        });
        let mut meanwhile = Some(meanwhile);
        while !agent.is_finished() {
            if let Some(r) = server.try_recv() {
                let (cmds, batch) = (r.commands.clone(), r.batch);
                s.start("t", cmds, batch, Access::default(), Done::Agent(r));
                if let Some(f) = meanwhile.take() {
                    f(s);
                }
            }
            s.poll_work();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        agent.join().unwrap()
    }
    fn to(path: &Path) -> Value {
        json!({"path": path, "overwrite": true})
    }
    #[test]
    fn two_windows_never_write_into_one_folder() {
        let dir = temp("two");
        let (a, b) = (window(&dir, "a"), window(&dir, "b"));
        let (mut a, mut b) = (a, b);
        let saved = content(&dir.join("a"));
        b.run("board.outline", size(61)).unwrap();
        b.save_to(dir.join("a"), true);
        let refused = |s: &mut AppState| {
            let text = s.notice.take().unwrap_or_default();
            assert!(
                text.contains("open in another CircuitCraft window"),
                "{text}"
            );
        };
        refused(&mut b);
        assert!(b.dirty() && b.path == Some(dir.join("b")));
        b.picker = Some(|_, _| Some(temp("two").join("a")));
        b.save_copy();
        refused(&mut b);
        b.save();
        assert!(!b.replace("project.open", to(&dir.join("a"))));
        // The assistant is told the same.
        for id in ["project.save", "project.open"] {
            let e = assistant(&mut b, &[(id, to(&dir.join("a")))], |_| {}).unwrap_err();
            assert_eq!(e.code, "in_use", "{id}");
        }
        assert_eq!(content(&dir.join("a")), saved);
        // What the assistant opens or saves is taken from then on, and the folder before is free.
        let only = json!({"path": dir.join("a")});
        a.replace("project.new", json!({}));
        assistant(&mut b, &[("project.open", only)], |_| {}).unwrap();
        assert!(!b.dirty() && !a.replace("project.open", json!({"path": dir.join("a")})));
        assert!(a.replace("project.open", json!({"path": dir.join("b")})));
        assistant(
            &mut b,
            &[("project.save", json!({"path": dir.join("c")}))],
            |_| {},
        )
        .unwrap();
        assert!(!b.dirty() && b.path == Some(dir.join("c")));
        a.save_to(dir.join("c"), true);
        refused(&mut a);
        // Lost behind its back: the work stays unsaved. Windows does not let the lock file go.
        #[cfg(unix)]
        {
            std::fs::remove_dir_all(dir.join("kept")).unwrap();
            let other = Claims::new(Some(dir.join("kept")));
            let _held = other.get(&dir.join("c")).unwrap();
            b.save();
            refused(&mut b);
            assert!(b.dirty());
        }
        drop((a, b));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn the_assistant_loses_no_unsaved_work() {
        let dir = temp("agent");
        let mut s = window(&dir, "a");
        std::fs::create_dir_all(&dir).unwrap();
        let board = dir.join("x.kicad_pcb");
        s.run("export.kicad_pcb", json!({"path": board})).unwrap();
        s.run("board.outline", size(61)).unwrap();
        for id in ["project.new", "project.sample", "project.open"] {
            let q = if id == "project.open" {
                json!({"path": dir.join("a")})
            } else {
                json!({})
            };
            assert_eq!(
                assistant(&mut s, &[(id, q)], |_| {}).unwrap_err().code,
                "unsaved"
            );
        }
        assert!(s.dirty() && s.session.can_undo());
        let a = dir.join("a");
        // The user goes on while the assistant saves: that is not in the files.
        let work = |s: &mut AppState| _ = s.run("board.outline", size(62));
        assistant(&mut s, &[("project.save", to(&a))], work).unwrap();
        assert!(s.dirty() && s.path.as_ref() == Some(&a));
        // Even if the user saves in between, the files have the assistant's state in the end.
        let cmds = [("board.outline", size(70)), ("project.save", to(&a))];
        let e = assistant(&mut s, &cmds, |s| {
            s.run("board.outline", size(63)).unwrap();
            s.save();
        });
        assert_eq!(e.unwrap_err().code, "stale");
        assert!(s.dirty() && s.notice.take().unwrap().contains("Save it again"));
        s.save();
        assert!(!s.dirty(), "{:?}", s.notice);
        // Saved, and then the rest failed: the files are ahead of the project here.
        let cmds = [
            ("board.outline", size(71)),
            ("project.save", to(&a)),
            ("board.outline", json!({})),
        ];
        assert!(assistant(&mut s, &cmds, |_| {}).is_err());
        assert!(s.dirty());
        s.save();
        // An import has no folder yet: the next save must not go over the project that was open.
        let q = json!({"path": board});
        assistant(&mut s, &[("project.import_kicad", q)], |_| {}).unwrap();
        assert!(s.path.is_none() && s.dirty() && !s.session.can_undo());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn files_changed_or_gone_behind_the_program() {
        let dir = temp("behind");
        let mut s = window(&dir, "a");
        let mut other = Session::new((**s.session.project()).clone());
        other.execute("board.outline", &size(80)).unwrap();
        other.execute("project.save", &to(&dir.join("a"))).unwrap();
        let theirs = content(&dir.join("a"));
        s.run("board.outline", size(61)).unwrap();
        s.save();
        assert!(s.dirty() && s.notice.take().unwrap().contains("another program"));
        let e = assistant(&mut s, &[("project.save", to(&dir.join("a")))], |_| {});
        assert_eq!(e.unwrap_err().code, "changed");
        assert_eq!(content(&dir.join("a")), theirs);
        s.save();
        assert!(!s.dirty() && content(&dir.join("a")) != theirs);
        std::fs::remove_dir_all(dir.join("a")).unwrap();
        s.save();
        assert!(s.notice.take().unwrap().contains("made again"));
        assert_eq!(
            cc_model::io::load(&dir.join("a")).unwrap().name,
            s.session.project().name
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |m| {
                let to = std::fs::Permissions::from_mode(m);
                std::fs::set_permissions(dir.join("a"), to).unwrap();
            };
            s.run("board.outline", size(64)).unwrap();
            mode(0o500);
            // The superuser may write everywhere.
            let locked = std::fs::write(dir.join("a/x"), "").is_err();
            s.save();
            mode(0o700);
            assert!(!locked || s.dirty(), "{:?}", s.notice);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn another_project_shows_nothing_of_the_one_before() {
        let new: [fn(&mut AppState); 2] = [
            |s| assert!(s.replace("project.new", json!({}))),
            |s| _ = assistant(s, &[("project.new", json!({}))], |_| {}).unwrap(),
        ];
        for new in new {
            let mut s = AppState::new(Session::new(cc_model::samples::divider()));
            s.sim.data = Some(Default::default());
            new(&mut s);
            assert!(s.sim.data.is_none());
        }
        // A job that is still running is stopped, and its result is dropped.
        let mut s = AppState::new(Session::new(cc_model::samples::divider()));
        s.start(
            "r",
            vec![("erc.run".into(), json!({}))],
            false,
            Access::default(),
            Done::Sim,
        );
        let cancel = s.work.as_ref().unwrap().cancel.clone();
        assert!(s.replace("project.new", json!({})));
        assert!(s.work.is_none() && cancel.is_cancelled());
        // Quitting does not wait longer than a second for a job that does not listen.
        route(&mut s);
        let (_open, rx) = channel();
        let w = s.work.as_mut().unwrap();
        w.rx = rx;
        let (cancel, start) = (w.cancel.clone(), std::time::Instant::now());
        s.stop_work();
        assert!(cancel.is_cancelled() && start.elapsed().as_secs() < 5);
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
