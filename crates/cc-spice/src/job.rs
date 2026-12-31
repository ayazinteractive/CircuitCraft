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
        #[cfg(windows)]
        {
            windows::watch(self.child.id(), None);
            if matches!(self.child.try_wait(), Ok(None)) {
                windows::end(self.child.id());
            }
        }
        for c in self.guard.iter_mut().chain([&mut self.child]) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
/// Its input ends when this program does. `None` on Windows, where one guard watches all runs.
fn guard(child: u32, dir: &Path) -> Option<Child> {
    #[cfg(windows)]
    windows::watch(child, Some(dir));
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
#[cfg(windows)]
use windows::memory;
/// Bytes of memory of a process; 0 where nobody can tell.
#[cfg(not(windows))]
fn memory(child: u32) -> u64 {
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

/// Bytes in a line of `tasklist /FO CSV /NH`: "ngspice_con.exe","4711","Console","1","12.345 K". What stands between
/// the thousands depends on the language of Windows.
#[cfg(any(windows, test))]
fn listed(line: &str) -> u64 {
    let last = line.trim().trim_end_matches('"').rsplit('"').next();
    let digits: String = last
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse::<u64>().unwrap_or(0).saturating_mul(1024)
}
/// What `ps`, `kill` and the guard shell are elsewhere, from programs that every Windows has.
#[cfg(windows)]
mod windows {
    use super::{Child, Command, Path, PathBuf, Stdio};
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::sync::{Mutex, OnceLock, PoisonError};

    /// No black window for a console program.
    pub const NO_WINDOW: u32 = 0x0800_0000;
    fn tool(name: &str) -> Command {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut c = Command::new(PathBuf::from(root).join("System32").join(name));
        c.creation_flags(NO_WINDOW)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        c
    }
    pub fn memory(child: u32) -> u64 {
        let filter = format!("PID eq {child}");
        let out = tool("tasklist.exe")
            .args(["/FI", &filter, "/FO", "CSV", "/NH"])
            .output();
        let text = out.map_or(String::new(), |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        });
        // Without such a process it is a sentence.
        let line = text.lines().find(|l| l.contains(&format!("\"{child}\"")));
        line.map_or(0, super::listed)
    }
    /// Also what it started: the ngspice of a package manager may be a small program that starts the real one.
    pub fn end(child: u32) {
        let _ = tool("taskkill.exe")
            .args(["/T", "/F", "/PID", &child.to_string()])
            .stdout(Stdio::null())
            .status();
    }
    /// One for the whole program: starting PowerShell takes longer than a simulation. It holds each process it is told
    /// of, so a number that Windows gives to another program later does no harm. When its input ends, this program is
    /// gone: it ends the processes and removes their folders.
    const GUARD: &str = "$all = @{}; \
        while ($null -ne ($l = [Console]::In.ReadLine())) { \
          $n, $d = $l -split '\\|', 2; \
          if ($d) { $p = Get-Process -Id $n -ErrorAction SilentlyContinue; if ($p) { $null = $p.Handle }; $all[$n] = @($p, $d) } \
          else { $all.Remove($n) } \
        }; \
        foreach ($x in $all.Values) { \
          if ($x[0] -and -not $x[0].HasExited) { taskkill.exe /T /F /PID $x[0].Id 2>$null | Out-Null; Start-Sleep -Milliseconds 200 }; \
          Remove-Item -Recurse -Force -LiteralPath (Join-Path ([IO.Path]::GetTempPath()) $x[1]) -ErrorAction SilentlyContinue \
        }";
    pub fn start() -> Option<Child> {
        tool("WindowsPowerShell\\v1.0\\powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                GUARD,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .ok()
    }
    /// Names of folders are plain ASCII, the path to them need not be.
    pub fn tell(guard: &mut Child, child: u32, new: Option<&Path>) {
        let name = new.and_then(Path::file_name).unwrap_or_default();
        let line = format!("{child}|{}\n", name.to_string_lossy());
        if let Some(input) = &mut guard.stdin {
            let _ = input
                .write_all(line.as_bytes())
                .and_then(|()| input.flush());
        }
    }
    /// Tells the guard of a new process and its folder, or that one has ended.
    pub fn watch(child: u32, new: Option<&Path>) {
        static ONE: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
        let one = ONE.get_or_init(|| Mutex::new(start()));
        let mut one = one.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(g) = one.as_mut() {
            tell(g, child, new);
        }
    }
}

/// Runs the command in its folder until it ends, is cancelled or takes too much. Its files may be read after that.
pub(crate) fn run(
    command: &mut Command,
    dir: &Path,
    cancel: &Cancel,
    usage: &mut Usage,
) -> Result<ExitStatus, String> {
    let child = command.spawn().map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => format!(
            "Cannot start ngspice: it was not found. {}",
            crate::install()
        ),
        _ => format!("Cannot start ngspice: {e}"),
    })?;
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
    #[cfg(windows)]
    #[test]
    fn the_guard_of_windows_ends_the_process_and_removes_the_folder() {
        let f = Folder::new().unwrap();
        fs::write(f.path.join("out.raw"), "x").unwrap();
        let sleep = || {
            let mut c = Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null());
            c.spawn().unwrap()
        };
        let (mut lost, mut done) = (sleep(), sleep());
        assert!(memory(lost.id()) > 100_000, "{}", memory(lost.id()));
        let mut g = windows::start().unwrap();
        let other = std::env::temp_dir().join("cc-not-there");
        windows::tell(&mut g, lost.id(), Some(&f.path));
        windows::tell(&mut g, done.id(), Some(&other));
        windows::tell(&mut g, done.id(), None);
        // What the end of this program does to it.
        drop(g.stdin.take());
        assert!(g.wait().unwrap().success());
        assert!(!lost.wait().unwrap().success());
        assert!(!f.path.join("out.raw").exists());
        assert!(done.try_wait().unwrap().is_none(), "it had ended already");
        windows::end(done.id());
        assert!(!done.wait().unwrap().success());
    }
    #[test]
    fn the_memory_in_a_list_of_windows() {
        for (line, kib) in [
            (
                "\"ngspice.exe\",\"4711\",\"Console\",\"1\",\"12,345 K\"\r",
                12_345,
            ),
            (
                "\"ngspice.exe\",\"4711\",\"Console\",\"1\",\"1.012.345 K\"",
                1_012_345,
            ),
            (
                "\"a.exe\",\"4711\",\"Services\",\"0\",\"12\u{a0}345 Ko\"",
                12_345,
            ),
            (
                "INFO: No tasks are running which match the specified criteria.",
                0,
            ),
            ("", 0),
        ] {
            assert_eq!(listed(line), kib * 1024, "{line}");
        }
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
