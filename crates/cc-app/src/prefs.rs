//! User preferences, stored outside the project.
use egui::{Event, Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

const VERSION: u32 = 1;
const RECENT: usize = 8;
/// Shell actions that are not project commands: id, label, default key.
pub const APP_ACTIONS: [(&str, &str, &str); 15] = [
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
        }
    }
}
impl Prefs {
    /// The key of a command, e.g. `key("schematic.wire")`: the user's choice, else the default.
    pub fn key(&self, id: &str) -> Option<KeyboardShortcut> {
        let changed = self.shortcuts.get(id).and_then(|k| parse_key(k));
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
        let shared = |other: &str| match (workspace(id), workspace(other)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        ids()
            .find(|(other, _)| *other != id && shared(other) && self.key(other) == Some(key))
            .map(|(_, label)| label)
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

/// `preferences.json` in the platform's config folder.
pub fn default_path() -> Option<PathBuf> {
    let env = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let home = std::env::home_dir;
    let dir = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else if cfg!(windows) {
        env("APPDATA")?
    } else {
        env("XDG_CONFIG_HOME").or_else(|| Some(home()?.join(".config")))?
    };
    Some(dir.join("CircuitCraft/preferences.json"))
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
                Ok(p) => Ok(p),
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
    /// Writes the file if something changed. A failure is reported once per change.
    pub fn sync(&mut self, prefs: &Prefs) -> Result<(), String> {
        if self.saved == *prefs {
            return Ok(());
        }
        self.saved = prefs.clone();
        let Some(path) = &self.path else {
            return Ok(());
        };
        let fail = |e: io::Error| format!("Preferences were not saved: {}: {e}", path.display());
        if self.unread {
            set_aside(path).map_err(fail)?;
            self.unread = false;
        }
        write(path, prefs).map_err(fail)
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
fn write(path: &Path, prefs: &Prefs) -> io::Result<()> {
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
