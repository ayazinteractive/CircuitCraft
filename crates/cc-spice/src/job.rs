//! The folder, the process and the limits of one ngspice run. Nothing of it stays when this program ends.
use cc_model::{Cancel, SheetId};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

const PREFIX: &str = "circuitcraft-";
const MIB: u64 = 1 << 20;
/// Of the results of one run on the disk.
pub(crate) const FILES: u64 = if cfg!(test) { 48 * MIB } else { 512 * MIB };
/// Of messages: they say nothing new after this.
const LOG: u64 = 16 * MIB;
/// Of the simulator of one run.
const MEMORY: u64 = 2048 * MIB;
/// Files and memory of all runs at the same time.
const TOTAL: u64 = 4096 * MIB;
/// How the error of a run that took too much starts.
pub(crate) const STOPPED: &str = "Simulation stopped";
static IN_USE: AtomicU64 = AtomicU64::new(0);

/// A private folder. Its file "lock" is locked as long as this program lives, so another one can see that it is in use.
pub(crate) struct Folder {
    pub path: PathBuf,
    lock: Option<File>,
}
impl Folder {
    pub fn new() -> io::Result<Self> {
        let name = format!("{PREFIX}{}", String::from(SheetId::new()));
        let path = std::env::temp_dir().join(name);
        #[cfg_attr(not(unix), expect(unused_mut))]
        let mut private = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(&path)?;
        let mut out = Folder { path, lock: None };
        // It gets its name when it is locked: a file "lock" that is free has lost its owner. Without locks on this
        // disk there is no such file, and nobody removes the folder but us.
        let new = out.path.join("lock.new");
        let file = File::create(&new)?;
        if file.try_lock().is_ok() {
            fs::rename(&new, out.path.join("lock"))?;
        }
        out.lock = Some(file);
        Ok(out)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        // Windows does not delete an open file.
        self.lock = None;
        let _ = fs::remove_dir_all(&self.path);
    }
}
/// Removes the folders of programs that ended without doing it.
pub(crate) fn sweep(temp: &Path) {
    for entry in fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let id = name.to_str().and_then(|n| n.strip_prefix(PREFIX));
        let ours = id.is_some_and(|i| i.len() == 32 && i.bytes().all(|b| b.is_ascii_hexdigit()));
        if !ours || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(lock) = File::options().write(true).open(entry.path().join("lock")) else {
            continue;
        };
        if lock.try_lock().is_ok() {
            drop(lock);
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// ngspice, and a shell that ends it and removes its folder when this program is gone, however that happened.
struct Process {
    child: Child,
    guard: Option<Child>,
}
impl Drop for Process {
    fn drop(&mut self) {
        for c in self.guard.iter_mut().chain([&mut self.child]) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
/// Its input ends when this program does. `None` on Windows, where the next start only removes the folder.
fn guard(child: u32, dir: &Path) -> Option<Child> {
    const WAIT: &str =
        "trap '' HUP INT TERM; read -r _; kill -9 \"$1\"; sleep 0.1; rm -rf -- \"$2\"";
    if !cfg!(unix) {
        return None;
    }
    Command::new("/bin/sh")
        .args(["-c", WAIT, "sh"])
        .arg(child.to_string())
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// What one run holds of `TOTAL`, until its results are read.
#[derive(Default)]
pub(crate) struct Usage(u64);
impl Usage {
    /// What all runs hold now.
    fn set(&mut self, now: u64) -> u64 {
        let others = IN_USE.fetch_sub(self.0, Relaxed) - self.0;
        self.0 = now;
        IN_USE.fetch_add(now, Relaxed);
        others + now
    }
}
impl Drop for Usage {
    fn drop(&mut self) {
        self.set(0);
    }
}
fn too_much(files: u64, log: u64, memory: u64, all: u64) -> Option<String> {
    const WHY: &str = "Simulate a shorter time or use a larger step. If that asks for few steps already, the solver \
        takes far more: usually a part is not connected, or something switches without a rise time, so connect or remove \
        open parts and give sources and models real times and capacitances";
    let what = match () {
        _ if files > FILES => format!("the results of one run passed {} MB", FILES / MIB),
        _ if log > LOG => format!("the simulator wrote more than {} MB of messages", LOG / MIB),
        _ if memory > MEMORY => {
            format!(
                "the simulator needs more than {} MB of memory",
                MEMORY / MIB
            )
        }
        _ if all > TOTAL => format!(
            "all simulations that run now need more than {} MB together",
            TOTAL / MIB
        ),
        _ => return None,
    };
    Some(format!("{STOPPED}: {what}. {WHY}"))
}
/// Bytes of the files in a folder, and of the log alone.
fn files(dir: &Path) -> (u64, u64) {
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    let size = |p: PathBuf| fs::metadata(p).map_or(0, |m| m.len());
    (all.map(|e| size(e.path())).sum(), size(dir.join("log")))
}
/// Bytes of memory of a process; 0 where nobody can tell.
fn memory(child: u32) -> u64 {
    if !cfg!(unix) {
        return 0;
    }
    let mut ps = Command::new("ps");
    let out = ps
        .args(["-o", "rss=", "-p", &child.to_string()])
        .stderr(Stdio::null())
        .output();
    let kib = out.map_or(0, |o| {
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse()
            .unwrap_or(0)
    });
    kib * 1024
}

/// Runs the command in its folder until it ends, is cancelled or takes too much. Its files may be read after that.
pub(crate) fn run(
    command: &mut Command,
    dir: &Path,
    cancel: &Cancel,
    usage: &mut Usage,
) -> Result<ExitStatus, String> {
    let child = command
        .spawn()
        .map_err(|e| format!("Cannot start ngspice: {e}"))?;
    let guard = guard(child.id(), dir);
    let mut p = Process { child, guard };
    let mut held = 0;
    for round in 1_u32.. {
        let state = p.child.try_wait();
        if cancel.is_cancelled() || state.is_err() {
            break;
        }
        let ended = state.ok().flatten();
        if ended.is_some() {
            held = 0;
        } else if round.is_multiple_of(50) {
            // Twice a second: a short run never pays for it.
            held = memory(p.child.id());
        }
        let (size, log) = files(dir);
        if let Some(why) = too_much(size, log, held, usage.set(size + held)) {
            return Err(why);
        }
        if let Some(s) = ended {
            return Ok(s);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("Simulation cancelled".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_folders_without_an_owner_are_removed() {
        let temp = std::env::temp_dir().join(format!("cc-sweep-{}", String::from(SheetId::new())));
        let id = |n: u32| format!("{PREFIX}{n:032x}");
        let make = |name: &str, lock: bool| {
            fs::create_dir_all(temp.join(name)).unwrap();
            fs::write(temp.join(name).join("out.raw"), "x").unwrap();
            lock.then(|| File::create(temp.join(name).join("lock")).unwrap())
        };
        drop(make(&id(1), true));
        let used = make(&id(2), true).unwrap();
        used.lock().unwrap();
        make(&id(3), false);
        make("circuitcraft-notes", true);
        make("other", true);
        sweep(&temp);
        let there = |n: &str| temp.join(n).exists();
        assert!(!there(&id(1)));
        for n in [&id(2), &id(3), "circuitcraft-notes", "other"] {
            assert!(there(n), "{n}");
        }
        fs::remove_dir_all(&temp).unwrap();
        // One of ours is in use until it is dropped.
        let f = Folder::new().unwrap();
        assert!(f.path.join("lock").exists());
        sweep(&std::env::temp_dir());
        let path = f.path.clone();
        assert!(path.exists());
        drop(f);
        assert!(!path.exists());
    }
    #[cfg(unix)]
    #[test]
    fn the_guard_ends_the_process_and_removes_the_folder() {
        let f = Folder::new().unwrap();
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let mut g = guard(child.id(), &f.path).unwrap();
        // What the end of this program does to it.
        drop(g.stdin.take());
        assert!(g.wait().unwrap().success());
        assert!(!child.wait().unwrap().success());
        assert!(!f.path.exists());
    }
    #[test]
    fn the_limits_are_for_all_runs_together() {
        assert_eq!(too_much(FILES, LOG, MEMORY, TOTAL), None);
        for (i, what) in ["results", "messages", "memory", "together"]
            .iter()
            .enumerate()
        {
            let mut n = [0; 4];
            n[i] = u64::MAX;
            let e = too_much(n[0], n[1], n[2], n[3]).unwrap();
            assert!(e.contains(what) && e.contains("connect"), "{e}");
        }
        let (mut a, mut b) = (Usage::default(), Usage::default());
        // Other tests run at the same time.
        a.set(1 << 50);
        assert!(b.set(1 << 50) >= 1 << 51);
        drop(a);
        assert!(b.set(0) < 1 << 50);
    }
}
