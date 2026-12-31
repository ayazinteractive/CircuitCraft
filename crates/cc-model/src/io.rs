//! Reading and writing the project folder (CONTRACTS §5).
use crate::*;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{fs, io::Write, path::Path};

/// The format this version writes, and the newest one it can read.
pub const FORMAT: u32 = 1;
const MANIFEST: &str = "project.ccraft";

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
fn write<T: Serialize>(dir: &Path, name: &str, v: &T) -> Result<(), String> {
    let path = dir.join(name);
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    // Goes through Value so that keys are sorted.
    let value = serde_json::to_value(v).map_err(|e| err(&e))?;
    let mut text = serde_json::to_string_pretty(&value).map_err(|e| err(&e))?;
    text.push('\n');
    let tmp = dir.join(format!("{name}.tmp"));
    let mut f = fs::File::create(&tmp).map_err(|e| err(&e))?;
    f.write_all(text.as_bytes()).map_err(|e| err(&e))?;
    f.sync_all().map_err(|e| err(&e))?;
    fs::rename(&tmp, &path).map_err(|e| err(&e))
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
    let path = dir.join(name);
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let text = fs::read_to_string(&path).map_err(|e| err(&e))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| err(&e))?;
    if name == MANIFEST {
        check_format(
            value["format"]
                .as_u64()
                .ok_or_else(|| err(&"missing \"format\""))?,
        )?;
    }
    let out = T::deserialize(&value).map_err(|e| err(&e))?;
    let model = serde_json::to_value(&out).map_err(|e| err(&e))?;
    match unknown(&value, &model) {
        Some(k) => Err(err(&format!("unknown field: {k}"))),
        None => Ok(out),
    }
}

pub fn save(p: &Project, dir: &Path) -> Result<(), String> {
    check_format(p.format.into())?;
    for sub in ["sheets", "parts"] {
        fs::create_dir_all(dir.join(sub)).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    for (id, s) in &p.sheets {
        write(dir, &file("sheets", id.0), s)?;
    }
    for (id, s) in &p.parts {
        write(dir, &file("parts", id.0), s)?;
    }
    if let Some(board) = &p.board {
        let mut board = board.clone();
        for z in board.zones.values_mut() {
            z.fill.clear();
            z.filled_at = None;
        }
        write(dir, "board.json", &board)?;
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
    };
    write(dir, MANIFEST, &manifest)
}
pub fn load(dir: &Path) -> Result<Project, String> {
    let m: Manifest = read(dir, MANIFEST)?;
    let sheets = m.sheets.into_iter();
    let parts = m.parts.into_iter();
    Ok(Project {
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(edit(MANIFEST, "\"format\": 1", "\"format\": 2").contains("newer"));
        assert!(edit(&sheet, "\"mirror\"", "\"foreign\": 1, \"mirror\"").contains("foreign"));
        edit("board.json", "{", "");
        assert!(load(&a).is_ok());
        fs::remove_dir_all(base).unwrap();
    }
}
