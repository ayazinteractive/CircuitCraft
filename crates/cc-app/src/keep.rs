//! What is kept on this computer outside the project folders, beside the preferences:
//! `recovery/` has a copy of unsaved work of every running program, `history/` the earlier saves of each project,
//! `logs/` a file for each crash, `open/` a lock file for each open project. Nothing of it is sent anywhere.
use cc_model::{Project, io};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds between two copies of unsaved work.
const EVERY: f64 = 120.0;
/// Earlier saves that are kept of each project.
const SAVES: usize = 20;
const ABOUT: &str = "about.json";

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
    fn read(dir: PathBuf) -> Option<Self> {
        let about = serde_json::from_slice(&fs::read(dir.join(ABOUT)).ok()?).ok()?;
        Some(Copy { dir, about })
    }
    fn write(dir: &Path, p: &Project, path: Option<PathBuf>, log: Option<PathBuf>) -> Fallible {
        io::save(p, &dir.join("project"))?;
        let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        let parts = p
            .sheets
            .values()
            .flat_map(|s| s.symbols.values())
            .filter(|y| !y.designator.starts_with('#'))
            .count();
        let about = About {
            name: p.name.clone(),
            time: now(),
            path,
            detail: [count(parts, "part"), count(p.sheets.len(), "sheet")].join(", "),
            log,
        };
        let text = serde_json::to_vec_pretty(&about).map_err(|e| e.to_string())?;
        let (tmp, file) = (dir.join("about.tmp"), dir.join(ABOUT));
        let done = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, &file));
        done.map_err(|e| format!("{}: {e}", file.display()))
    }
}
type Fallible = Result<(), String>;

/// The work that the panic hook saves.
struct Unsaved {
    logs: PathBuf,
    /// The folder of this program in `recovery/`.
    dir: PathBuf,
    /// The project and its folder, if it has unsaved changes.
    work: Option<(Arc<Project>, Option<PathBuf>)>,
}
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
            if let Some((p, path)) = &u.work {
                let done = Copy::write(&u.dir, p, path.clone(), written.is_ok().then_some(log));
                if let Err(e) = done {
                    eprintln!("The unsaved work was not kept: {e}");
                }
            }
        }
    }));
}

/// Without a folder nothing is kept.
#[derive(Default)]
pub struct Keep {
    dir: Option<PathBuf>,
    /// The place of this program in `recovery/`; the lock says that the program is running.
    own: Option<(PathBuf, File)>,
    /// What the panic hook knows: revision, folder and whether there are unsaved changes.
    seen: Option<(u64, Option<PathBuf>, bool)>,
    /// The revision that `recovery/` has.
    copied: Option<u64>,
    /// When the next copy is due.
    due: Option<f64>,
    saves: u32,
    jobs: Vec<JoinHandle<Fallible>>,
    /// The project folder this program has open.
    claimed: Option<(PathBuf, File)>,
}
impl Keep {
    pub fn new(dir: Option<PathBuf>) -> Self {
        let mut keep = Keep {
            dir,
            ..Default::default()
        };
        if let Some(dir) = &keep.dir {
            let own = dir.join(format!("recovery/{}-{}", now(), std::process::id()));
            keep.own = fs::create_dir_all(&own)
                .ok()
                .and_then(|()| Some((own.clone(), lock(&own.join("lock"))?)));
        }
        keep.tell(None);
        keep
    }
    pub fn logs(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join("logs"))
    }
    fn tell(&self, work: Option<(Arc<Project>, Option<PathBuf>)>) {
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
            match Copy::read(dir.clone()) {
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
        (self.seen, self.copied) = (None, Some(u64::MAX));
        self.tell(None);
    }
    /// Called every frame. Returns what went wrong and when to look again.
    pub fn watch(&mut self, s: &crate::state::AppState, now: f64) -> (Option<String>, Option<f64>) {
        if self.dir.is_none() {
            return (None, None);
        }
        let mut problem = None;
        for job in self.jobs.extract_if(.., |j| j.is_finished()) {
            let done = job.join().unwrap_or(Ok(()));
            problem = done.err().or(problem);
        }
        let state = (s.session.revision(), s.path.clone(), s.dirty());
        if self.seen.as_ref() != Some(&state) {
            let work = state.2.then(|| (s.session.project().clone(), state.1));
            self.tell(work);
            self.seen = Some((state.0, s.path.clone(), state.2));
            match &s.path {
                Some(path) => _ = self.claim(path),
                None => self.claimed = None,
            }
        }
        if s.saves != self.saves {
            self.saves = s.saves;
            if let Some(path) = &s.path {
                self.remember(s.session.project(), path);
            }
        }
        if !state.2 {
            self.due = None;
            if self.copied.is_some() && self.jobs.is_empty() {
                self.clear();
            }
            return (problem.map(missed), None);
        }
        if self.copied == Some(state.0) {
            self.due = None;
        } else {
            let due = *self.due.get_or_insert(now + EVERY);
            if now >= due {
                self.copy_now(s);
            }
        }
        (problem.map(missed), self.due.map(|d| d - now))
    }
    /// Copies unsaved work to `recovery/` in the background, also before something that may go wrong.
    pub fn copy_now(&mut self, s: &crate::state::AppState) {
        let revision = s.session.revision();
        if !s.dirty() || self.copied == Some(revision) {
            return;
        }
        if let Some((dir, _)) = &self.own {
            let (dir, p, path) = (dir.clone(), s.session.project().clone(), s.path.clone());
            let job = std::thread::spawn(move || Copy::write(&dir, &p, path, None));
            self.jobs.push(job);
            (self.copied, self.due) = (Some(revision), None);
        }
    }
    pub fn wait(&mut self) {
        for job in self.jobs.drain(..) {
            let _ = job.join();
        }
    }
    /// Removes the copy of this program's work: it is saved, or the user does not want it.
    fn clear(&mut self) {
        self.wait();
        self.copied = None;
        if let Some((dir, _)) = &self.own {
            let _ = fs::remove_file(dir.join(ABOUT));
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
    fn place(&self, kind: &str, path: &Path) -> Option<PathBuf> {
        let path = fs::canonicalize(path).unwrap_or(path.into());
        let id = cc_model::samples::part_id(&path.to_string_lossy());
        Some(self.dir.as_ref()?.join(kind).join(format!("{:032x}", id.0)))
    }
    /// Keeps this state of the project that belongs to the folder `path` among its earlier saves.
    pub fn remember(&mut self, p: &Arc<Project>, path: &Path) {
        let Some(all) = self.place("history", path) else {
            return;
        };
        let (p, path) = (p.clone(), Some(path.to_path_buf()));
        self.jobs.push(std::thread::spawn(move || {
            Copy::write(&all.join(now().to_string()), &p, path, None)?;
            for old in earlier(&all).into_iter().skip(SAVES) {
                let _ = fs::remove_dir_all(old.dir);
            }
            Ok(())
        }));
    }
    /// The earlier saves of the project in this folder, newest first.
    pub fn history(&mut self, path: &Path) -> Vec<Copy> {
        self.wait();
        self.place("history", path)
            .map_or(Vec::new(), |d| earlier(&d))
    }
    /// Notes that this program works on the project in `path`; `false` if another one does.
    pub fn claim(&mut self, path: &Path) -> bool {
        let Some(place) = self.place("open", path) else {
            return true;
        };
        if self.claimed.as_ref().is_some_and(|c| c.0 == place) {
            return true;
        }
        let _ = place.parent().map(fs::create_dir_all);
        match File::create(&place).map(|f| (f.try_lock(), f)) {
            Ok((Err(fs::TryLockError::WouldBlock), _)) => false,
            Ok((_, f)) => {
                self.claimed = Some((place, f));
                true
            }
            // Without the lock file the project can still be used.
            Err(_) => true,
        }
    }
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
    let mut out: Vec<_> = all.filter_map(|e| Copy::read(e.path())).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.about.time));
    out
}
/// Milliseconds since 1970.
pub fn now() -> u64 {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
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
        assert_eq!(one.watch(&s, 0.0), (None, Some(EVERY)));
        one.watch(&s, EVERY);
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
        two.watch(&s, 0.0);
        two.copy_now(&s);
        s.saved_revision = s.session.revision();
        two.wait();
        two.watch(&s, 1.0);
        drop(two);
        let mut three = Keep::new(Some(dir.clone()));
        assert!(three.crashed().is_empty());
        three.end();
        assert_eq!(fs::read_dir(dir.join("recovery")).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
    /// The test runs itself again as a program that crashes.
    #[test]
    fn a_fault_in_the_program_keeps_the_work_and_says_why() {
        const DIR: &str = "CC_TEST_CRASH";
        if let Some(dir) = std::env::var_os(DIR) {
            catch_crashes();
            Keep::new(Some(dir.into())).watch(&edited(), 0.0);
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
            assert_eq!(keep.watch(&s, 0.0), (None, None));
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
        let [mut one, mut two] = [0, 1].map(|_| Keep::new(Some(dir.clone())));
        assert!(one.claim(Path::new("/a")) && one.claim(Path::new("/a")));
        assert!(!two.claim(Path::new("/a")) && two.claim(Path::new("/b")));
        assert!(one.claim(Path::new("/c")) && two.claim(Path::new("/a")));
        assert!(Keep::default().claim(Path::new("/a")));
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
