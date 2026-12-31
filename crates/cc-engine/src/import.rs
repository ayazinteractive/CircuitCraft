//! Opening projects of other programs.
use crate::run::{Res, err, failed, params, parse};
use crate::{Access, CommandSpec, Effect};
use cc_kicad::{Host, NetPins};
use cc_model::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

params! { From { path: PathBuf } }
/// Far above any real board; a larger file would only fill the memory.
const MAX_FILE: u64 = 500_000_000;
pub const COMMANDS: &[CommandSpec] = &[CommandSpec {
    id: "project.import_kicad",
    label: "Import KiCad project",
    icon: "open",
    shortcut: None,
    effect: Effect::Destructive,
    input: r#"{"type":"object","description":"Replaces the open project. Replies {sheets, parts, tracks, warnings}; warnings name everything that was left out or changed","properties":{"path":{"type":"string","description":"A .kicad_pro for the whole project (KiCad 6 or later), or one .kicad_sch or .kicad_pcb"}},"required":["path"],"additionalProperties":false}"#,
}];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    (id == "project.import_kicad").then(|| {
        let path = parse::<From>(v)?.path;
        let (project, reply) = import(&path, access)?;
        *next = Arc::new(project);
        Ok(reply)
    })
}
fn import(path: &Path, access: &Access) -> Res<(Project, Value)> {
    access.check(path)?;
    let read = |path: &Path| {
        if access.cancel.is_cancelled() {
            return Err("Cancelled".to_string());
        }
        let path = access.check(path).map_err(|e| e.message)?;
        let say = |e: std::io::Error| format!("{}: {e}", path.display());
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(say(e)),
            Ok(m) if !m.is_file() => return Err(format!("{} is not a file", path.display())),
            Ok(m) if m.len() > MAX_FILE => return Err(format!("{} is too large", path.display())),
            Ok(_) => {}
        }
        std::fs::read_to_string(&path).map(Some).map_err(say)
    };
    let home = path.parent().unwrap_or(Path::new(""));
    let table = read(&home.join("fp-lib-table")).ok().flatten();
    let own = table
        .and_then(|t| cc_kicad::library_table(&t).ok())
        .unwrap_or_default();
    // The project's own libraries first, as in KiCad.
    let local = |id: &str| {
        let (library, name) = id.split_once(':')?;
        let plain = Path::new(name).file_name().is_some_and(|f| f == name);
        let folder = own.iter().find_map(|(_, uri)| {
            let dir = home.join(uri.strip_prefix("${KIPRJMOD}/")?);
            (dir.file_stem()? == library).then_some(dir)
        })?;
        let text = read(&folder.join(format!("{name}.kicad_mod"))).ok()??;
        let mut f = cc_kicad::parse_footprint(&text).ok().filter(|_| plain)?;
        f.name = id.into();
        Some(f)
    };
    let footprint = |id: &str| {
        local(id).or_else(|| {
            let index = cc_library::open_default(&access.cancel).ok()?;
            index.footprint(id).ok()
        })
    };
    let host = Host {
        read: &read,
        footprint: &footprint,
        nets: &nets,
    };
    let out = cc_kicad::import(path, &host).map_err(failed)?;
    if access.cancel.is_cancelled() {
        return Err(err("cancelled", "Cancelled"));
    }
    let p = out.project;
    let mut warnings = out.warnings;
    // KiCad picks one of the names and may leave pieces with the others apart.
    let (_, findings) = cc_net::extract(&p);
    let mut mixed = findings
        .iter()
        .filter(|f| f.code == "conflicting-net-names");
    warnings.extend(
        mixed
            .by_ref()
            .take(20)
            .map(|f| format!("check this net against KiCad: {}", f.message)),
    );
    match mixed.count() {
        0 => {}
        n => warnings.push(format!(
            "{n} more nets have more than one name; erc.run lists them all"
        )),
    }
    let leads = p.leads();
    let symbols = p.symbols().filter(|(id, _)| leads.get(id) == Some(id));
    let parts = symbols.filter(|(_, y)| {
        let part = p.parts.get(&y.part);
        part.is_some_and(|x| !x.prefix.starts_with('#'))
    });
    let reply = json!({
        "sheets": p.sheets.len(),
        "parts": parts.count(),
        "tracks": p.board.as_ref().map_or(0, |b| b.tracks.len()),
        "warnings": warnings,
    });
    Ok((p, reply))
}
fn nets(p: &Project) -> Vec<NetPins> {
    // Footprints belong to the first unit of a component.
    let leads = p.leads();
    let named = |n: &cc_net::Net| {
        let wires = n
            .wires
            .iter()
            .filter_map(|(s, w)| p.sheets.get(s)?.wires.get(w));
        let pins = n.pins.iter().filter_map(|(s, r)| {
            let y = p.sheets.get(s)?.symbols.get(&r.symbol)?;
            let part = p.parts.get(&y.part)?;
            let mut own = part.pins.iter().filter(|x| x.number == r.pin);
            // A hidden supply pin names its net too.
            let named = own.any(|x| x.hidden && x.kind == PinKind::PowerIn);
            Some(named || part.prefix == "#PWR")
        });
        n.is_ground
            || wires.into_iter().any(|w| w.net_name.is_some())
            || pins.into_iter().any(|x| x)
    };
    let all = cc_net::extract(p).0.into_iter();
    all.map(|n| NetPins {
        automatic: !named(&n),
        name: n.name.0,
        pins: n
            .pins
            .into_iter()
            .map(|(_, r)| (leads[&r.symbol], r.pin))
            .collect(),
        wires: n.wires.into_iter().map(|w| w.1).collect(),
    })
    .collect()
}
#[cfg(test)]
mod tests;
