//! User preferences, stored outside the project.
use egui::{Event, Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

const VERSION: u32 = 1;
const RECENT: usize = 8;
/// Shell actions that are not project commands: id, label, default key.
pub const APP_ACTIONS: [(&str, &str, &str); 17] = [
    ("app.search", "Search", "Cmd+K"),
    ("app.preferences", "Preferences", "Cmd+,"),
    ("app.save_as", "Save project as…", "Cmd+Shift+S"),
    ("app.save_copy", "Save a copy…", ""),
    ("app.revert", "Revert to saved", ""),
    ("app.earlier", "Earlier saves…", ""),
    ("app.left_dock", "Show or hide the left panel", "Cmd+1"),
    ("app.right_dock", "Show or hide the right panel", "Cmd+2"),
    ("app.assistant", "Show or hide the assistant", "Cmd+J"),
    ("app.home", "Start page", ""),
    ("app.theme", "Switch between light and dark", ""),
    (
        "app.theme_system",
        "Follow the light or dark theme of the system",
        "",
    ),
    ("app.messages", "Messages", ""),
    ("app.shortcuts", "Keyboard shortcuts", "F1"),
    ("app.tour", "Show the tour", ""),
    ("app.news", "What's new", ""),
    ("app.about", "About CircuitCraft", ""),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub version: u32,
    pub light: bool,
    /// `light` follows the system.
    pub system_theme: bool,
    /// Left and top, then width and height of the window in points.
    pub place: Option<[f32; 2]>,
    pub size: Option<[f32; 2]>,
    pub maximized: bool,
    /// Index into the assistant's permission modes.
    pub permission: usize,
    /// Index into the speeds of the assistant's pointer, and whether the view goes along with it.
    pub pointer: usize,
    pub follow_agent: bool,
    /// The services with an API key that the user has set up, by name. The keys are in the system's keychain.
    pub services: std::collections::BTreeMap<String, cc_llm::Choice>,
    pub schematic_grid: bool,
    pub board_grid: bool,
    /// Push other tracks aside while routing by hand.
    pub push: bool,
    /// Tracks follow the parts they hang on. Alt does the opposite during a drag.
    pub drag_tracks: bool,
    /// How nets look on the board, by net name or "class:" and the name of a net class.
    pub nets: std::collections::BTreeMap<String, NetLook>,
    /// Command id to key, for shortcuts the user changed.
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// The 3D view: index into `MaskColor::ALL`, and seeing through the laminate.
    pub mask: usize,
    pub transparent: bool,
    pub left_dock: bool,
    pub right_dock: bool,
    /// Library folders the user added to the ones that are found.
    pub folders: cc_library::Folders,
    /// Folders of recently opened or saved projects, newest first.
    pub recent: Vec<String>,
    /// Size of text and controls in percent.
    pub text: u32,
    /// Nothing slides or fades, whatever the system says.
    pub still: bool,
    /// Layer colors for people with a color vision deficiency.
    pub safe_colors: bool,
    /// The version whose news were shown.
    pub news: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetLook {
    /// Index into the colors the board view offers.
    pub color: Option<usize>,
    /// Its missing connections are not drawn.
    pub hide: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            version: VERSION,
            light: false,
            system_theme: true,
            place: None,
            size: None,
            maximized: false,
            permission: 1,
            pointer: 2,
            follow_agent: true,
            services: Default::default(),
            schematic_grid: true,
            board_grid: true,
            push: true,
            drag_tracks: true,
            nets: Default::default(),
            shortcuts: Default::default(),
            mask: 0,
            transparent: false,
            left_dock: true,
            right_dock: true,
            folders: Default::default(),
            recent: Vec::new(),
            text: 100,
            still: false,
            safe_colors: false,
            news: String::new(),
        }
    }
}
/// Sizes to choose from, in percent.
pub const TEXT: [u32; 5] = [90, 100, 110, 125, 150];
impl Prefs {
    /// A file may say anything: every number gets into the range that the program can work with.
    fn sane(mut self) -> Self {
        let fits = |v: [f32; 2], from: f32, to: f32| v.iter().all(|x| (from..=to).contains(x));
        self.text = self.text.clamp(90, 150);
        self.size = self.size.filter(|v| fits(*v, 320.0, 20_000.0));
        self.place = self.place.filter(|v| fits(*v, -50_000.0, 50_000.0));
        // The careful one, not the usual one.
        if self.permission >= crate::chat::MODES.len() {
            self.permission = 0;
        }
        if self.pointer >= crate::pointer::SPEEDS.len() {
            self.pointer = 2;
        }
        if self.mask >= cc_canvas::board3d::MASKS.len() {
            self.mask = 0;
        }
        self.recent.truncate(RECENT);
        self
    }
    /// The key of a command, e.g. `key("schematic.wire")`: the user's choice, else the default.
    pub fn key(&self, id: &str) -> Option<KeyboardShortcut> {
        let changed = self.shortcuts.get(id);
        if changed.is_some_and(String::is_empty) {
            return None;
        }
        let changed = changed.and_then(|k| parse_key(k));
        changed.or_else(|| default_key(id))
    }
    /// The key as text for menus; empty if there is none.
    pub fn key_text(&self, id: &str) -> String {
        self.key(id).map(key_text).unwrap_or_default()
    }
    /// Was the command's key pressed with exactly its modifiers? The key press is used up.
    pub fn take(&self, ctx: &egui::Context, id: &str) -> bool {
        let Some(want) = self.key(id) else {
            return false;
        };
        ctx.input_mut(|i| {
            let hit = i.events.iter().position(|e| {
                matches!(e, Event::Key { key, pressed: true, modifiers, .. }
                    if *key == want.logical_key && modifiers.matches_exact(want.modifiers))
            });
            hit.map(|n| i.events.remove(n)).is_some()
        })
    }
    /// Another command that already uses this key where `id` works.
    pub fn conflict(&self, id: &str, key: KeyboardShortcut) -> Option<&'static str> {
        self.holder(id, key).map(|x| x.1)
    }
    /// Its id and label.
    fn holder(&self, id: &str, key: KeyboardShortcut) -> Option<(&'static str, &'static str)> {
        let shared = |other: &str| match (workspace(id), workspace(other)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        ids().find(|(other, _)| *other != id && shared(other) && self.key(other) == Some(key))
    }
    /// Gives the key to this command; others that have it lose theirs.
    pub fn take_key(&mut self, id: &str, key: KeyboardShortcut) {
        while let Some((other, _)) = self.holder(id, key) {
            self.unset(other);
        }
        // Nobody has it any more.
        let _ = self.set_key(id, Some(key));
    }
    /// The command has no key.
    pub fn unset(&mut self, id: &str) {
        self.shortcuts.insert(id.into(), String::new());
    }
    /// The settings of a file for this computer. What belongs to one computer stays, and so does what the assistant
    /// may do: a file from somebody else must not allow it more.
    pub fn import(&self, text: &[u8]) -> Result<Prefs, String> {
        let all: serde_json::Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
        if !all["version"].is_u64() {
            return Err("it has no CircuitCraft settings".into());
        }
        let new: Prefs = serde_json::from_value(all).map_err(|e| e.to_string())?;
        if new.version > VERSION {
            return Err("it is from a newer CircuitCraft".into());
        }
        let mut old = self.clone();
        Ok(Prefs {
            version: old.version,
            place: old.place,
            size: old.size,
            maximized: old.maximized,
            permission: old.permission,
            folders: std::mem::take(&mut old.folders),
            recent: std::mem::take(&mut old.recent),
            news: std::mem::take(&mut old.news),
            // The system decides; asked again, it gives the same answer.
            light: if new.system_theme {
                old.light
            } else {
                new.light
            },
            ..new
        }
        .sane())
    }
    /// Writes the settings that make sense on another computer.
    pub fn export(&self, path: &Path) -> Result<(), String> {
        let all = Prefs::default().import(&serde_json::to_vec(self).map_err(|e| e.to_string())?)?;
        write(path, &all).map_err(|e| format!("{}: {e}", path.display()))
    }
    /// Changes a key, or goes back to the default with `None`. A conflict changes nothing and
    /// returns the label of the command that has the key.
    pub fn set_key(&mut self, id: &str, key: Option<KeyboardShortcut>) -> Result<(), &'static str> {
        let default = default_key(id);
        let Some(key) = key.or(default) else {
            self.shortcuts.remove(id);
            return Ok(());
        };
        if let Some(label) = self.conflict(id, key) {
            return Err(label);
        }
        if Some(key) == default {
            self.shortcuts.remove(id);
        } else {
            self.shortcuts.insert(id.into(), key_text(key));
        }
        Ok(())
    }
    pub fn remember(&mut self, path: &Path) {
        let path = path.to_string_lossy().into_owned();
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        self.recent.truncate(RECENT);
    }
}
/// Every action that can have a key: id and label.
pub fn ids() -> impl Iterator<Item = (&'static str, &'static str)> {
    let app = APP_ACTIONS.iter().map(|a| (a.0, a.1));
    app.chain(cc_engine::commands().iter().map(|c| (c.id, c.label)))
}
/// The workspace a command's key belongs to; `None` works everywhere.
pub fn workspace(id: &str) -> Option<usize> {
    match id.split('.').next() {
        // Its button is in the schematic too.
        _ if id == "board.update_from_schematic" => None,
        Some("schematic") => Some(0),
        Some("board" | "route" | "pour") => Some(1),
        _ => None,
    }
}
fn default_key(id: &str) -> Option<KeyboardShortcut> {
    let app = APP_ACTIONS.iter().find(|a| a.0 == id).map(|a| a.2);
    let command = || cc_engine::commands().iter().find(|c| c.id == id)?.shortcut;
    parse_key(app.or_else(command)?)
}
/// Reads "Cmd+Shift+Z".
fn parse_key(text: &str) -> Option<KeyboardShortcut> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = Key::from_name(parts.pop()?)?;
    let mut modifiers = Modifiers::NONE;
    for part in parts {
        modifiers |= match part {
            "Cmd" => Modifiers::COMMAND,
            "Ctrl" => Modifiers::CTRL,
            "Alt" => Modifiers::ALT,
            "Shift" => Modifiers::SHIFT,
            _ => return None,
        };
    }
    Some(KeyboardShortcut::new(modifiers, key))
}
fn key_text(k: KeyboardShortcut) -> String {
    let m = k.modifiers;
    let mut out = String::new();
    for (on, name) in [
        (m.command, "Cmd+"),
        (m.ctrl && !m.command, "Ctrl+"),
        (m.alt, "Alt+"),
        (m.shift, "Shift+"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out + k.logical_key.name()
}
/// The first key pressed in this frame, for recording a shortcut. All key and text input is used up.
pub fn record(ctx: &egui::Context) -> Option<KeyboardShortcut> {
    let mut got = None;
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            if let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = e
            {
                got = got.or(Some((*key, *modifiers)));
            }
            !matches!(e, Event::Key { .. } | Event::Text(_))
        });
    });
    let (key, m) = got?;
    let mut modifiers = Modifiers::NONE;
    for (on, one) in [
        (m.command, Modifiers::COMMAND),
        (m.ctrl && !m.command, Modifiers::CTRL),
        (m.alt, Modifiers::ALT),
        (m.shift, Modifiers::SHIFT),
    ] {
        if on {
            modifiers |= one;
        }
    }
    Some(KeyboardShortcut::new(modifiers, key))
}

/// The user's folder. Tests and picture runs get a temporary one, so they never touch what belongs to the user;
/// nothing else in this crate may ask the system for it.
pub fn home() -> Option<PathBuf> {
    if cfg!(test) || std::env::var_os("CIRCUITCRAFT_SCREENSHOT").is_some() {
        let dir = std::env::temp_dir().join(format!("circuitcraft-home-{}", std::process::id()));
        cc_library::use_home(dir);
    }
    cc_library::home()
}
/// `preferences.json` in the platform's config folder.
pub fn default_path() -> Option<PathBuf> {
    home()?;
    Some(cc_library::config_dir()?.join("CircuitCraft/preferences.json"))
}
/// The preferences file. Without a path nothing is read or written.
pub struct Store {
    path: Option<PathBuf>,
    saved: Prefs,
    /// The file on disk was not understood; it is set aside before the first save.
    unread: bool,
}
impl Store {
    /// The second value explains why the defaults are used although a file exists.
    pub fn open(path: Option<PathBuf>) -> (Self, Option<String>) {
        let read = match path.as_deref().map(std::fs::read) {
            None => Ok(Prefs::default()),
            Some(Err(e)) if e.kind() == io::ErrorKind::NotFound => Ok(Prefs::default()),
            Some(Err(e)) => Err(e.to_string()),
            Some(Ok(bytes)) => match serde_json::from_slice::<Prefs>(&bytes) {
                Ok(p) if p.version > VERSION => Err("it is from a newer CircuitCraft".into()),
                Ok(p) => Ok(p.sane()),
                Err(e) => Err(e.to_string()),
            },
        };
        let unread = read.is_err();
        let notice = read.as_ref().err().map(|e| {
            format!(
                "Preferences were not loaded, so the defaults are used: {e}. The old file is kept."
            )
        });
        let saved = read.unwrap_or_default();
        let store = Store {
            path,
            saved,
            unread,
        };
        (store, notice)
    }
    pub fn prefs(&self) -> Prefs {
        self.saved.clone()
    }
    /// Writes what changed here into the file as it is now: another window may have changed something else. A failure is
    /// reported once per change.
    pub fn sync(&mut self, prefs: &Prefs) -> Result<(), String> {
        if self.saved == *prefs {
            return Ok(());
        }
        let before = std::mem::replace(&mut self.saved, prefs.clone());
        let Some(path) = &self.path else {
            return Ok(());
        };
        let fail = |e: io::Error| format!("Preferences were not saved: {}: {e}", path.display());
        if self.unread {
            set_aside(path).map_err(fail)?;
            self.unread = false;
        }
        let all = |p: &Prefs| match serde_json::to_value(p) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let (before, now) = (all(&before), all(prefs));
        let there = std::fs::read(path).ok();
        // shortcut: two windows that write within the same millisecond still lose one change, use a lock file if it matters
        let there = there.and_then(|t| serde_json::from_slice::<Map<String, Value>>(&t).ok());
        let mut file = there.unwrap_or_else(|| before.clone());
        for (key, new) in now {
            if before.get(&key) == Some(&new) && file.contains_key(&key) {
                continue;
            }
            let old = file.get(&key).and_then(Value::as_array).cloned();
            let new = match (key.as_str(), new, old) {
                // Projects that the other window opened stay in the list.
                ("recent", Value::Array(mut new), Some(old)) => {
                    let more: Vec<_> = old.into_iter().filter(|p| !new.contains(p)).collect();
                    new.extend(more);
                    new.truncate(RECENT);
                    Value::Array(new)
                }
                (_, new, _) => new,
            };
            file.insert(key, new);
        }
        write(path, &file).map_err(fail)
    }
}
fn set_aside(path: &Path) -> io::Result<()> {
    let mut n = 1;
    let mut to = path.with_extension("old.json");
    while to.symlink_metadata().is_ok() {
        n += 1;
        to = path.with_extension(format!("old{n}.json"));
    }
    match std::fs::rename(path, to) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
/// Writes a temporary file and renames it, so a crash leaves the old or the new file, never half of one.
fn write(path: &Path, prefs: &impl Serialize) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let done = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(prefs)?)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("cc-prefs-{name}-{}", std::process::id()))
    }
    /// About 40 projects of tests once appeared among the user's own.
    #[test]
    fn tests_never_use_the_folders_of_the_user() {
        let mut s =
            crate::state::AppState::new(cc_engine::Session::new(cc_model::samples::divider()));
        s.save();
        let temp = std::env::temp_dir();
        let places = [
            s.path.clone(),
            default_path(),
            cc_library::marks_file(),
            crate::state::projects_dir(),
            cc_library::home().map(|h| h.join("Documents")),
        ];
        for p in places {
            let p = p.unwrap();
            assert!(p.starts_with(&temp), "{}", p.display());
        }
        std::fs::remove_dir_all(s.path.unwrap()).unwrap();
        // Whoever asks the system directly goes around that.
        fn look(dir: &Path) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    look(&p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    let asks = ["env::", "home_dir"].concat();
                    assert!(!text.contains(&asks), "use prefs::home in {}", p.display());
                }
            }
        }
        look(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    }
    #[test]
    fn preferences_survive_a_restart() {
        let dir = folder("save");
        let path = dir.join("a/preferences.json");
        let (mut store, notice) = Store::open(Some(path.clone()));
        assert_eq!((store.prefs(), notice), (Prefs::default(), None));
        store.sync(&Prefs::default()).unwrap();
        assert!(!path.exists());
        let mut p = store.prefs();
        p.light = true;
        p.left_dock = false;
        p.folders.symbols.push("/parts".into());
        p.permission = 2;
        p.set_key("schematic.wire", parse_key("Alt+Q")).unwrap();
        p.remember(Path::new("/x"));
        store.sync(&p).unwrap();
        assert_eq!(Store::open(Some(path)).0.prefs(), p);
        assert_eq!(std::fs::read_dir(dir.join("a")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn numbers_from_the_file_get_into_their_range() {
        let dir = folder("range");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("preferences.json");
        let text =
            r#"{"version":1,"text":0,"mask":99,"permission":77,"size":[0,1e30],"place":[-1e30,5]}"#;
        std::fs::write(&path, text).unwrap();
        let p = Store::open(Some(path)).0.prefs();
        assert_eq!(
            (p.text, p.mask, p.permission, p.size, p.place),
            (90, 0, 0, None, None)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn two_windows_keep_each_others_changes() {
        let dir = folder("two");
        let path = dir.join("preferences.json");
        let open = || Store::open(Some(path.clone())).0;
        let (mut one, mut two) = (open(), open());
        let (mut a, mut b) = (one.prefs(), two.prefs());
        a.text = 125;
        a.remember(Path::new("/a"));
        one.sync(&a).unwrap();
        b.push = false;
        b.remember(Path::new("/b"));
        two.sync(&b).unwrap();
        let now = open().prefs();
        assert_eq!(
            (now.text, now.push, now.recent),
            (125, false, vec!["/b".into(), "/a".into()])
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn unread_file_is_kept() {
        let dir = folder("broken");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("preferences.json");
        for (n, text) in ["{", r#"{"version":99,"light":true}"#, r#"{"light":3}"#]
            .into_iter()
            .enumerate()
        {
            std::fs::write(&path, text).unwrap();
            let (mut store, notice) = Store::open(Some(path.clone()));
            assert!(notice.is_some());
            assert_eq!(store.prefs(), Prefs::default());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            let p = Prefs {
                push: false,
                ..Default::default()
            };
            store.sync(&p).unwrap();
            let old = ["old.json", "old2.json", "old3.json"][n];
            let old = std::fs::read_to_string(path.with_extension(old)).unwrap();
            assert_eq!(old, text);
            assert!(!Store::open(Some(path.clone())).0.prefs().push);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn default_keys_parse_and_do_not_conflict() {
        let p = Prefs::default();
        for (id, key) in [
            ("edit.copy", "Cmd+C"),
            ("edit.paste", "Cmd+V"),
            ("edit.duplicate", "Cmd+D"),
        ] {
            assert_eq!(p.key_text(id), key);
        }
        for c in cc_engine::commands() {
            let Some(text) = c.shortcut else { continue };
            let key = p
                .key(c.id)
                .unwrap_or_else(|| panic!("{}: bad key {text}", c.id));
            assert_eq!(p.conflict(c.id, key), None, "{} {text}", c.id);
        }
        for (id, _, text) in APP_ACTIONS.into_iter().filter(|a| !a.2.is_empty()) {
            assert_eq!(p.conflict(id, parse_key(text).unwrap()), None);
        }
    }
    #[test]
    fn conflicts_are_refused_and_reset_restores() {
        let mut p = Prefs::default();
        let w = parse_key("W");
        let label = |id| ids().find(|c| c.0 == id).unwrap().1;
        let (wire, place) = (label("schematic.wire"), label("schematic.place"));
        assert_eq!(p.key("schematic.wire"), w);
        assert_eq!(p.set_key("schematic.place", w), Err(wire));
        assert_eq!(p.set_key("erc.run", w), Err(wire));
        // The board is another workspace, so the same key is free there.
        p.set_key("route.track", w).unwrap();
        p.set_key("schematic.wire", parse_key("Q")).unwrap();
        p.set_key("schematic.place", w).unwrap();
        assert_eq!(p.set_key("schematic.wire", None), Err(place));
        p.set_key("schematic.place", None).unwrap();
        p.set_key("schematic.wire", None).unwrap();
        assert_eq!(p.key("schematic.wire"), w);
        p.shortcuts
            .insert("schematic.wire".into(), "nonsense".into());
        assert_eq!(p.key("schematic.wire"), w);
    }
    #[test]
    fn a_key_can_be_taken_over_or_left_out() {
        let mut p = Prefs::default();
        let w = parse_key("W").unwrap();
        p.take_key("schematic.place", w);
        assert_eq!(
            (p.key("schematic.place"), p.key("schematic.wire")),
            (Some(w), None)
        );
        assert_eq!(p.conflict("schematic.place", w), None);
        assert!(p.key_text("schematic.wire").is_empty());
        p.unset("schematic.place");
        p.set_key("schematic.wire", None).unwrap();
        assert_eq!(p.key("schematic.wire"), Some(w));
    }
    #[test]
    fn settings_go_to_another_computer_without_what_is_personal() {
        let dir = folder("export");
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Prefs {
            permission: 2,
            text: 125,
            safe_colors: true,
            ..Default::default()
        };
        p.remember(Path::new("/secret/project"));
        p.folders.symbols.push("/parts".into());
        p.take_key("schematic.place", parse_key("W").unwrap());
        let file = dir.join("settings.json");
        p.export(&file).unwrap();
        let text = std::fs::read(&file).unwrap();
        assert!(!String::from_utf8_lossy(&text).contains("secret"));
        let mut here = Prefs::default();
        here.remember(Path::new("/mine"));
        let got = here.import(&text).unwrap();
        assert_eq!(
            (got.text, got.safe_colors, &got.shortcuts),
            (125, true, &p.shortcuts)
        );
        assert_eq!(
            (got.permission, &got.recent),
            (here.permission, &here.recent)
        );
        assert!(got.folders.symbols.is_empty());
        // "System" stays "System", whatever it shows there and here.
        let light = |light| Prefs {
            light,
            ..Default::default()
        };
        let text = serde_json::to_vec(&light(true)).unwrap();
        let got = light(false).import(&text).unwrap();
        assert_eq!((got.light, got.system_theme), (false, true));
        for bad in ["{", "{\"version\":99}", "[]", "{\"other\":1}"] {
            assert!(here.import(bad.as_bytes()).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn take_needs_the_exact_modifiers() {
        let p = Prefs::default();
        let ctx = egui::Context::default();
        let modifiers = Modifiers::COMMAND | Modifiers::SHIFT;
        let input = egui::RawInput {
            events: vec![Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let mut got = Vec::new();
        ctx.run_ui(input, |ui| {
            got.extend(["edit.undo", "edit.redo", "edit.redo"].map(|id| p.take(ui.ctx(), id)));
        })
        .textures_delta
        .clear();
        assert_eq!(got[..3], [false, true, false]);
    }
}
