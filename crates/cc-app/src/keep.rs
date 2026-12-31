//! What is kept on this computer outside the project folders, beside the preferences:
//! `recovery/` has a copy of unsaved work of every running program, `history/` the earlier saves of each project,
//! `logs/` a file for each crash, `open/` a lock file for each open project. Nothing of it is sent anywhere.
use crate::library::{self, Draft};
use cc_model::{Project, io};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds between two copies of unsaved work.
const EVERY: f64 = 120.0;
/// Earlier saves that are kept of each project.
const SAVES: usize = 20;
const ABOUT: &str = "about.json";
/// Unsaved drafts of the part editor, beside the project of a recovery copy.
const DRAFTS: &str = "drafts.json";

/// Describes a copy. It is written last, so a folder without it is not complete.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub name: String,
    /// Milliseconds since 1970.
    pub time: u64,
    /// The folder the project was saved in; none if it never was.
    pub path: Option<PathBuf>,
    /// "12 parts, 3 sheets"
    pub detail: String,
    /// Why the program stopped.
    pub log: Option<PathBuf>,
}
impl About {
    fn of(p: &Project, time: u64) -> Self {
        use cc_look::text::count;
        let symbols = p.sheets.values().flat_map(|s| s.symbols.values());
        let parts = symbols.filter(|y| !y.designator.starts_with('#')).count();
        About {
            name: p.name.clone(),
            time,
            detail: [count(parts, "part"), count(p.sheets.len(), "sheet")].join(", "),
            ..Default::default()
        }
    }
}
/// A copy of a project, in the folder `project` below `dir`.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub dir: PathBuf,
    pub about: About,
}
impl Copy {
    pub fn project(&self) -> PathBuf {
        self.dir.join("project")
    }
    /// The unsaved drafts of the part editor in this copy.
    pub fn drafts(&self) -> Result<Vec<Draft>, String> {
        match fs::read(self.dir.join(DRAFTS)) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.to_string()),
        }
    }
    /// Moves drafts that could not be read out of the copy, which goes away with the next save. Returns their place.
    pub fn save_drafts(&self) -> Result<PathBuf, String> {
        let kept = self.dir.parent().and_then(Path::parent);
        let to = kept.unwrap_or(&self.dir).join("unread");
        let name = self.dir.file_name().unwrap_or_default();
        let file = to.join(format!("drafts-{}.json", name.display()));
        let done = fs::create_dir_all(&to).and_then(|()| fs::copy(self.dir.join(DRAFTS), &file));
        done.map(|_| file).map_err(|e| e.to_string())
    }
    /// `None` only if there is no complete project in `dir`. A lost description is made from the project.
    fn find(dir: PathBuf) -> Option<Self> {
        let text = fs::read(dir.join(ABOUT)).unwrap_or_default();
        let about = serde_json::from_slice(&text).ok();
        if let Some(about) = about.filter(|a: &About| a.time > 0) {
            return Some(Copy { dir, about });
        }
        let project = dir.join("project");
        // What cannot be looked at may be there.
        let mut files = ["project.ccraft", "save.commit"]
            .map(|f| project.join(f))
            .into_iter();
        let main = files.find(|f| f.try_exists().unwrap_or(true))?;
        let changed = fs::metadata(main).and_then(|m| m.modified());
        let time = changed.map_or_else(|_| now(), millis);
        let about = match io::load(&project) {
            Ok(p) => About::of(&p, time),
            Err(e) => About {
                name: "A project that cannot be read".into(),
                time,
                detail: e,
                ..Default::default()
            },
        };
        Some(Copy { dir, about })
    }
    fn write(dir: &Path, p: &Project, path: Option<PathBuf>, log: Option<PathBuf>) -> Fallible {
        Self::write_with(dir, p, &[], path, log)
    }
    fn write_with(
        dir: &Path,
        p: &Project,
        drafts: &[Draft],
        path: Option<PathBuf>,
        log: Option<PathBuf>,
    ) -> Fallible {
        io::save(p, &dir.join("project"))?;
        let mut about = About {
            path,
            log,
            ..About::of(p, now())
        };
        if drafts.is_empty() {
            let _ = fs::remove_file(dir.join(DRAFTS));
        } else {
            let names: Vec<_> = drafts.iter().map(|d| d.part.name.as_str()).collect();
            about.detail += &format!(", with unsaved work on {}", names.join(", "));
            put(&dir.join(DRAFTS), drafts)?;
        }
        put(&dir.join(ABOUT), &about)
    }
}
/// Writes the file whole or not at all.
fn put<T: Serialize + ?Sized>(file: &Path, what: &T) -> Fallible {
    let text = serde_json::to_vec_pretty(what).map_err(|e| e.to_string())?;
    let tmp = file.with_extension("tmp");
    let done = File::create(&tmp)
        .and_then(|mut f| f.write_all(&text).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&tmp, file));
    done.map_err(|e| format!("{}: {e}", file.display()))
}
type Fallible = Result<(), String>;

/// The work that the panic hook saves.
struct Unsaved {
    logs: PathBuf,
    /// The folder of this program in `recovery/`.
    dir: PathBuf,
    work: Option<Work>,
}
/// The project, its folder and the drafts of the part editor, if there are unsaved changes.
type Work = (Arc<Project>, Option<PathBuf>, Arc<Vec<Draft>>);
/// The revision of the project, and how often the drafts have changed.
type Stamp = (u64, u64);
static UNSAVED: Mutex<Option<Unsaved>> = Mutex::new(None);

/// Saves the unsaved work and writes a log before the program ends because of a fault in it.
pub fn catch_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        if let Ok(guard) = UNSAVED.try_lock()
            && let Some(u) = &*guard
        {
            let text = format!(
                "CircuitCraft {} on {} {}\n{info}\n\n{}\n",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                std::backtrace::Backtrace::force_capture()
            );
            let log = u.logs.join(format!("crash-{}.txt", now()));
            let written = fs::create_dir_all(&u.logs).and_then(|()| fs::write(&log, text));
            if let Some((p, path, drafts)) = &u.work {
                let log = written.is_ok().then_some(log);
                let done = Copy::write_with(&u.dir, p, drafts, path.clone(), log);
                if let Err(e) = done {
                    eprintln!("The unsaved work was not kept: {e}");
                }
            }
        }
    }));
}

/// Differs from every state, so the next one is copied.
const NEVER: Stamp = (u64::MAX, u64::MAX);
/// Without a folder nothing is kept.
#[derive(Default)]
pub struct Keep {
    dir: Option<PathBuf>,
    /// The place of this program in `recovery/`; the lock says that the program is running.
    own: Option<(PathBuf, File)>,
    /// What the panic hook knows: state, folder and whether there are unsaved changes.
    seen: Option<(Stamp, Option<PathBuf>, bool)>,
    /// The state that `recovery/` has.
    copied: Option<Stamp>,
    /// The unsaved drafts of the part editor as last seen, and how often they changed.
    drafts: (Arc<Vec<Draft>>, u64),
    /// When the next copy is due.
    due: Option<f64>,
    /// The last copy for `recovery/` was not written.
    failed: bool,
    /// What went wrong since `watch` was last called.
    problem: Option<String>,
    /// The newest folder in `history/`.
    last: u64,
    /// `true`: writes to `recovery/`.
    jobs: Vec<(bool, JoinHandle<Fallible>)>,
}
impl Keep {
    pub fn new(dir: Option<PathBuf>) -> Self {
        let mut keep = Keep {
            dir,
            ..Default::default()
        };
        keep.settle_in();
        keep.tell(None);
        keep
    }
    /// Makes the place of this program in `recovery/`, unless it has one.
    fn settle_in(&mut self) {
        if let (Some(dir), None) = (&self.dir, &self.own) {
            let own = dir.join(format!("recovery/{}-{}", now(), std::process::id()));
            self.own = fs::create_dir_all(&own)
                .ok()
                .and_then(|()| Some((own.clone(), lock(&own.join("lock"))?)));
        }
    }
    pub fn logs(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join("logs"))
    }
    fn tell(&self, work: Option<Work>) {
        if let (Some(logs), Some((dir, _)), Ok(mut u)) = (self.logs(), &self.own, UNSAVED.lock()) {
            let dir = dir.clone();
            *u = Some(Unsaved { logs, dir, work });
        }
    }
    /// Unsaved work of programs that ended without a goodbye, newest first. Their place is ours from now on.
    pub fn crashed(&mut self) -> Vec<Crashed> {
        let Some(dir) = &self.dir else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for e in fs::read_dir(dir.join("recovery"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let dir = e.path();
            // A running program holds the lock.
            if self.own.as_ref().is_some_and(|o| o.0 == dir) {
                continue;
            }
            let Some(lock) = lock(&dir.join("lock")) else {
                continue;
            };
            match Copy::find(dir.clone()) {
                Some(copy) => out.push(Crashed { copy, lock }),
                None => {
                    drop(lock);
                    let _ = fs::remove_dir_all(&dir);
                }
            }
        }
        out.sort_by_key(|c| std::cmp::Reverse(c.copy.about.time));
        out
    }
    /// The restored work stays where it is until it is saved or discarded.
    pub fn adopt(&mut self, c: Crashed) {
        self.clear();
        if let Some((old, lock)) = self.own.replace((c.copy.dir, c.lock)) {
            drop(lock);
            let _ = fs::remove_dir_all(old);
        }
        // Not a revision, so the next change is copied and a save removes the copy.
        (self.seen, self.copied) = (None, Some(NEVER));
        self.tell(None);
    }
    /// Called every frame. Returns what went wrong and when to look again.
    pub fn watch(
        &mut self,
        s: &mut crate::state::AppState,
        now: f64,
    ) -> (Option<String>, Option<f64>) {
        let saved = std::mem::take(&mut s.saved);
        if self.dir.is_none() {
            return (None, None);
        }
        self.collect(false);
        let stamp = self.stamp(s);
        let state = (stamp, s.path.clone(), self.unsaved(s));
        if self.seen.as_ref() != Some(&state) {
            let work = state.2.then(|| {
                let (p, path) = (s.session.project().clone(), s.path.clone());
                (p, path, self.drafts.0.clone())
            });
            self.tell(work);
            self.seen = Some(state.clone());
        }
        for (p, path) in saved {
            self.remember(&p, &path);
        }
        if !state.2 {
            self.due = None;
            if self.copied.is_some() && self.jobs.is_empty() {
                self.clear();
            }
        } else if self.copied == Some(state.0) && !self.failed {
            self.due = None;
        } else if now >= *self.due.get_or_insert(now + EVERY) {
            if std::mem::take(&mut self.failed) {
                self.copied = Some(NEVER);
            }
            self.copy_now(s);
        }
        let mut wait = self.due.map(|d| d - now);
        if !self.jobs.is_empty() {
            // To hear how they ended.
            wait = Some(wait.map_or(0.5, |w| w.min(0.5)));
        }
        (self.problem.take().map(missed), wait)
    }
    fn stamp(&mut self, s: &crate::state::AppState) -> Stamp {
        if !library::same_drafts(s, &self.drafts.0) {
            self.drafts = (Arc::new(library::drafts(s)), self.drafts.1 + 1);
        }
        (s.session.revision(), self.drafts.1)
    }
    /// Is there anything to lose? After `stamp`.
    fn unsaved(&self, s: &crate::state::AppState) -> bool {
        s.dirty() || !self.drafts.0.is_empty()
    }
    /// Copies unsaved work to `recovery/` in the background, also before something that may go wrong.
    pub fn copy_now(&mut self, s: &crate::state::AppState) {
        let stamp = self.stamp(s);
        // An older copy that is still being written must not end after this one.
        let writing = self.jobs.iter().any(|j| j.0);
        if self.dir.is_none() || !self.unsaved(s) || self.copied == Some(stamp) || writing {
            return;
        }
        if self.own.is_none() {
            self.settle_in();
            self.seen = None;
        }
        (self.copied, self.due, self.failed) = (Some(stamp), None, false);
        if let Some((dir, _)) = &self.own {
            let (dir, p, path) = (dir.clone(), s.session.project().clone(), s.path.clone());
            let drafts = self.drafts.0.clone();
            let job = std::thread::spawn(move || Copy::write_with(&dir, &p, &drafts, path, None));
            self.jobs.push((true, job));
        } else {
            self.failed = true;
            self.problem = Some("its folder could not be made".into());
        }
    }
    /// The program ends with unsaved work: the copy has to be there now.
    pub fn copy_last(&mut self, s: &crate::state::AppState) -> Fallible {
        self.wait();
        if self.failed {
            self.copied = Some(NEVER);
        }
        self.problem = None;
        self.copy_now(s);
        self.wait();
        self.problem.take().map_or(Ok(()), Err)
    }
    fn collect(&mut self, all: bool) {
        for (recovery, job) in self.jobs.extract_if(.., |j| all || j.1.is_finished()) {
            let done = job.join().unwrap_or(Err("it stopped unexpectedly".into()));
            if let Err(e) = done {
                self.failed |= recovery;
                self.problem = Some(e);
            }
        }
    }
    pub fn wait(&mut self) {
        self.collect(true);
    }
    /// Removes the copy of this program's work: it is saved, or the user does not want it.
    fn clear(&mut self) {
        self.wait();
        (self.copied, self.failed) = (None, false);
        if let Some((dir, _)) = &self.own {
            for file in [ABOUT, DRAFTS] {
                let _ = fs::remove_file(dir.join(file));
            }
            let _ = fs::remove_dir_all(dir.join("project"));
        }
    }
    /// The user closed the program.
    pub fn end(&mut self) {
        self.clear();
        self.tell(None);
        if let Some((dir, lock)) = self.own.take() {
            drop(lock);
            let _ = fs::remove_dir_all(dir);
        }
    }
    /// Keeps this state of the project that belongs to the folder `path` among its earlier saves.
    pub fn remember(&mut self, p: &Arc<Project>, path: &Path) {
        let Some(all) = place(self.dir.as_deref(), "history", path) else {
            return;
        };
        self.last = now().max(self.last + 1);
        let (p, path, dir) = (
            p.clone(),
            Some(path.to_path_buf()),
            all.join(self.last.to_string()),
        );
        let job = std::thread::spawn(move || {
            let done = Copy::write(&dir, &p, path, None);
            if done.is_err() {
                let _ = fs::remove_dir_all(&dir);
            }
            // What a program that was ended left half written; a younger one may still be at work.
            for e in fs::read_dir(&all).into_iter().flatten().flatten() {
                let time = e.file_name().to_str().and_then(|n| n.parse::<u64>().ok());
                if time.is_some_and(|t| t + 3_600_000 < now()) && Copy::find(e.path()).is_none() {
                    let _ = fs::remove_dir_all(e.path());
                }
            }
            done?;
            for old in earlier(&all).into_iter().skip(SAVES) {
                let _ = fs::remove_dir_all(old.dir);
            }
            Ok(())
        });
        self.jobs.push((false, job));
    }
    /// `remember` for work that is about to be replaced: an error means that it was not kept.
    pub fn remember_now(&mut self, p: &Arc<Project>, path: &Path) -> Fallible {
        self.wait();
        let other = self.problem.take();
        self.remember(p, path);
        self.wait();
        std::mem::replace(&mut self.problem, other).map_or(Ok(()), Err)
    }
    /// The earlier saves of the project in this folder, newest first.
    pub fn history(&mut self, path: &Path) -> Vec<Copy> {
        self.wait();
        place(self.dir.as_deref(), "history", path).map_or(Vec::new(), |d| earlier(&d))
    }
}
fn place(dir: Option<&Path>, kind: &str, path: &Path) -> Option<PathBuf> {
    let id = cc_model::samples::part_id(&real(path).to_string_lossy());
    Some(dir?.join(kind).join(format!("{:032x}", id.0)))
}
/// The path without links, also of a folder that is not there yet.
pub fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| match (path.parent(), path.file_name()) {
        (Some(up), Some(name)) => real(up).join(name),
        _ => path.into(),
    })
}
/// A project folder that this program has for itself until the last clone is dropped.
#[derive(Clone)]
pub struct Claim {
    place: Option<PathBuf>,
    /// None if no lock file can be made: the project can still be used.
    #[cfg_attr(not(unix), expect(dead_code, reason = "it is held, not read"))]
    lock: Option<Arc<File>>,
}
impl Claim {
    pub fn is_for(&self, claims: &Claims, path: &Path) -> bool {
        self.place == claims.place(path)
    }
    /// Is the lock file still the one that is locked?
    fn holds(&self) -> bool {
        #[cfg(unix)]
        if let (Some(place), Some(lock)) = (&self.place, &self.lock) {
            use std::os::unix::fs::MetadataExt as _;
            let id = |m: std::io::Result<fs::Metadata>| m.map(|m| (m.dev(), m.ino())).ok();
            return id(fs::metadata(place)) == id(lock.metadata());
        }
        true
    }
}
/// Says which project folders are open in a program on this computer. Without a folder nothing is noted.
#[derive(Default)]
pub struct Claims {
    dir: Option<PathBuf>,
    /// The folder of the project that is open here.
    pub held: Option<Claim>,
}
impl Claims {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Claims { dir, held: None }
    }
    fn place(&self, path: &Path) -> Option<PathBuf> {
        place(self.dir.as_deref(), "open", path)
    }
    /// `None` if another program works on the project in `path`.
    pub fn get(&self, path: &Path) -> Option<Claim> {
        let place = self.place(path);
        if let Some(held) = &self.held
            && held.place == place
            && held.holds()
        {
            return Some(held.clone());
        }
        let _ = place
            .as_deref()
            .and_then(Path::parent)
            .map(fs::create_dir_all);
        // Without emptying it: Windows refuses that for a locked file.
        let open = |p: &PathBuf| {
            File::options()
                .write(true)
                .create(true)
                .truncate(false)
                .open(p)
        };
        let lock = place.as_ref().and_then(|p| open(p).ok());
        // A program that is just being started holds our locks too until it runs, so one that was let go may look taken.
        let taken = |f: &File| matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock));
        let mut tries = 20;
        while lock.as_ref().is_some_and(taken) {
            tries -= 1;
            if tries == 0 {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let lock = lock.map(Arc::new);
        Some(Claim { place, lock })
    }
}
/// Tells whether the files of a project changed; `None` if there is no project.
pub fn content(dir: &Path) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    fs::metadata(dir.join("project.ccraft")).ok()?;
    let mut files = vec![dir.join("project.ccraft"), dir.join("board.json")];
    for sub in ["sheets", "parts"] {
        let all = fs::read_dir(dir.join(sub)).into_iter().flatten().flatten();
        files.extend(
            all.map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "json")),
        );
    }
    files.sort();
    let mut h = DefaultHasher::new();
    for f in files {
        (f.file_name(), fs::read(&f).ok()).hash(&mut h);
    }
    Some(h.finish())
}
fn missed(e: String) -> String {
    format!("No safety copy was written, so save your work yourself: {e}")
}
/// Unsaved work of a program that crashed.
pub struct Crashed {
    pub copy: Copy,
    lock: File,
}
impl Crashed {
    pub fn discard(self) {
        drop(self.lock);
        let _ = fs::remove_dir_all(self.copy.dir);
    }
}
fn lock(file: &Path) -> Option<File> {
    let f = File::create(file).ok()?;
    f.try_lock().ok()?;
    Some(f)
}
fn earlier(dir: &Path) -> Vec<Copy> {
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut out: Vec<_> = all.filter_map(|e| Copy::find(e.path())).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.about.time));
    out
}
/// Milliseconds since 1970.
pub fn now() -> u64 {
    millis(SystemTime::now())
}
fn millis(t: SystemTime) -> u64 {
    let t = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    t.as_millis().try_into().unwrap_or(u64::MAX)
}
/// "5 minutes ago"; after a day also the date.
pub fn when(time: u64) -> String {
    ago(now().saturating_sub(time) / 1000, time / 1000)
}
fn ago(past: u64, at: u64) -> String {
    let some = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match past {
        0..60 => "just now".into(),
        60..3600 => some(past / 60, "minute"),
        3600..86400 => some(past / 3600, "hour"),
        _ => {
            let (y, m, d) = date(at / 86400);
            format!("{y}-{m:02}-{d:02}, {}", some(past / 86400, "day"))
        }
    }
}
/// Year, month and day (UTC) of a day counted from 1970-01-01.
fn date(mut days: u64) -> (u64, u64, u64) {
    let mut year = 1970;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let feb = 28 + u64::from(leap(year));
    let mut month = 1;
    for n in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if days < n {
            break;
        }
        days -= n;
        month += 1;
    }
    (year, month, days + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use serde_json::json;

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("cc-keep-{name}-{}", std::process::id()))
    }
    fn edited() -> AppState {
        let mut s = AppState::new(cc_engine::Session::new(cc_model::samples::divider()));
        let size = json!({"width": 61_000_000, "height": 50_000_000});
        s.run("board.outline", size).unwrap();
        s
    }
    #[test]
    fn unsaved_work_survives_a_crash_and_only_a_crash() {
        let dir = folder("crash");
        let mut s = edited();
        let mut one = Keep::new(Some(dir.clone()));
        assert_eq!(one.watch(&mut s, 0.0), (None, Some(EVERY)));
        one.watch(&mut s, EVERY);
        one.wait();
        // While the first program runs, its work is its own.
        let mut two = Keep::new(Some(dir.clone()));
        assert!(two.crashed().is_empty());
        // Gone without a goodbye.
        drop(one);
        let mut found = two.crashed();
        assert_eq!(found.len(), 1);
        let c = found.remove(0);
        let back = io::load(&c.copy.project()).unwrap();
        assert_eq!(back, **s.session.project());
        two.adopt(c);
        // Once it is saved the copy goes.
        two.watch(&mut s, 0.0);
        two.copy_now(&s);
        s.saved_revision = s.session.revision();
        two.wait();
        two.watch(&mut s, 1.0);
        drop(two);
        let mut three = Keep::new(Some(dir.clone()));
        assert!(three.crashed().is_empty());
        three.end();
        assert_eq!(fs::read_dir(dir.join("recovery")).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_copy_without_its_description_is_offered() {
        let dir = folder("about");
        for (n, about) in [None, Some(""), Some("{}"), Some("{ \"name\": ")]
            .iter()
            .enumerate()
        {
            let at = dir.join(format!("recovery/{n}"));
            io::save(edited().session.project(), &at.join("project")).unwrap();
            if let Some(text) = about {
                fs::write(at.join(ABOUT), text).unwrap();
            }
        }
        // Ended while the first copy was written: nothing to offer.
        fs::create_dir_all(dir.join("recovery/half/project/sheets")).unwrap();
        fs::write(dir.join("recovery/half/project/project.ccraft.tmp"), "{").unwrap();
        // Damaged: only the user may throw it away.
        fs::create_dir_all(dir.join("recovery/bad/project")).unwrap();
        fs::write(dir.join("recovery/bad/project/project.ccraft"), "{").unwrap();
        let mut keep = Keep::new(Some(dir.clone()));
        let found = keep.crashed();
        assert_eq!(found.len(), 5);
        let (bad, good): (Vec<_>, Vec<_>) =
            found.into_iter().partition(|c| c.copy.dir.ends_with("bad"));
        assert!(bad[0].copy.about.name.contains("cannot be read"));
        for c in good {
            let a = &c.copy.about;
            assert_eq!(a.name, edited().session.project().name);
            assert_eq!(a.detail, "4 parts, 1 sheet");
            assert!(now() - a.time < 60_000, "{}", a.time);
        }
        assert!(dir.join("recovery/bad").exists() && !dir.join("recovery/half").exists());
        fs::remove_dir_all(dir).unwrap();
    }
    /// A file where a folder has to be stands for a full disk.
    #[test]
    fn a_copy_that_fails_is_reported_tried_again_and_leaves_nothing() {
        let dir = folder("full");
        let mut s = edited();
        let mut keep = Keep::new(Some(dir.clone()));
        let project = keep.own.as_ref().unwrap().0.join("project");
        fs::write(&project, "").unwrap();
        keep.watch(&mut s, 0.0);
        keep.watch(&mut s, EVERY);
        keep.wait();
        let (problem, again) = keep.watch(&mut s, EVERY);
        assert!(problem.unwrap().contains("No safety copy") && again == Some(EVERY));
        fs::remove_file(&project).unwrap();
        keep.watch(&mut s, 2.0 * EVERY);
        keep.wait();
        assert_eq!(io::load(&project).unwrap(), **s.session.project());
        // Quitting tries once more.
        fs::remove_dir_all(&project).unwrap();
        fs::write(&project, "").unwrap();
        s.run(
            "board.outline",
            json!({"width": 63_000_000, "height": 50_000_000}),
        );
        assert!(keep.copy_last(&s).is_err());
        fs::remove_file(&project).unwrap();
        assert_eq!(keep.copy_last(&s), Ok(()));

        // An earlier save that cannot be described is taken away again; so is an old half one, but no whole one.
        let path = dir.join("work");
        let all = place(Some(&dir), "history", &path).unwrap();
        for old in ["5/project", "6/project"] {
            fs::create_dir_all(all.join(old)).unwrap();
        }
        io::save(s.session.project(), &all.join("6/project")).unwrap();
        let next = now() + 1_000_000;
        keep.last = next - 1;
        fs::create_dir_all(all.join(next.to_string()).join("about.tmp")).unwrap();
        let p = s.session.project().clone();
        assert!(keep.remember_now(&p, &path).is_err());
        assert!(!all.join(next.to_string()).exists() && !all.join("5").exists());
        assert_eq!(keep.history(&path).len(), 1);
        keep.end();
        fs::remove_dir_all(dir).unwrap();
    }
    /// The test runs itself again as a program that crashes.
    #[test]
    fn a_fault_in_the_program_keeps_the_work_and_says_why() {
        const DIR: &str = "CC_TEST_CRASH";
        if let Some(dir) = std::env::var_os(DIR) {
            catch_crashes();
            Keep::new(Some(dir.into())).watch(&mut edited(), 0.0);
            panic!("a test of the crash log");
        }
        let dir = folder("panic");
        let name = "keep::tests::a_fault_in_the_program_keeps_the_work_and_says_why";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(DIR, &dir)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let found = Keep::new(Some(dir.clone())).crashed().remove(0);
        let back = io::load(&found.copy.project()).unwrap();
        assert_eq!(back, **edited().session.project());
        let log = fs::read_to_string(found.copy.about.log.as_ref().unwrap()).unwrap();
        assert!(log.contains("a test of the crash log") && log.contains("keep.rs"));
        found.discard();
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn every_save_is_kept_and_old_ones_go() {
        let dir = folder("history");
        let mut s = edited();
        s.path = Some(dir.join("work"));
        let mut keep = Keep::new(Some(dir.join("kept")));
        for n in 0..SAVES + 2 {
            let size = json!({"width": 62_000_000 + n, "height": 50_000_000});
            s.run("board.outline", size).unwrap();
            s.save();
            assert_eq!(keep.watch(&mut s, 0.0).0, None);
            keep.wait();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let all = keep.history(&dir.join("work"));
        assert_eq!(all.len(), SAVES);
        assert_eq!(all[0].about.detail, "4 parts, 1 sheet");
        assert_eq!(io::load(&all[0].project()).unwrap(), **s.session.project());
        assert!(keep.history(&dir.join("other")).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_project_is_open_in_one_program_only() {
        let dir = folder("claim");
        let [mut one, mut two] = [0, 1].map(|_| Claims::new(Some(dir.clone())));
        let mut claim = |n: usize, path: &str| {
            let c = if n == 1 { &mut one } else { &mut two };
            let got = c.get(Path::new(path));
            let done = got.is_some();
            c.held = got.or(c.held.take());
            done
        };
        assert!(claim(1, "/a") && claim(1, "/a"));
        assert!(!claim(2, "/a") && claim(2, "/b"));
        assert!(claim(1, "/c") && claim(2, "/a"));
        // Somebody cleaned up, and another program came first.
        #[cfg(unix)]
        {
            fs::remove_dir_all(dir.join("open")).unwrap();
            assert!(claim(1, "/a") && !claim(2, "/a"));
        }
        assert!(Claims::default().get(Path::new("/a")).is_some());
        drop((one, two));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn times_are_readable() {
        assert_eq!(date(0), (1970, 1, 1));
        assert_eq!(date(11_016), (2000, 2, 29));
        assert_eq!(date(20_818), (2026, 12, 31));
        assert_eq!(ago(60, 0), "1 minute ago");
        assert_eq!(ago(2 * 86400, 20_818 * 86400), "2026-12-31, 2 days ago");
    }
}
