//! Documents: PDF, BOM and the complete output folder.
use crate::run::{Res, bad, board, err, failed, params, parse};
use crate::{Access, CommandError, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "export.bom",
        label: "Export BOM",
        icon: "bom",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"File to write; without it the CSV text is returned"},"format":{"enum":["csv","html"]},"group":{"type":"array","items":{"type":"string"},"description":"Fields that must be equal for parts to share a line; the default is value, footprint and part number"},"overwrite":{"type":"boolean"}},"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.pdf",
        label: "Export PDF",
        icon: "bom",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string"},"what":{"enum":["schematic","board","both"]},"layers":{"type":"array","items":{"type":"integer"},"description":"Board layers, one page each; the assembly drawings are always added"},"overwrite":{"type":"boolean"}},"required":["path","what"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.pick_place",
        label: "Export pick and place",
        icon: "bom",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string"},"overwrite":{"type":"boolean"}},"required":["path"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.all",
        label: "Export everything",
        icon: "gerber",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"Folder for all output files"},"overwrite":{"type":"boolean"},"force":{"type":"boolean","description":"Export even with open DRC errors or unrouted connections"}},"required":["path"],"additionalProperties":false}"#,
    },
];

#[derive(Clone, Copy, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Csv,
    Html,
}
#[derive(Clone, Copy, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Schematic,
    Board,
    Both,
}
params! {
    BomP { path: Option<PathBuf>, format: Option<Format>, #[serde(default)] group: Vec<String>, #[serde(default)] overwrite: bool }
    PdfP { path: PathBuf, what: What, layers: Option<Vec<LayerId>>, #[serde(default)] overwrite: bool }
    PickP { path: PathBuf, #[serde(default)] overwrite: bool }
    AllP { path: PathBuf, #[serde(default)] overwrite: bool, #[serde(default)] force: bool }
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "export.bom" => parse(v).and_then(|q| bom(q, next, access)),
        "export.pdf" => parse(v).and_then(|q| pdf(q, next, access)),
        "export.pick_place" => parse(v).and_then(|q: PickP| {
            board(next)?;
            let text = cc_fab::pick_place_csv(next);
            one(access, &q.path, text.into_bytes(), q.overwrite)
        }),
        "export.all" => parse(v).and_then(|q| all(q, next, access)),
        _ => return None,
    })
}
fn bom(q: BomP, p: &Project, access: &Access) -> Res<Value> {
    let table = cc_fab::bom(p, &q.group).map_err(|e| bad("group", e))?;
    let Some(path) = &q.path else {
        if q.format == Some(Format::Html) {
            return Err(bad("path", "The html BOM is a file; pass a path for it"));
        }
        return Ok(json!({"csv": table.csv()}));
    };
    let page = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("html"));
    let html = q.format.map_or(page, |f| f == Format::Html);
    let text = if html { table.html(p) } else { table.csv() };
    one(access, path, text.into_bytes(), q.overwrite)
}
fn pdf(q: PdfP, p: &Project, access: &Access) -> Res<Value> {
    let layers = match (q.what, q.layers) {
        (What::Schematic, Some(_)) => {
            return Err(bad("layers", "A schematic has no layers; leave them out"));
        }
        (What::Schematic, None) => None,
        (_, given) => {
            board(p)?;
            Some(given.unwrap_or_else(|| cc_fab::board_layers(p)))
        }
    };
    let bytes = cc_fab::pdf(p, q.what != What::Board, layers.as_deref()).map_err(failed)?;
    one(access, &q.path, bytes, q.overwrite)
}
fn one(access: &Access, path: &Path, bytes: Vec<u8>, overwrite: bool) -> Res<Value> {
    let path = access.check(path)?;
    write_all(&[(path.clone(), bytes)], overwrite)?;
    Ok(json!({"file": path}))
}
/// Writes every file or none: all are written under another name first, then renamed.
fn write_all(files: &[(PathBuf, Vec<u8>)], overwrite: bool) -> Res<()> {
    let there: Vec<String> = files
        .iter()
        .filter(|(f, _)| f.is_dir() || (!overwrite && f.symlink_metadata().is_ok()))
        .map(|(f, _)| f.display().to_string())
        .collect();
    if let Some(first) = there.first() {
        let more = match there.len() - 1 {
            0 => String::new(),
            n => format!(" and {n} more files"),
        };
        return Err(CommandError {
            field: Some("overwrite".into()),
            ..err(
                "exists",
                format!("{first}{more} already exist; pass overwrite: true to replace files"),
            )
        });
    }
    let mut ready: Vec<(PathBuf, &PathBuf)> = Vec::new();
    let mut write = || -> std::io::Result<()> {
        for (path, bytes) in files {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let name = format!(".{:032x}.tmp", ShapeId::new().0);
            let draft = path.with_file_name(name);
            ready.push((draft.clone(), path));
            let mut file = std::fs::File::create_new(&draft)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        for (draft, path) in &ready {
            std::fs::rename(draft, path)?;
        }
        Ok(())
    };
    write().map_err(|e| {
        for (draft, _) in &ready {
            let _ = std::fs::remove_file(draft);
        }
        failed(format!("The files could not be written: {e}"))
    })
}
fn stop(access: &Access) -> Res<()> {
    if access.cancel.is_cancelled() {
        return Err(err("cancelled", "Cancelled"));
    }
    Ok(())
}
/// A project name as a file name.
fn file_name(p: &Project) -> String {
    let safe = |c: char| {
        if c.is_alphanumeric() || "-_ ".contains(c) {
            c
        } else {
            '_'
        }
    };
    let name: String = p.name.chars().take(80).map(safe).collect();
    match name.trim() {
        "" => "board".into(),
        n => n.into(),
    }
}
fn all(q: AllP, p: &Project, access: &Access) -> Res<Value> {
    let b = board(p)?;
    // Refuses fills that are out of date, so nothing below runs on an old pour.
    let gerbers = cc_fab::gerbers(p).map_err(failed)?;
    let drc = cc_drc::Drc::new(p);
    let mut errors = drc.check(&access.cancel);
    stop(access)?;
    errors.retain(|f| f.severity == Severity::Error);
    let open = cc_net::ratsnest(b).len();
    if !q.force && (!errors.is_empty() || open > 0) {
        let first = errors.first().map(|f| format!(" (first: {})", f.message));
        return Err(err(
            "not_ready",
            format!(
                "The board is not ready: {} DRC errors{} and {open} unrouted connections. Run drc.run and fix them, or pass force: true to export anyway",
                errors.len(),
                first.unwrap_or_default()
            ),
        ));
    }
    let table = cc_fab::bom(p, &[]).map_err(failed)?;
    let layers = cc_fab::board_layers(p);
    let mut files: Vec<(String, Vec<u8>)> = gerbers
        .into_iter()
        .map(|(name, bytes)| (format!("gerber/{name}"), bytes))
        .collect();
    let mut add = |name: &str, bytes: Vec<u8>| files.push((name.into(), bytes));
    add("assembly/bom.csv", table.csv().into_bytes());
    add("assembly/bom.html", table.html(p).into_bytes());
    let places = cc_fab::pick_place_csv(p);
    add("assembly/pick-and-place.csv", places.into_bytes());
    if !p.sheets.is_empty() {
        let bytes = cc_fab::pdf(p, true, None).map_err(failed)?;
        add("docs/schematic.pdf", bytes);
    }
    let bytes = cc_fab::pdf(p, false, Some(&layers)).map_err(failed)?;
    add("docs/board.pdf", bytes);
    let pcb = cc_kicad::write_pcb(p).map_err(failed)?;
    add(&format!("{}.kicad_pcb", file_name(p)), pcb.into_bytes());
    let text = readme(p, &drc, &files, errors.len(), open)?;
    files.push(("README.txt".into(), text.into_bytes()));
    stop(access)?;

    let dir = access.check(&q.path)?;
    let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
    let files: Vec<(PathBuf, Vec<u8>)> = files
        .into_iter()
        // Each one again: a folder inside may be a link to somewhere else.
        .map(|(name, bytes)| Ok((access.check(&dir.join(name))?, bytes)))
        .collect::<Res<_>>()?;
    write_all(&files, q.overwrite)?;
    // An old layer file next to the new ones would be sent to the manufacturer with them.
    let mut other = Vec::new();
    for folder in ["gerber", "assembly", "docs"] {
        for f in std::fs::read_dir(dir.join(folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = format!("{folder}/{}", f.file_name().to_string_lossy());
            if !names.contains(&name) {
                other.push(name);
            }
        }
    }
    other.sort();
    Ok(json!({"files": names, "other_files": other}))
}
fn about(name: &str) -> String {
    let layer = |rest: &str| rest.trim_end_matches(".gbr").replace('-', " ");
    match name {
        "assembly/bom.csv" => "Bill of materials for spreadsheets".into(),
        "assembly/bom.html" => "Bill of materials for reading and printing".into(),
        "assembly/pick-and-place.csv" => {
            "Part positions, mm, same origin as the Gerber files".into()
        }
        "docs/schematic.pdf" => "Schematic".into(),
        "docs/board.pdf" => "Board layers and assembly drawings".into(),
        "gerber/edge.gbr" => "Board edge".into(),
        "gerber/drill-npth.drl" => "Holes without plating".into(),
        "gerber/drill-pth.drl" => "Plated holes through the whole board".into(),
        n if n.ends_with(".kicad_pcb") => "Board for KiCad 8 or later".into(),
        n => match n.strip_prefix("gerber/") {
            Some(l) if l.starts_with("copper-L") => {
                format!("Copper layer {}, counted from the top", layer(&l[8..]))
            }
            Some(l) if l.starts_with("drill-pth-") => {
                let ends = l[10..].trim_end_matches(".drl").replace("-L", " to L");
                format!("Plated holes from {ends}")
            }
            Some(l) if l.starts_with("silk") => layer(l).replace("silk", "Silkscreen,"),
            Some(l) if l.starts_with("mask") => layer(l).replace("mask", "Solder mask openings,"),
            Some(l) if l.starts_with("paste") => layer(l).replace("paste", "Solder paste,"),
            Some(l) => format!("Additional drawing, {}", layer(l)),
            None => String::new(),
        },
    }
}
fn readme(
    p: &Project,
    drc: &cc_drc::Drc,
    files: &[(String, Vec<u8>)],
    errors: usize,
    open: usize,
) -> Res<String> {
    let f = cc_fab::facts(p).map_err(failed)?;
    let mm = |v: Option<Nm>| v.map_or("none".into(), |v| format!("{} mm", v.to_mm()));
    // The smallest gap any rule allows; the check above makes sure that every real gap is at least that.
    let rules = p.rules.values().map(|r| &r.limits);
    let rules = rules.chain(p.classes.values().map(|c| &c.limits));
    let gap = rules
        .filter_map(|l| l.clearance)
        .chain(drc.limits_for(None, F_CU, Pt::default()).clearance)
        .min();
    let checked = if errors + open == 0 {
        "no errors, everything routed".into()
    } else {
        format!("NOT CLEAN: {errors} errors, {open} unrouted connections; exported anyway")
    };
    let mut rows = vec![
        ("Copper layers", f.copper_layers.to_string()),
        (
            "Board size",
            format!("{} x {} mm", f.size.x.to_mm(), f.size.y.to_mm()),
        ),
        ("Minimum track", mm(f.track)),
        ("Minimum gap", format!("{} (design rule)", mm(gap))),
        ("Minimum drill", mm(f.drill)),
        ("Design rule check", checked),
    ];
    for key in ["revision", "date"] {
        if let Some(v) = p.info.get(key).filter(|v| !v.trim().is_empty()) {
            let title = if key == "date" { "Date" } else { "Revision" };
            rows.insert(0, (title, v.trim().replace(char::is_control, " ")));
        }
    }
    let name = p.name.replace(char::is_control, " ");
    let mut out = format!("{name}\r\nMade with CircuitCraft\r\n\r\n");
    for (k, v) in rows {
        out += &format!("{:<20}{v}\r\n", format!("{k}:"));
    }
    out += "\r\nFiles\r\n";
    let wide = files.iter().map(|f| f.0.chars().count()).max().unwrap_or(0);
    for (name, _) in files {
        out += &format!("  {name:<wide$}  {}\r\n", about(name));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("cc-outputs-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn routed() -> Session {
        let mut s = Session::new(samples::divider());
        s.execute("route.auto", &json!({})).unwrap();
        s.execute("pour.create", &json!({"net": "0", "layer": 31}))
            .unwrap();
        s
    }
    #[test]
    fn everything_or_nothing() {
        let d = dir("all");
        let out = d.0.join("out");
        let mut s = routed();
        let go = |s: &mut Session, extra: Value| {
            let mut v = json!({"path": out});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            s.execute("export.all", &v)
        };
        // The pour was never filled.
        let e = go(&mut s, json!({"force": true})).unwrap_err();
        assert!(e.message.contains("pour.fill"), "{e:?}");
        s.execute("pour.fill", &json!({})).unwrap();
        // One file in the way stops all the others.
        std::fs::create_dir_all(out.join("docs")).unwrap();
        std::fs::write(out.join("docs/board.pdf"), "mine").unwrap();
        assert_eq!(go(&mut s, json!({})).unwrap_err().code, "exists");
        assert_eq!(std::fs::read(out.join("docs/board.pdf")).unwrap(), b"mine");
        assert!(!out.join("gerber").exists() && !out.join("README.txt").exists());
        std::fs::write(out.join("docs/old.pdf"), "old").unwrap();

        let r = go(&mut s, json!({"overwrite": true})).unwrap();
        assert_eq!(r["other_files"], json!(["docs/old.pdf"]));
        let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
        let mut wanted: Vec<String> = Vec::new();
        for f in r["files"].as_array().unwrap() {
            let f = f.as_str().unwrap();
            assert!(out.join(f).metadata().unwrap().len() > 0, "{f}");
            assert!(f == "README.txt" || readme.contains(f), "{f}");
            wanted.push(f.into());
        }
        for f in [
            "gerber/copper-L2.gbr",
            "assembly/bom.html",
            "docs/schematic.pdf",
            "divider.kicad_pcb",
        ] {
            assert!(wanted.iter().any(|w| w == f), "{f}");
        }
        for text in [
            "Copper layers:      2\r\n",
            "40 x 30 mm",
            "no errors",
            "Copper layer 1,",
        ] {
            assert!(readme.contains(text), "{text}\n{readme}");
        }
        // No drafts are left behind.
        let left = std::fs::read_dir(out.join("gerber")).unwrap();
        assert!(
            left.flatten()
                .all(|f| !f.file_name().to_string_lossy().starts_with('.'))
        );
    }
    #[test]
    fn an_unfinished_board_needs_force() {
        let d = dir("force");
        let mut s = Session::new(samples::divider());
        let out = d.0.join("out");
        let e = s.execute("export.all", &json!({"path": out})).unwrap_err();
        assert_eq!(e.code, "not_ready");
        assert!(e.message.contains("unrouted") && !out.exists(), "{e:?}");
        s.execute("export.all", &json!({"path": out, "force": true}))
            .unwrap();
        let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(readme.contains("NOT CLEAN"), "{readme}");
    }
    #[cfg(unix)]
    #[test]
    fn a_linked_folder_does_not_lead_out() {
        let d = dir("link");
        let (inside, outside) = (d.0.join("in"), d.0.join("out"));
        for f in [&inside, &outside] {
            std::fs::create_dir_all(f).unwrap();
        }
        std::os::unix::fs::symlink(&outside, inside.join("gerber")).unwrap();
        let access = Access {
            roots: Some(vec![inside.clone()]),
            ..Default::default()
        };
        let v = json!({"path": inside, "force": true, "overwrite": true});
        let mut s = Session::new(samples::divider());
        let e = s.execute_with("export.all", &v, &access).unwrap_err();
        assert_eq!(e.code, "outside_allowed");
        assert!(!inside.join("README.txt").exists());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        for id in ["export.pdf", "export.bom", "export.pick_place"] {
            let mut v = json!({"path": outside.join("x")});
            if id == "export.pdf" {
                v["what"] = json!("both");
            }
            let e = s.execute_with(id, &v, &access).unwrap_err();
            assert_eq!(e.code, "outside_allowed", "{id}");
        }
    }
    #[test]
    fn single_files() {
        let d = dir("one");
        let mut s = routed();
        let run = |s: &mut Session, id: &str, v: Value| s.execute(id, &v).map_err(|e| e.code);
        let bom = d.0.join("bom.html");
        assert!(run(&mut s, "export.bom", json!({})).unwrap()["csv"].is_string());
        run(&mut s, "export.bom", json!({"path": bom})).unwrap();
        assert!(
            std::fs::read_to_string(&bom)
                .unwrap()
                .starts_with("<!DOCTYPE")
        );
        let again = run(&mut s, "export.bom", json!({"path": bom}));
        assert_eq!(again, Err("exists".into()));
        for wrong in [
            json!({"group": ["colour"]}),
            json!({"format": "html"}),
            json!({"format": "xls"}),
        ] {
            let r = run(&mut s, "export.bom", wrong.clone());
            assert_eq!(r, Err("invalid_params".into()), "{wrong}");
        }
        let path = d.0.join("a.pdf");
        let r = run(&mut s, "export.pdf", json!({"path": path, "what": "both"}));
        assert_eq!(r, Err("failed".into()), "the pour is not filled");
        run(&mut s, "pour.fill", json!({})).unwrap();
        run(&mut s, "export.pdf", json!({"path": path, "what": "both"})).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-1.7"));
        let r = run(
            &mut s,
            "export.pdf",
            json!({"path": path, "what": "board", "layers": [77], "overwrite": true}),
        );
        assert_eq!(r, Err("failed".into()));
        run(
            &mut s,
            "export.pick_place",
            json!({"path": d.0.join("p.csv")}),
        )
        .unwrap();
        let depth = s.undo_depth();
        run(&mut s, "export.bom", json!({})).unwrap();
        assert_eq!(s.undo_depth(), depth);
    }
}
