//! Reading and writing the project folder (CONTRACTS §5).
use crate::*;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{fs, io::Write, path::Path};

/// The format this version writes, and the newest one it can read.
/// 2: a pad lists its mask and paste openings; format 1 left them unsaid.
/// 3: sheets used more than once, panels, dimensions. Nothing changed for a project without them.
pub const FORMAT: u32 = 3;
const MANIFEST: &str = "project.ccraft";
/// While this file exists the `.tmp` files are complete and are the project; see `save`.
const COMMITTED: &str = "save.commit";
/// 1 km in nm: file coordinates and lengths beyond this could overflow the geometry math.
const MAX_POINT: i64 = 1_000_000_000_000;

/// The file list lives here: stale files left in the folder are not loaded.
#[derive(Serialize, Deserialize)]
struct Manifest {
    format: u32,
    name: String,
    root: SheetId,
    sheets: Vec<SheetId>,
    parts: Vec<PartId>,
    board: bool,
    classes: BTreeMap<ClassId, NetClass>,
    rules: BTreeMap<RuleId, Rule>,
    analyses: BTreeMap<AnalysisId, Analysis>,
    #[serde(default)]
    info: BTreeMap<String, String>,
    #[serde(default)]
    variants: BTreeMap<VariantId, Variant>,
    #[serde(default)]
    active_variant: Option<VariantId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    panel: Option<Panel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    measurements: Vec<Measurement>,
    #[serde(default, skip_serializing_if = "Integrity::is_empty")]
    integrity: Integrity,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    channels: BTreeMap<SymbolId, BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    harnesses: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Fabrication::is_default")]
    fabrication: Fabrication,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    jobs: Vec<OutputJob>,
}

fn file(kind: &str, id: u128) -> String {
    format!("{kind}/{id:032x}.json")
}
fn check_format(format: u64) -> Result<(), String> {
    if format > u64::from(FORMAT) {
        return Err(format!(
            "project format {format} is newer than this version supports (up to {FORMAT}); update CircuitCraft"
        ));
    }
    Ok(())
}
/// Is every `x` and `y` within ±`limit`?
pub fn points_within(v: &Value, limit: i64) -> bool {
    match v {
        Value::Object(o) => o.iter().all(|(k, v)| match v {
            Value::Number(n) if k == "x" || k == "y" => {
                n.as_i64().is_some_and(|n| (-limit..=limit).contains(&n))
            }
            _ => points_within(v, limit),
        }),
        Value::Array(a) => a.iter().all(|v| points_within(v, limit)),
        _ => true,
    }
}
/// Is every whole number within ±`MAX_POINT`? All of them are lengths, angles, layers or small counts; ids are text.
fn numbers_in_range(v: &Value) -> bool {
    match v {
        Value::Object(o) => o.values().all(numbers_in_range),
        Value::Array(a) => a.iter().all(numbers_in_range),
        Value::Number(n) if !n.is_f64() => n
            .as_i64()
            .is_some_and(|n| (-MAX_POINT..=MAX_POINT).contains(&n)),
        _ => true,
    }
}
fn tmp(name: &str) -> String {
    format!("{name}.tmp")
}
fn fault(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}
/// Writes `<name>.tmp`; `publish` gives it its real name.
fn stage<T: Serialize>(dir: &Path, name: &str, v: &T) -> Result<(), String> {
    let path = dir.join(tmp(name));
    // Goes through Value so that keys are sorted.
    let value = serde_json::to_value(v).map_err(|e| fault(&path, e))?;
    let mut text = serde_json::to_string_pretty(&value).map_err(|e| fault(&path, e))?;
    text.push('\n');
    let mut f = fs::File::create(&path).map_err(|e| fault(&path, e))?;
    f.write_all(text.as_bytes()).map_err(|e| fault(&path, e))?;
    f.sync_all().map_err(|e| fault(&path, e))
}
fn publish(dir: &Path, name: &str) -> Result<(), String> {
    let path = dir.join(name);
    match fs::rename(dir.join(tmp(name)), &path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(fault(&path, e)),
        _ => Ok(()),
    }
}
/// Makes renames durable. Not every platform can sync a folder, so failure is ignored.
fn sync(dir: &Path) {
    for d in [dir.to_path_buf(), dir.join("sheets"), dir.join("parts")] {
        let _ = fs::File::open(d).and_then(|f| f.sync_all());
    }
}
/// The first field that is in the file but not in the model.
fn unknown(file: &Value, model: &Value) -> Option<String> {
    match (file, model) {
        (Value::Object(a), Value::Object(b)) => a.iter().find_map(|(k, v)| match b.get(k) {
            Some(m) => unknown(v, m),
            None => Some(k.clone()),
        }),
        (Value::Array(a), Value::Array(b)) => a.iter().zip(b).find_map(|(x, y)| unknown(x, y)),
        _ => None,
    }
}
fn read<T: Serialize + DeserializeOwned>(dir: &Path, name: &str) -> Result<T, String> {
    let mut path = dir.join(name);
    if dir.join(COMMITTED).exists() && dir.join(tmp(name)).exists() {
        path = dir.join(tmp(name));
    }
    let err = |e: &dyn std::fmt::Display| fault(&path, e);
    let text = fs::read_to_string(&path).map_err(|e| err(&e))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| err(&e))?;
    if name == MANIFEST {
        check_format(
            value["format"]
                .as_u64()
                .ok_or_else(|| err(&"missing \"format\""))?,
        )?;
    }
    if !points_within(&value, MAX_POINT) || !numbers_in_range(&value) {
        return Err(err(&"a coordinate or length is out of range"));
    }
    let out = T::deserialize(&value).map_err(|e| err(&e))?;
    let model = serde_json::to_value(&out).map_err(|e| err(&e))?;
    match unknown(&value, &model) {
        Some(k) => Err(err(&format!("unknown field: {k}"))),
        None => Ok(out),
    }
}

impl Manifest {
    fn files(&self) -> Vec<String> {
        let sheets = self.sheets.iter().map(|id| file("sheets", id.0));
        let parts = self.parts.iter().map(|id| file("parts", id.0));
        let board = self.board.then(|| "board.json".to_string());
        sheets.chain(parts).chain(board).collect()
    }
}
/// Held while a project is read or written, so two programs on one folder take turns. The system lets go of it when
/// the program ends, however that happens.
#[cfg(not(windows))]
fn lock(dir: &Path, alone: bool) -> Result<Option<fs::File>, String> {
    // The folder itself, so nothing is left behind.
    let Ok(f) = fs::File::open(dir) else {
        return Ok(None);
    };
    for _ in 0..200 {
        let got = if alone {
            f.try_lock()
        } else {
            f.try_lock_shared()
        };
        match got {
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            // Some network drives have no locks.
            _ => return Ok(Some(f)),
        }
    }
    Err(fault(dir, IN_USE))
}
const IN_USE: &str = "another program is using this project; try again";
/// Windows locks no folders: a file that only one program can have open, and that goes away when it is closed.
#[cfg(windows)]
fn lock(dir: &Path, _alone: bool) -> Result<Option<fs::File>, String> {
    use std::os::windows::fs::OpenOptionsExt as _;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    let mut denied = 0;
    for _ in 0..200 {
        let mut o = fs::File::options();
        o.write(true).create(true).truncate(false).share_mode(0);
        let e = match o.custom_flags(DELETE_ON_CLOSE).open(dir.join(".lock")) {
            Ok(f) => return Ok(Some(f)),
            Err(e) => e.raw_os_error(),
        };
        // The other program is just closing it, or nobody may write here: then there is no lock.
        denied += i32::from(e == Some(ACCESS_DENIED));
        if e != Some(SHARING_VIOLATION) && (e != Some(ACCESS_DENIED) || denied > 5) {
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(fault(dir, IN_USE))
}
/// Saves in two steps: every file is written next to the old one, then `save.commit` makes them the project.
/// A crash before that leaves the old project, a crash after it the new one; the next save tidies up.
pub fn save(p: &Project, dir: &Path) -> Result<(), String> {
    check_format(p.format.into())?;
    fs::create_dir_all(dir).map_err(|e| fault(dir, e))?;
    let _lock = lock(dir, true)?;
    // Without a manifest the files in the folder are not known to be this project's.
    let ours = dir.join(MANIFEST).exists();
    if let Err(e) = finish(dir) {
        // The other save cannot be completed if its list of files is broken; this one replaces it.
        if read::<Manifest>(dir, MANIFEST).is_ok() {
            return Err(e);
        }
        let mark = dir.join(COMMITTED);
        fs::remove_file(&mark).map_err(|e| fault(&mark, e))?;
    }
    stage_all(p, dir)?;
    sync(dir);
    commit(dir)?;
    finish(dir)?;
    if ours {
        remove_stale(p, dir);
    }
    Ok(())
}
fn commit(dir: &Path) -> Result<(), String> {
    let path = dir.join(COMMITTED);
    fs::File::create(&path).map_err(|e| fault(&path, e))?;
    sync(dir);
    Ok(())
}
/// Completes a committed save, also one that another run left half done.
fn finish(dir: &Path) -> Result<(), String> {
    let mark = dir.join(COMMITTED);
    if !mark.exists() {
        return Ok(());
    }
    let m: Manifest = read(dir, MANIFEST)?;
    for name in m.files() {
        publish(dir, &name)?;
    }
    publish(dir, MANIFEST)?;
    sync(dir);
    fs::remove_file(&mark).map_err(|e| fault(&mark, e))?;
    sync(dir);
    Ok(())
}
/// Deletes sheets and parts that are no longer in the project. The save is already complete, so a file that
/// cannot be deleted is left behind; loading ignores it.
fn remove_stale(p: &Project, dir: &Path) {
    let sheets: Vec<u128> = p.sheets.keys().map(|k| k.0).collect();
    let parts: Vec<u128> = p.parts.keys().map(|k| k.0).collect();
    for (kind, keep) in [("sheets", sheets), ("parts", parts)] {
        for f in fs::read_dir(dir.join(kind)).into_iter().flatten().flatten() {
            let name = f.file_name();
            let id = name.to_str().and_then(own_id);
            if id.is_some_and(|id| !keep.contains(&id)) && f.file_type().is_ok_and(|t| t.is_file())
            {
                let _ = fs::remove_file(f.path());
            }
        }
    }
}
/// The id in a file name that `file` made, with or without `.tmp`.
fn own_id(name: &str) -> Option<u128> {
    let hex = name
        .strip_suffix(".tmp")
        .unwrap_or(name)
        .strip_suffix(".json")?;
    let id = u128::from_str_radix(hex, 16).ok()?;
    (format!("{id:032x}") == hex).then_some(id)
}
fn stage_all(p: &Project, dir: &Path) -> Result<(), String> {
    for sub in ["sheets", "parts"] {
        fs::create_dir_all(dir.join(sub)).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    for (id, s) in &p.sheets {
        stage(dir, &file("sheets", id.0), s)?;
    }
    for (id, s) in &p.parts {
        stage(dir, &file("parts", id.0), s)?;
    }
    if let Some(board) = &p.board {
        let mut board = board.clone();
        for z in board.zones.values_mut() {
            z.fill.clear();
            z.filled_at = None;
        }
        stage(dir, "board.json", &board)?;
    }
    let manifest = Manifest {
        format: p.format,
        name: p.name.clone(),
        root: p.root,
        sheets: p.sheets.keys().copied().collect(),
        parts: p.parts.keys().copied().collect(),
        board: p.board.is_some(),
        classes: p.classes.clone(),
        rules: p.rules.clone(),
        analyses: p.analyses.clone(),
        info: p.info.clone(),
        variants: p.variants.clone(),
        active_variant: p.active_variant,
        panel: p.panel,
        measurements: p.measurements.clone(),
        integrity: p.integrity.clone(),
        channels: p.channels.clone(),
        harnesses: p.harnesses.clone(),
        fabrication: p.fabrication.clone(),
        jobs: p.jobs.clone(),
    };
    stage(dir, MANIFEST, &manifest)
}
/// Every harness has a name and at least one member, and there are not too many.
fn check_harnesses(all: &BTreeMap<String, String>) -> Result<(), String> {
    const MOST: usize = 1000;
    if all.len() > MOST {
        return Err(format!("the project has more than {MOST} harnesses"));
    }
    for (name, list) in all {
        let shown: String = name.chars().take(40).collect();
        let count = list.split_whitespace().count();
        if name.trim().is_empty() || name.contains(['{', '}', ' ', ',']) || count == 0 {
            return Err(format!("harness \"{shown}\": it needs a name and members"));
        }
        if count > 256 || list.len() > 256 * MAX_NAME {
            return Err(format!("harness {shown}: it has more than 256 members"));
        }
    }
    Ok(())
}
/// Every child sheet exists, is used once and does not contain itself.
pub fn check_tree(p: &Project) -> Result<(), String> {
    let mut parent = BTreeMap::new();
    for (id, s) in &p.sheets {
        for c in &s.children {
            if !p.sheets.contains_key(&c.sheet) {
                return Err(format!("sheet {}: a child sheet is missing", s.name));
            }
            if c.sheet == p.root || parent.insert(c.sheet, *id).is_some() {
                return Err(format!("sheet {}: a child sheet is used twice", s.name));
            }
        }
    }
    for start in p.sheets.keys() {
        // A chain of parents longer than the number of sheets is a loop.
        let mut chain = std::iter::successors(parent.get(start), |up| parent.get(up));
        if chain.nth(p.sheets.len()).is_some() {
            return Err("a sheet contains itself".into());
        }
    }
    p.check_channels()
}
pub fn load(dir: &Path) -> Result<Project, String> {
    let _lock = lock(dir, false)?;
    let m: Manifest = read(dir, MANIFEST)?;
    let sheets = m.sheets.into_iter();
    let parts = m.parts.into_iter();
    let mut p = Project {
        format: m.format,
        name: m.name,
        root: m.root,
        sheets: sheets
            .map(|id| Ok((id, read(dir, &file("sheets", id.0))?)))
            .collect::<Result<_, String>>()?,
        board: m.board.then(|| read(dir, "board.json")).transpose()?,
        parts: parts
            .map(|id| Ok((id, read(dir, &file("parts", id.0))?)))
            .collect::<Result<_, String>>()?,
        classes: m.classes,
        rules: m.rules,
        analyses: m.analyses,
        info: m.info,
        variants: m.variants,
        active_variant: m.active_variant,
        panel: m.panel,
        measurements: m.measurements,
        integrity: m.integrity,
        channels: m.channels,
        harnesses: m.harnesses,
        fabrication: m.fabrication,
        jobs: m.jobs,
    };
    check_tree(&p)?;
    check_harnesses(&p.harnesses)?;
    let e = p.integrity.check();
    e.map_err(|(_, m)| format!("power and signal integrity: {m}"))?;
    if p.format < 2 {
        let own = p.parts.values_mut().filter_map(|x| x.footprint.as_mut());
        let placed = p.board.iter_mut().flat_map(|b| b.footprints.values_mut());
        own.chain(placed.map(|f| &mut f.footprint))
            .flat_map(|f| &mut f.pads)
            .for_each(open_pad);
    }
    p.format = FORMAT;
    Ok(p)
}
/// What format 1 meant by a pad that listed copper only.
fn open_pad(pad: &mut Pad) {
    // It never printed paste into a hole, whatever the pad listed.
    pad.layers
        .retain(|l| pad.drill.is_none() || ![F_PASTE, B_PASTE].contains(l));
    if pad
        .layers
        .iter()
        .any(|l| [F_MASK, B_MASK, F_PASTE, B_PASTE].contains(l))
    {
        return;
    }
    for (cu, mask, paste) in [(F_CU, F_MASK, F_PASTE), (B_CU, B_MASK, B_PASTE)] {
        if pad.layers.contains(&cu) {
            pad.layers.push(mask);
            if pad.drill.is_none() {
                pad.layers.push(paste);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn harnesses_of_a_file_are_checked() {
        let dir = std::env::temp_dir().join(format!("cc-model-harness-{}", std::process::id()));
        for (name, list, good) in [
            ("SPI", "SCK CS X{I2C}".to_owned(), true),
            ("SPI", String::new(), false),
            ("S{", "A".into(), false),
            ("SPI", "A ".repeat(257), false),
        ] {
            let mut p = samples::divider();
            p.harnesses.insert(name.into(), list);
            save(&p, &dir).unwrap();
            assert_eq!(load(&dir).is_ok(), good, "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn format_1_pads_keep_their_openings() {
        let dir = std::env::temp_dir().join(format!("cc-model-v1-{}", std::process::id()));
        let mut p = samples::divider();
        p.format = 1;
        for q in p.parts.values_mut().filter_map(|q| q.footprint.as_mut()) {
            q.pads
                .iter_mut()
                .for_each(|x| x.layers.retain(|l| l.0 <= B_CU.0));
        }
        save(&p, &dir).unwrap();
        let back = load(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.format, FORMAT);
        assert_eq!(back.parts, samples::divider().parts);
    }
    #[test]
    fn variants_are_saved_and_older_manifests_still_open() {
        let dir = temp();
        let mut p = samples::divider();
        let symbol = *p.sheets[&p.root].symbols.keys().next().unwrap();
        let v = Variant {
            name: "Lite".into(),
            not_fitted: [symbol].into(),
            fields: [(symbol, [("value".into(), "1k".into())].into())].into(),
        };
        p.variants.insert(VariantId(5), v);
        p.active_variant = Some(VariantId(5));
        save(&p, &dir).unwrap();
        assert_eq!(load(&dir).unwrap(), p);
        let shown = p.resolved();
        let fields = &shown.sheets[&p.root].symbols[&symbol].fields;
        assert_eq!((&*fields["value"], &*fields["dnp"]), ("1k", "yes"));

        let file = dir.join(MANIFEST);
        let mut old: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        old.as_object_mut()
            .unwrap()
            .retain(|k, _| k != "variants" && k != "active_variant");
        fs::write(&file, old.to_string()).unwrap();
        assert_eq!(load(&dir).unwrap(), samples::divider());
        // A variant that is gone means the base design.
        p.variants.clear();
        assert!(matches!(p.resolved(), std::borrow::Cow::Borrowed(_)));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn round_trip_and_rejections() {
        let base = std::env::temp_dir().join(format!("ccraft-{:032x}", SheetId::new().0));
        let (a, b) = (base.join("a"), base.join("b"));
        let p = samples::divider();
        save(&p, &a).unwrap();
        let q = load(&a).unwrap();
        assert_eq!(p, q);
        save(&q, &b).unwrap();
        let sheet = file("sheets", p.root.0);
        let mut names = vec![MANIFEST.to_string(), "board.json".into(), sheet.clone()];
        names.extend(p.parts.keys().map(|id| file("parts", id.0)));
        for n in &names {
            assert_eq!(fs::read(a.join(n)).unwrap(), fs::read(b.join(n)).unwrap());
            assert!(!a.join(format!("{n}.tmp")).exists());
        }
        let edit = |n: &str, from: &str, to: &str| {
            let old = fs::read_to_string(a.join(n)).unwrap();
            assert!(old.contains(from));
            fs::write(a.join(n), old.replacen(from, to, 1)).unwrap();
            let e = load(&a).unwrap_err();
            fs::write(a.join(n), old).unwrap();
            e
        };
        assert!(
            edit(MANIFEST, &format!("\"format\": {FORMAT}"), "\"format\": 99").contains("newer")
        );
        assert!(edit(&sheet, "\"mirror\"", "\"foreign\": 1, \"mirror\"").contains("foreign"));
        edit("board.json", "{", "");
        assert!(load(&a).is_ok());
        fs::remove_dir_all(base).unwrap();
    }
    fn temp() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ccraft-{:032x}", SheetId::new().0))
    }
    /// Adds a child sheet and drops a part, so both lists change.
    fn changed(p: &Project) -> Project {
        let mut q = p.clone();
        let id = SheetId::new();
        q.name = "changed".into();
        q.sheets.insert(id, Sheet::default());
        q.sheets.get_mut(&p.root).unwrap().children.push(SheetRef {
            repeat: 0,
            channel: None,
            sheet: id,
            at: Pt::default(),
            size: Pt::new(1, 1),
            ports: vec![],
        });
        q.parts.pop_first();
        q
    }
    #[test]
    fn a_crash_while_saving_leaves_a_whole_project() {
        let old = samples::divider();
        let new = changed(&old);
        let mut files: Vec<String> = new.sheets.keys().map(|k| file("sheets", k.0)).collect();
        files.extend(new.parts.keys().map(|k| file("parts", k.0)));
        files.extend(["board.json".into(), MANIFEST.into()]);
        // Crash before the commit: some or all of the new files are written.
        let dir = temp();
        save(&old, &dir).unwrap();
        stage_all(&new, &dir).unwrap();
        assert_eq!(load(&dir).unwrap(), old);
        for f in &files {
            fs::write(dir.join(tmp(f)), "{ half").unwrap();
            assert_eq!(load(&dir).unwrap(), old);
        }
        save(&new, &dir).unwrap();
        assert_eq!(load(&dir).unwrap(), new);
        fs::remove_dir_all(&dir).unwrap();
        // Crash after the commit, with the first `n` files renamed.
        for n in 0..=files.len() {
            let dir = temp();
            save(&old, &dir).unwrap();
            stage_all(&new, &dir).unwrap();
            commit(&dir).unwrap();
            for f in &files[..n] {
                publish(&dir, f).unwrap();
            }
            assert_eq!(load(&dir).unwrap(), new, "{n}");
            save(&old, &dir).unwrap();
            assert_eq!(load(&dir).unwrap(), old, "{n}");
            assert!(!dir.join(COMMITTED).exists());
            fs::remove_dir_all(&dir).unwrap();
        }
    }
    #[test]
    fn programs_on_one_folder_take_turns() {
        let dir = temp();
        let p = samples::divider();
        save(&p, &dir).unwrap();
        let other = changed(&p);
        std::thread::scope(|t| {
            for p in [&p, &other] {
                t.spawn(|| (0..15).for_each(|_| save(p, &dir).unwrap()));
            }
            t.spawn(|| (0..30).for_each(|_| drop(load(&dir).unwrap())));
        });
        // A folder that an older version left broken is repaired by the next save.
        fs::write(dir.join(tmp(MANIFEST)), "{").unwrap();
        fs::write(dir.join(COMMITTED), "").unwrap();
        save(&p, &dir).unwrap();
        assert_eq!(load(&dir).unwrap().sheets, p.sheets);
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn saving_removes_only_its_own_stale_files() {
        let dir = temp();
        let new = samples::divider();
        let old = changed(&new);
        let gone = file("sheets", old.sheets.keys().last().unwrap().0);
        let alien = [
            "sheets/notes.json",
            "sheets/0000000000000000000000000000000A.json",
            "sheets/00000000000000000000000000000077.txt",
            "parts/77.json",
            "00000000000000000000000000000077.json",
        ];
        let orphan = file("parts", 0x77);
        save(&old, &dir).unwrap();
        for f in alien {
            fs::write(dir.join(f), "mine").unwrap();
        }
        fs::create_dir(dir.join(file("sheets", 0x78))).unwrap();
        fs::write(dir.join(&orphan), "{}").unwrap();
        save(&new, &dir).unwrap();
        assert!(!dir.join(&gone).exists() && !dir.join(&orphan).exists());
        assert!(alien.iter().all(|f| dir.join(f).exists()));
        assert!(dir.join(file("sheets", 0x78)).is_dir());
        assert_eq!(load(&dir).unwrap(), new);
        // A folder that lost its manifest keeps everything.
        fs::remove_file(dir.join(MANIFEST)).unwrap();
        fs::write(dir.join(&orphan), "{}").unwrap();
        save(&new, &dir).unwrap();
        assert!(dir.join(&orphan).exists());
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn a_broken_sheet_tree_is_rejected() {
        let p = changed(&samples::divider());
        let child = p.sheets[&p.root].children[0].clone();
        assert!(check_tree(&p).is_ok());
        let with = |parent: SheetId, sheet: SheetId| {
            let mut q = p.clone();
            let c = SheetRef {
                sheet,
                ..child.clone()
            };
            q.sheets.get_mut(&parent).unwrap().children.push(c);
            check_tree(&q).is_err()
        };
        assert!(with(p.root, child.sheet), "used twice");
        assert!(with(child.sheet, p.root), "root as a child");
        assert!(with(p.root, SheetId(9)), "missing");
        let mut q = p.clone();
        q.root = SheetId(9);
        q.sheets
            .get_mut(&child.sheet)
            .unwrap()
            .children
            .push(SheetRef {
                sheet: p.root,
                ..child.clone()
            });
        assert!(check_tree(&q).is_err(), "a loop");
    }
    #[test]
    fn format_1_printed_no_paste_into_holes() {
        let p = samples::divider();
        let mut pads = p
            .parts
            .values()
            .filter_map(|q| q.footprint.as_ref())
            .flat_map(|f| &f.pads);
        let mut pad = pads.next().unwrap().clone();
        pad.layers = vec![F_CU, B_CU, F_MASK, F_PASTE];
        pad.drill = Some(Drill {
            size: Pt::mm(1.0, 1.0),
            plated: true,
        });
        open_pad(&mut pad);
        assert_eq!(pad.layers, [F_CU, B_CU, F_MASK]);
    }
}
