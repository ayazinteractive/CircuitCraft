//! The user's own libraries: KiCad's formats in one folder of ours, so other tools read them too. Nothing outside that
//! folder is ever written.
//!
//! `Name.kicad_sym` and `Name.pretty` are the library. `Name.versions/<part>/<time>.kicad_sym` (and `.kicad_mod`) hold
//! what a part was before each change. Version, note, SPICE model, body height and the areas that KiCad's symbols cannot
//! say as we do are ordinary properties.
use crate::{Index, folders, parallel, stem, write_atomically};
use cc_model::*;
use std::cmp::Ordering::Equal;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

pub const VERSION: &str = "Library version";
pub const NOTE: &str = "Library note";
const SPICE: &str = "CircuitCraft.Spice";
const HEIGHT: &str = "CircuitCraft.Height";
const AREAS: &str = "CircuitCraft.Areas";
const HEAD: &str =
    "(kicad_symbol_lib (version 20231120) (generator \"circuitcraft\") (generator_version \"8.0\")";

/// The folder of our libraries; `CIRCUITCRAFT_LIBRARIES` names another one.
pub fn root() -> Option<PathBuf> {
    let env = std::env::var_os("CIRCUITCRAFT_LIBRARIES").map(PathBuf::from);
    let home = || Some(crate::home()?.join("Documents/CircuitCraft/Libraries"));
    env.filter(|p| p.is_absolute()).or_else(home)
}

// --- Writing symbols ---
fn q(s: &str) -> String {
    let s = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", s.replace('\n', "\\n").replace('\r', "\\r"))
}
/// In a symbol y points up.
fn xy(p: Pt) -> String {
    format!("{} {}", p.x.to_mm(), Nm(-p.y.0).to_mm())
}
/// The name of a symbol in the file.
fn title(name: &str) -> String {
    q(&cc_kicad::escape(name))
}
fn drawing(d: &Drawing) -> Result<String, String> {
    let pen = format!("(stroke (width {}) (type default))", d.width.to_mm());
    let line = |p: &[Pt], fill: &str| {
        let p: Vec<String> = p.iter().map(|p| format!("(xy {})", xy(*p))).collect();
        format!(
            "(polyline (pts {}) {pen} (fill (type {fill})))",
            p.join(" ")
        )
    };
    Ok(match &d.kind {
        DrawingKind::Seg(Seg::Line { a, b }) => line(&[*a, *b], "none"),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => format!(
            "(arc (start {}) (mid {}) (end {}) {pen} (fill (type none)))",
            xy(*a),
            xy(*mid),
            xy(*b)
        ),
        DrawingKind::Circle { c, r } => format!(
            "(circle (center {}) (radius {}) {pen} (fill (type none)))",
            xy(*c),
            r.to_mm()
        ),
        DrawingKind::Poly(p) => {
            let (ring, body) = area(p);
            line(&ring, if body { "background" } else { "outline" })
        }
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => format!(
            "(text {} (at {} {}) (effects (font (size {h} {h}))))",
            q(text),
            xy(*at),
            rot.0.rem_euclid(360_000) / 100,
            h = height.to_mm()
        ),
    })
}
/// The closed line that an area is written as; `true`: it is the box of a symbol, which is filled with the background
/// there, an arrow head with the pen's color.
fn area(p: &Poly) -> (Vec<Pt>, bool) {
    let closed = |mut r: Vec<Pt>| {
        // KiCad's own areas are closed already.
        if r.first() != r.last() {
            r.extend(r.first().copied());
        }
        r
    };
    let mut ring = closed(p.outer.clone());
    // KiCad knows no holes: a cut leads to each of them and back.
    for hole in &p.holes {
        let hole = closed(hole.clone());
        let long = |i: usize, k: usize| Some(cc_geom::dist(*ring.get(i)?, *hole.get(k)?));
        let all = (0..ring.len()).flat_map(|i| (0..hole.len()).map(move |k| (i, k)));
        let near = all.min_by(|a, b| long(a.0, a.1).partial_cmp(&long(b.0, b.1)).unwrap_or(Equal));
        if let Some((i, k)) = near {
            let around = hole.iter().skip(k).chain(hole.iter().take(k + 1).skip(1));
            let cut: Vec<Pt> = around.chain(ring.get(i)).copied().collect();
            ring.splice(i + 1..i + 1, cut);
        }
    }
    let square = |w: &[Pt]| w[0].x == w[1].x || w[0].y == w[1].y;
    let body = p.holes.is_empty() && ring.len() == 5 && ring.windows(2).all(square);
    (ring, body)
}
/// What the reader makes of an area.
fn area_back(p: &Poly) -> Vec<DrawingKind> {
    let (outer, body) = area(p);
    if !body {
        let holes = Vec::new();
        return vec![DrawingKind::Poly(Poly { outer, holes })];
    }
    let line = |w: &[Pt]| DrawingKind::Seg(Seg::Line { a: w[0], b: w[1] });
    outer.windows(2).map(line).collect()
}
/// The unit and the shape of every area that the file says in another way.
fn areas(part: &Part) -> Vec<(usize, &Poly)> {
    let units = part.units.iter().map(|u| &u.drawings);
    let all = std::iter::once(&part.drawings).chain(units).enumerate();
    all.flat_map(|(unit, v)| v.iter().map(move |d| (unit, d)))
        .filter_map(|(unit, d)| match &d.kind {
            k @ DrawingKind::Poly(p) if area_back(p) != std::slice::from_ref(k) => Some((unit, p)),
            _ => None,
        })
        .collect()
}
/// Puts the areas back in the place of what the file says. One that somebody changed in KiCad stays as it is there.
fn restore_areas(part: &mut Part, areas: Vec<(usize, Poly)>) {
    for (unit, p) in areas {
        let drawings = match unit {
            0 => Some(&mut part.drawings),
            n => part.units.get_mut(n - 1).map(|u| &mut u.drawings),
        };
        let Some(drawings) = drawings else { continue };
        let back = area_back(&p);
        let same = |w: &[Drawing]| w.iter().map(|d| &d.kind).eq(&back);
        if let Some(i) = drawings.windows(back.len()).position(same) {
            let (layer, width) = (drawings[i].layer, drawings[i].width);
            let kind = DrawingKind::Poly(p);
            let new = Drawing { layer, width, kind };
            drawings.splice(i..i + back.len(), [new]);
        }
    }
}
/// The body of one unit. A line from a pin towards the body is that pin's length.
fn body(
    name: &str,
    n: u8,
    label: &str,
    pins: &[&Pin],
    drawings: &[Drawing],
) -> Result<String, String> {
    let mut lines: Vec<&Drawing> = drawings.iter().collect();
    let mut out = String::new();
    let mut tail = String::new();
    for p in pins {
        let long = |d: &Drawing| {
            let DrawingKind::Seg(Seg::Line { a, b }) = d.kind else {
                return 0;
            };
            let far = if a == p.at { b } else { a };
            let long = (far.x - p.at.x).0.abs() + (far.y - p.at.y).0.abs();
            let towards = cc_geom::place(Pt::new(-long, 0), p.at, p.dir, false);
            let hit = !p.hidden && (a == p.at || b == p.at) && towards == far;
            if hit { long } else { 0 }
        };
        // The longest, or writing the same part twice could give two answers.
        let lead = lines.iter().enumerate().map(|(i, d)| (long(d), i)).max();
        let length = Nm(lead.map_or(0, |l| l.0));
        if let Some((1.., i)) = lead {
            lines.remove(i);
        }
        let kind = match p.kind {
            PinKind::Input => "input",
            PinKind::Output => "output",
            PinKind::Bidirectional => "bidirectional",
            PinKind::Passive => "passive",
            PinKind::PowerIn => "power_in",
            PinKind::PowerOut => "power_out",
            PinKind::OpenCollector => "open_collector",
            PinKind::NoConnect => "no_connect",
        };
        let font = "(effects (font (size 1.27 1.27)))";
        let _ = writeln!(
            tail,
            "(pin {kind} line (at {} {}) (length {}){} (name {} {font}) (number {} {font}))",
            xy(p.at),
            (p.dir.0 + 180_000).rem_euclid(360_000) / 1000,
            length.to_mm(),
            if p.hidden { " (hide yes)" } else { "" },
            q(&p.name),
            q(&p.number)
        );
    }
    let _ = writeln!(out, "(symbol {}", title(&format!("{name}_{n}_1")));
    if !label.is_empty() {
        let _ = writeln!(out, "(unit_name {})", q(label));
    }
    for d in lines {
        out += &drawing(d)?;
        out.push('\n');
    }
    Ok(out + &tail + ")\n")
}
/// One symbol of a library file. `more`: KiCad's search data, which the part itself does not have.
fn symbol(part: &Part, more: &[(&str, String)]) -> Result<String, String> {
    let name = part.name.as_str();
    let power = part.prefix.starts_with("#PWR");
    let mut o = format!("(symbol {}", title(name));
    if power {
        o += " (power)";
    }
    for (on, key) in [
        (part.hide_numbers, "pin_numbers"),
        (part.hide_names, "pin_names"),
    ] {
        if on {
            let _ = write!(o, " ({key} (hide yes))");
        }
    }
    o += " (exclude_from_sim no) (in_bom yes) (on_board yes)\n";
    let get = |k: &str| part.fields.get(k).cloned().unwrap_or_default();
    let value = Some(get("value")).filter(|v| !v.is_empty());
    let mut fields = vec![
        ("Reference", part.prefix.clone()),
        ("Value", value.unwrap_or_else(|| name.into())),
        ("Footprint", get("footprint")),
        ("Datasheet", get("datasheet")),
        ("Description", get("description")),
    ];
    let known = ["value", "footprint", "datasheet", "description", "library"];
    let rest = part
        .fields
        .iter()
        .filter(|(k, _)| !known.contains(&k.as_str()));
    fields.extend(rest.map(|(k, v)| (k.as_str(), v.clone())));
    fields.extend(more.iter().cloned());
    // Two pins may look like a generic part to the reader, so "no model" is written too.
    if part.spice.is_some() || part.pins.len() == 2 {
        let model = serde_json::to_string(&part.spice).map_err(|e| e.to_string())?;
        fields.push((SPICE, model));
    }
    let areas = areas(part);
    if !areas.is_empty() {
        let text = serde_json::to_string(&areas).map_err(|e| e.to_string())?;
        fields.push((AREAS, text));
    }
    for (i, (k, v)) in fields.iter().enumerate() {
        let hide = if i < 2 { "" } else { " (hide yes)" };
        let _ = writeln!(
            o,
            "(property {} {} (at 0 {} 0) (effects (font (size 1.27 1.27)){hide}))",
            q(k),
            q(v),
            [2.54, -2.54].get(i).unwrap_or(&0.0)
        );
    }
    let of = |unit| {
        part.pins
            .iter()
            .filter(|p| p.unit == unit)
            .collect::<Vec<_>>()
    };
    if part.units.is_empty() {
        o += &body(
            name,
            1,
            "",
            &part.pins.iter().collect::<Vec<_>>(),
            &part.drawings,
        )?;
    } else {
        o += &body(name, 0, "", &of(0), &part.drawings)?;
        for (n, u) in (1..=u8::MAX).zip(&part.units) {
            o += &body(name, n, &u.name, &of(n), &u.drawings)?;
        }
    }
    Ok(o + ")\n")
}
/// A symbol as `cc_kicad` reads it, with what only our libraries say.
pub(crate) fn read(text: &str, name: &str) -> Result<Part, String> {
    let mut part = cc_kicad::parse_symbol(text, name)?;
    if let Some(model) = part.fields.remove(SPICE) {
        part.spice = serde_json::from_str(&model).map_err(|e| format!("{name}: {SPICE}: {e}"))?;
    }
    if let Some(text) = part.fields.remove(AREAS) {
        let areas = serde_json::from_str(&text).map_err(|e| format!("{name}: {AREAS}: {e}"))?;
        restore_areas(&mut part, areas);
    }
    Ok(part)
}
/// The body height one of our footprint files states; other libraries have none.
pub(crate) fn height(text: &str) -> Nm {
    let after = text.split_once(&format!("(property \"{HEIGHT}\" \""));
    let v = after.and_then(|a| a.1.split('"').next()?.parse::<f64>().ok());
    let v = v.filter(|v| (0.0..=1000.0).contains(v));
    v.map_or(Nm(0), Nm::mm)
}
fn footprint(f: &Footprint, name: &str) -> Result<String, String> {
    let placed = Placed {
        symbol: None,
        designator: "REF**".into(),
        footprint: Footprint {
            name: name.into(),
            ..f.clone()
        },
        at: Pt::default(),
        rot: Angle(0),
        back: false,
        locked: false,
        nets: BTreeMap::new(),
        not_fitted: false,
        value: String::new(),
    };
    let board = Board {
        footprints: BTreeMap::from([(FootprintId(1), placed)]),
        ..Default::default()
    };
    let project = Project {
        board: Some(board),
        ..Default::default()
    };
    // The board writer knows pads and layers already; a library footprint is one footprint of a board.
    let text = cc_kicad::write_pcb(&project)?;
    let from = text
        .find("(footprint ")
        .ok_or("the footprint was not written")?;
    let end = block(&text, from).ok_or("the footprint was not written")?;
    let block = text.get(from..end).unwrap_or_default();
    let (first, rest) = block
        .split_once('\n')
        .ok_or("the footprint was not written")?;
    let head = first.replace(" (at 0 0 0)", "").replace(" (at 0 0)", "");
    Ok(format!(
        "{head}\n(version 20240108) (generator \"circuitcraft\")\n(property {} {} (at 0 0 0) (layer \"F.Fab\") (hide yes) (effects (font (size 1 1) (thickness 0.15))))\n{rest}\n",
        q(HEIGHT),
        q(&f.height.to_mm().to_string()),
    ))
}

// --- Library files as text: what we do not change stays as it is ---
/// Where the list that starts at `from` ends.
fn block(text: &str, from: usize) -> Option<usize> {
    let (mut depth, mut quoted, mut skip) = (0_usize, false, false);
    for (i, c) in text.bytes().enumerate().skip(from) {
        match c {
            _ if skip => skip = false,
            b'\\' if quoted => skip = true,
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}
/// The symbols of a library by name with their place in the text.
fn symbols(text: &str) -> Result<Vec<(String, std::ops::Range<usize>)>, String> {
    // Every symbol is read once, so a damaged file is not made worse.
    let names = cc_kicad::symbol_headers(text)?.0;
    let mut out = Vec::new();
    let mut at = text.find('(').map_or(0, |i| i + 1);
    while let Some(i) = text
        .get(at..)
        .and_then(|t| t.find(['(', '"']))
        .map(|i| i + at)
    {
        if text.as_bytes().get(i) == Some(&b'"') {
            return Err("the library has a text where a list belongs".into());
        }
        let end = block(text, i).ok_or("the library file is damaged")?;
        if text.get(i..end).is_some_and(|b| b.starts_with("(symbol")) {
            let name = names.get(out.len()).ok_or("the library file is damaged")?;
            out.push((name.name.clone(), i..end));
        }
        at = end;
    }
    if out.len() != names.len() {
        return Err("the library file could not be read completely".into());
    }
    Ok(out)
}
/// The text with one symbol replaced, added or, without a `new` one, removed.
fn put(text: &str, name: &str, new: Option<&str>) -> Result<String, String> {
    let all = symbols(text)?;
    let new = new.unwrap_or_default();
    if let Some((_, r)) = all.iter().find(|s| s.0 == name) {
        let (a, b) = (text.get(..r.start), text.get(r.end..));
        return Ok([a.unwrap_or_default(), new.trim_end(), b.unwrap_or_default()].concat());
    }
    let end = text.rfind(')').ok_or("the library file is damaged")?;
    Ok([
        text.get(..end).unwrap_or_default().trim_end(),
        "\n",
        new,
        ")\n",
    ]
    .concat())
}

/// A file or folder name from a part or library name; what a file system refuses becomes "_".
fn file_name(name: &str) -> String {
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let mut name = name.replace(bad, "_").trim_start_matches('.').to_string();
    // Windows drops these at the end, and takes some names for devices whatever follows a dot.
    if name.ends_with(['.', ' ']) {
        name.push('_');
    }
    let first = name.split('.').next().unwrap_or_default().trim_end();
    let first = first.to_ascii_uppercase();
    let numbered = |d: &str| {
        let n = first.strip_prefix(d);
        n.is_some_and(|n| n.len() == 1 && n.bytes().all(|b| (b'1'..=b'9').contains(&b)))
    };
    if ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str()) || numbered("COM") || numbered("LPT")
    {
        name.insert(0, '_');
    }
    name
}
/// "20261231T101500": the time in UTC, which also sorts.
fn now() -> String {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let s = since.map_or(0, |d| d.as_secs());
    let (mut day, s) = (s / 86_400, s % 86_400);
    let leap = |y: u64| y.is_multiple_of(4) && !y.is_multiple_of(100) || y.is_multiple_of(400);
    let mut year = 1970;
    while day >= 365 + u64::from(leap(year)) {
        day -= 365 + u64::from(leap(year));
        year += 1;
    }
    let mut month = 1;
    for days in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
    ] {
        if day < days {
            break;
        }
        day -= days;
        month += 1;
    }
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    format!("{year}{month:02}{:02}T{h:02}{m:02}{s:02}", day + 1)
}
/// One library of ours.
#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    pub name: String,
    /// Its `.kicad_sym` file.
    pub file: PathBuf,
}
/// A part of a library as it was before a change.
#[derive(Clone, Debug, PartialEq)]
pub struct Old {
    /// The time it was replaced.
    pub replaced: String,
    pub version: String,
    pub note: String,
    file: PathBuf,
}
impl Library {
    /// The library with this name in our folder `root`, whether it exists or not.
    pub fn at(root: &Path, name: &str) -> Result<Self, String> {
        if name.trim() != name || name.is_empty() || name.len() > 100 || file_name(name) != name {
            return Err(format!(
                "\"{name}\" is no name for a library: use letters, digits, spaces, - and _, no space or dot at the end \
                 and no device name of Windows, such as CON or COM1"
            ));
        }
        let file = root.join(format!("{name}.kicad_sym"));
        // A link could lead a write into somebody else's library.
        for p in [
            &file,
            &file.with_extension("pretty"),
            &file.with_extension("versions"),
        ] {
            if p.is_symlink() {
                return Err(format!(
                    "{} is a link; libraries behind links are not changed",
                    p.display()
                ));
            }
        }
        Ok(Library {
            name: name.into(),
            file,
        })
    }
    /// The same, if it is there.
    pub fn open(root: &Path, name: &str) -> Result<Self, String> {
        let l = Self::at(root, name)?;
        let mut all = Self::all(root);
        // By its own spelling: a file system that ignores case would open it under any.
        let same = |x: &Self| x.name.to_lowercase() == l.name.to_lowercase();
        let hit = all.iter().position(|x| *x == l);
        if let Some(i) = hit.or_else(|| all.iter().position(same)) {
            return Ok(all.swap_remove(i));
        }
        let all: Vec<String> = all.into_iter().map(|l| l.name).collect();
        let all = if all.is_empty() {
            "there are none yet".into()
        } else {
            format!("there are: {}", all.join(", "))
        };
        Err(format!("There is no own library {name}; {all}"))
    }
    pub fn all(root: &Path) -> Vec<Self> {
        let files = folders::children(root).into_iter();
        let files = files.filter(|p| p.extension().is_some_and(|e| e == "kicad_sym"));
        files
            .filter_map(|p| Self::at(root, &stem(&p)).ok())
            .collect()
    }
    pub fn create(root: &Path, name: &str) -> Result<Self, String> {
        let l = Self::at(root, name)?;
        let same = |x: &Self| x.name.to_lowercase() == l.name.to_lowercase();
        if Self::all(root).iter().any(same) || l.folder().exists() {
            return Err(format!("There is already a library {name}"));
        }
        std::fs::create_dir_all(l.folder()).map_err(|e| e.to_string())?;
        l.write(&format!("{HEAD}\n)\n"))?;
        Ok(l)
    }
    pub fn folder(&self) -> PathBuf {
        self.file.with_extension("pretty")
    }
    fn write(&self, text: &str) -> Result<(), String> {
        // Never leave a library behind that cannot be read again.
        cc_kicad::symbol_headers(text)?;
        write_atomically(&self.file, text.as_bytes())
            .map_err(|e| format!("{}: {e}", self.file.display()))
    }
    fn text(&self) -> Result<String, String> {
        std::fs::read_to_string(&self.file).map_err(|e| format!("{}: {e}", self.file.display()))
    }
    pub fn rename(&self, root: &Path, name: &str) -> Result<Self, String> {
        let new = Self::at(root, name)?;
        let paths = |l: &Self| {
            [
                l.folder(),
                l.file.with_extension("versions"),
                l.file.clone(),
            ]
        };
        // Only the case may change on a file system that ignores it.
        if new.name.to_lowercase() != self.name.to_lowercase()
            && let Some(p) = paths(&new).iter().find(|p| p.exists())
        {
            return Err(format!(
                "There is already a library {name}, or something that is left of one: {}",
                p.display()
            ));
        }
        // The footprints are named with their library.
        let old = format!("(property \"Footprint\" {}", q(&format!("{}:", self.name)));
        let with = format!("(property \"Footprint\" {}", q(&format!("{}:", new.name)));
        let text = self
            .text()?
            .replace(old.trim_end_matches('"'), with.trim_end_matches('"'));
        // The new file is written before anything moves, and an error moves everything back.
        let next = Library {
            name: new.name.clone(),
            file: new.file.with_extension("kicad_sym.new"),
        };
        next.write(&text)?;
        let moves = paths(self).into_iter().zip(paths(&new));
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut fault = None;
        for (from, to) in moves.filter(|m| m.0.exists()) {
            match std::fs::rename(&from, &to) {
                Ok(()) => moved.push((from, to)),
                Err(e) => {
                    fault = Some(format!("{}: {e}", from.display()));
                    break;
                }
            }
        }
        if fault.is_none() {
            let done = std::fs::rename(&next.file, &new.file);
            fault = done.err().map(|e| format!("{}: {e}", new.file.display()));
        }
        let Some(mut fault) = fault else {
            return Ok(new);
        };
        let _ = std::fs::remove_file(&next.file);
        for (from, to) in moved.iter().rev() {
            if let Err(e) = std::fs::rename(to, from) {
                fault += &format!("; {} could not be moved back: {e}", to.display());
            }
        }
        Err(format!("The library was not renamed: {fault}"))
    }
    /// The names of its parts.
    pub fn parts(&self) -> Result<Vec<String>, String> {
        let heads = cc_kicad::symbol_headers(&self.text()?)?.0;
        Ok(heads.into_iter().map(|h| h.name).collect())
    }
    pub fn part(&self, name: &str) -> Result<Part, String> {
        if !self.parts()?.iter().any(|n| n == name) {
            return Err(format!("{} has no part {name}", self.name));
        }
        let mut part = read(&self.text()?, name)?;
        // Only its own footprints are known here; the others are found through the index.
        let own = format!("{}:", self.name);
        let named = part.fields.get("footprint").cloned().unwrap_or_default();
        if let Some(f) = named.strip_prefix(&own) {
            let file = self.folder().join(format!("{f}.kicad_mod"));
            let text =
                std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let mut f = cc_kicad::parse_footprint(&text)?;
            f.height = height(&text);
            f.name = named;
            part.footprint = Some(f);
        }
        part.fields
            .insert("library".into(), format!("{}:{name}", self.name));
        Ok(part)
    }
    /// Saves a part under its name with its footprint; one that is there already is kept as an old version.
    /// Returns the new version.
    pub fn save(&self, part: &Part, note: &str) -> Result<String, String> {
        if part.name.contains(char::is_control) {
            return Err("The name of a part cannot have line breaks or tabs".into());
        }
        let text = self.text()?;
        let heads = cc_kicad::symbol_headers(&text)?.0;
        let old = heads.iter().find(|h| h.name == part.name);
        let mut part = part.clone();
        let version = now();
        part.fields.insert(VERSION.into(), version.clone());
        part.fields.remove(NOTE);
        if !note.trim().is_empty() {
            part.fields.insert(NOTE.into(), note.trim().into());
        }
        part.fields.remove("footprint");
        let mut print = None;
        if let Some(f) = &part.footprint {
            // The copy lies in this library, whatever the original was called.
            let name = file_name(f.name.rsplit(':').next().unwrap_or_default());
            let name = Some(name).filter(|n| !n.is_empty());
            let name = name.unwrap_or_else(|| file_name(&part.name));
            // Another footprint of this name that other parts use must stay as it is. Where the file system ignores
            // case, names that differ only in it are one file, so they are one name everywhere.
            let used = |n: &String| {
                let id = format!("{}:{n}", self.name).to_lowercase();
                let other = |h: &cc_kicad::SymbolHeader| {
                    h.name != part.name && h.footprint.to_lowercase() == id
                };
                heads.iter().any(other)
            };
            let files: Vec<String> = (folders::children(&self.folder()).iter())
                .map(|p| stem(p))
                .collect();
            let there = |n: String| {
                let low = n.to_lowercase();
                let hit = files.iter().find(|f| f.to_lowercase() == low);
                hit.cloned().unwrap_or(n)
            };
            let differs = |n: &String| {
                let text = std::fs::read_to_string(self.folder().join(format!("{n}.kicad_mod")));
                footprint(f, n).is_ok_and(|new| text.is_ok_and(|old| old != new))
            };
            let more = (2..).map(|i| format!("{name}_{i}"));
            let mut names = std::iter::once(name.clone()).chain(more).map(there);
            let name = names.find(|n| !(used(n) && differs(n))).unwrap_or_default();
            part.fields
                .insert("footprint".into(), format!("{}:{name}", self.name));
            print = Some((
                self.folder().join(format!("{name}.kicad_mod")),
                footprint(f, &name)?,
            ));
        }
        let mut more = Vec::new();
        if let Some(h) = old {
            more.push(("ki_keywords", h.keywords.clone()));
            more.push(("ki_fp_filters", h.filters.join(" ")));
        }
        more.retain(|m| !m.1.is_empty());
        let new = put(&text, &part.name, Some(&symbol(&part, &more)?))?;
        // What is written must come back the same, or the library would lose something without a word.
        read(&new, &part.name)?;
        if old.is_some() {
            self.keep(&part.name, &version)?;
        }
        if let Some((file, text)) = print {
            // Another part may use this footprint: its present state is worth keeping as well.
            let same = std::fs::read_to_string(&file).is_ok_and(|t| t == text);
            if !same {
                if file.exists() {
                    let kept = self.versions_of(&part.name).join(format!(
                        "{version} {}",
                        file.file_name().unwrap_or_default().to_string_lossy()
                    ));
                    copy(&file, &kept)?;
                }
                write_atomically(&file, text.as_bytes())
                    .map_err(|e| format!("{}: {e}", file.display()))?;
            }
        }
        self.write(&new)?;
        Ok(version)
    }
    fn versions_of(&self, part: &str) -> PathBuf {
        self.file.with_extension("versions").join(file_name(part))
    }
    /// Copies the present state of a part to its old versions.
    fn keep(&self, part: &str, time: &str) -> Result<(), String> {
        let text = self.text()?;
        let all = symbols(&text)?;
        let found = all.iter().find(|s| s.0 == part);
        let block = found
            .and_then(|s| text.get(s.1.clone()))
            .unwrap_or_default();
        if block.is_empty() {
            return Err(format!("{} has no part {part}", self.name));
        }
        let dir = self.versions_of(part);
        // Two changes within a second must not share a file.
        let taken = |t: &String| dir.join(format!("{t}.kicad_sym")).exists();
        let more = (2..).map(|n| format!("{time}-{n}"));
        let time = std::iter::once(time.to_string())
            .chain(more)
            .find(|t| !taken(t));
        let time = time.unwrap_or_default();
        let print = read(&text, part)?.fields.get("footprint").cloned();
        let print =
            print.and_then(|f| Some(f.strip_prefix(&format!("{}:", self.name))?.to_string()));
        if let Some(f) = print {
            let file = self.folder().join(format!("{f}.kicad_mod"));
            if file.is_file() {
                copy(&file, &dir.join(format!("{time}.kicad_mod")))?;
            }
        }
        let path = dir.join(format!("{time}.kicad_sym"));
        write_atomically(&path, format!("{HEAD}\n{block}\n)\n").as_bytes())
            .map_err(|e| format!("{}: {e}", path.display()))
    }
    /// The old versions of a part, the newest first.
    pub fn versions(&self, part: &str) -> Vec<Old> {
        let files = folders::children(&self.versions_of(part)).into_iter().rev();
        let files = files.filter(|p| p.extension().is_some_and(|e| e == "kicad_sym"));
        let old = |file: PathBuf| {
            let x = read(&std::fs::read_to_string(&file).ok()?, part).ok()?;
            let get = |k: &str| x.fields.get(k).cloned().unwrap_or_default();
            Some(Old {
                replaced: stem(&file),
                version: get(VERSION),
                note: get(NOTE),
                file,
            })
        };
        files.filter_map(old).collect()
    }
    /// Makes an old version the present one; the present one becomes an old version.
    pub fn restore(&self, part: &str, version: &str) -> Result<String, String> {
        let all = self.versions(part);
        let hit = |o: &&Old| o.version == version || o.replaced == version;
        let old = all.iter().find(hit).ok_or_else(|| {
            let known: Vec<&str> = all.iter().map(|o| o.version.as_str()).collect();
            format!(
                "{part} has no old version {version}; there are: {}",
                known.join(", ")
            )
        })?;
        let text = std::fs::read_to_string(&old.file).map_err(|e| e.to_string())?;
        let mut x = read(&text, part)?;
        // A power symbol comes back with the name of its net.
        x.name = part.into();
        let print = old.file.with_extension("kicad_mod");
        if print.is_file() {
            let text = std::fs::read_to_string(&print).map_err(|e| e.to_string())?;
            let mut f = cc_kicad::parse_footprint(&text)?;
            f.height = height(&text);
            x.footprint = Some(f);
        }
        self.save(&x, &format!("Version {} again", old.version))
    }
    /// Takes a part out. It stays among the old versions, and its footprint stays for other parts.
    pub fn remove(&self, part: &str) -> Result<(), String> {
        let text = self.text()?;
        let parent = format!("(extends {})", title(part));
        if text.contains(&parent) {
            return Err(format!("Other parts of {} are based on {part}", self.name));
        }
        self.keep(part, &now())?;
        self.write(&put(&text, part, None)?)
    }
}
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let bytes = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    write_atomically(to, &bytes).map_err(|e| format!("{}: {e}", to.display()))
}

// --- Differences ---
/// The part as a library would give it back: what the format does not keep is not a difference.
fn normal(part: &Part) -> Result<Part, String> {
    let mut plain = part.clone();
    // A copy in a project may have got another name.
    plain.name = "X".into();
    let mut out = read(&format!("{HEAD}\n{}\n)", symbol(&plain, &[])?), "X")?;
    if let Some(f) = &part.footprint {
        out.footprint = Some(cc_kicad::parse_footprint(&footprint(f, "X")?)?);
        out.footprint.iter_mut().for_each(|x| x.height = f.height);
    }
    out.prefix.clone_from(&part.prefix);
    let value = part.fields.get("value").unwrap_or(&part.name);
    if part.prefix.starts_with("#PWR") {
        // The value of a power symbol is its net.
        out.fields.insert("value".into(), value.clone());
    } else if *value == part.name {
        out.fields.remove("value");
    }
    for k in [VERSION, NOTE, "library", "footprint"] {
        out.fields.remove(k);
    }
    Ok(out)
}
/// What is different in `new`, for people; empty if the parts are the same.
pub fn differences(old: &Part, new: &Part) -> Result<Vec<String>, String> {
    let (a, b) = (normal(old)?, normal(new)?);
    let mut out = Vec::new();
    if a.prefix != b.prefix {
        out.push(format!("Prefix: {} becomes {}", a.prefix, b.prefix));
    }
    let keys: std::collections::BTreeSet<&String> =
        a.fields.keys().chain(b.fields.keys()).collect();
    for k in keys {
        match (a.fields.get(k), b.fields.get(k)) {
            (x, y) if x == y => {}
            (Some(x), Some(y)) => out.push(format!("Field {k}: \"{x}\" becomes \"{y}\"")),
            (None, Some(y)) => out.push(format!("Field {k} is new: \"{y}\"")),
            (_, None) => out.push(format!("Field {k} is removed")),
        }
    }
    items("Pin", &a.pins, &b.pins, |p| &p.number, &mut out);
    if a.drawings != b.drawings
        || a.units != b.units
        || (a.hide_names, a.hide_numbers) != (b.hide_names, b.hide_numbers)
    {
        out.push("The drawing of the symbol is different".into());
    }
    match (&a.footprint, &b.footprint) {
        (Some(x), Some(y)) => {
            items("Pad", &x.pads, &y.pads, |p| &p.number, &mut out);
            if x.height != y.height {
                out.push(format!(
                    "Height: {} mm becomes {} mm",
                    x.height.to_mm(),
                    y.height.to_mm()
                ));
            }
            if x.drawings != y.drawings || x.models != y.models {
                out.push("The drawing or the 3D body of the footprint is different".into());
            }
        }
        (None, Some(_)) => out.push("The footprint is new".into()),
        (Some(_), None) => out.push("The footprint is removed".into()),
        (None, None) => {}
    }
    if a.spice != b.spice {
        out.push("The simulation model is different".into());
    }
    Ok(out)
}
fn items<T: PartialEq>(
    what: &str,
    a: &[T],
    b: &[T],
    number: fn(&T) -> &String,
    out: &mut Vec<String>,
) {
    let group = |v: &[T]| -> Vec<String> { v.iter().map(|x| number(x).clone()).collect() };
    let (x, y) = (group(a), group(b));
    let mut list = |v: Vec<&String>, end: &str| {
        if !v.is_empty() {
            let all: Vec<&str> = v.iter().map(|s| s.as_str()).take(12).collect();
            let more = if v.len() > 12 { ", ..." } else { "" };
            out.push(format!("{what} {}{more} {end}", all.join(", ")));
        }
    };
    list(x.iter().filter(|n| !y.contains(n)).collect(), "is removed");
    list(y.iter().filter(|n| !x.contains(n)).collect(), "is new");
    let of = |v: &'_ [T], n: &String| v.iter().filter(|x| number(x) == n).count();
    let changed = |n: &&String| {
        let (p, q) = (of(a, n), of(b, n));
        let same = |t: &T| number(t) != *n || b.contains(t);
        q > 0 && (p != q || !a.iter().all(same))
    };
    let mut both: Vec<&String> = x.iter().filter(changed).collect();
    both.dedup();
    list(both, "is different");
}
/// A project part next to the library part it came from.
#[derive(Clone, Debug)]
pub struct Compared {
    pub id: PartId,
    pub name: String,
    pub library: String,
    /// `None`: the library or the part in it is gone.
    pub part: Option<Part>,
    pub differences: Vec<String>,
}
/// The parts of the project that name a library, compared with it.
pub fn compare(p: &Project, index: &Index, cancel: &Cancel) -> Option<Vec<Compared>> {
    let all: Vec<(&PartId, &Part, &String)> = p
        .parts
        .iter()
        .filter_map(|(id, x)| Some((id, x, x.fields.get("library")?)))
        .collect();
    parallel(&all, cancel, |(id, part, library)| {
        // The footprint the project chose from a library stays: another package is a choice, not a difference. One
        // that no library has is a change, unless the library part comes without any.
        let named = part.fields.get("footprint").map(String::as_str);
        // In a library of ours the footprint belongs to the part, so the one the library names now counts.
        let place = |id: &str| id.split_once(':').map(|x| x.0.to_string());
        let named = named.filter(|f| place(f) != place(library) && index.footprint(f).is_ok());
        let found = index.part(library, named).ok();
        let found = found.map(|mut new| {
            if new.footprint.is_none() {
                new.footprint.clone_from(&part.footprint);
                if let Some(f) = part.fields.get("footprint") {
                    new.fields.insert("footprint".into(), f.clone());
                }
            }
            new
        });
        let differences = match &found {
            Some(new) => differences(part, new).unwrap_or_else(|e| vec![e]),
            None => vec![format!("{library} is not in the libraries")],
        };
        Compared {
            id: **id,
            name: part.name.clone(),
            library: (*library).clone(),
            part: found,
            differences,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cancel, Folders, wizard::Wizard};
    fn soic() -> Part {
        let mut p = Part {
            name: "AMP \"1\"/x".into(),
            prefix: "U".into(),
            footprint: Some(Wizard::new(crate::wizard::Family::Soic).build().unwrap()),
            ..Default::default()
        };
        crate::shape::box_symbol(&mut p);
        p.fields
            .insert("description".into(), "Two\nlines (and brackets".into());
        p
    }
    #[test]
    fn builtin_parts_come_back_from_a_library() {
        for p in samples::parts() {
            let text = format!("{HEAD}\n{}\n)", symbol(&p, &[]).unwrap());
            let mut back = read(&text, &p.name).unwrap();
            back.footprint.clone_from(&p.footprint);
            assert_eq!(
                (&back.spice, &back.prefix, back.pins.len()),
                (&p.spice, &p.prefix, p.pins.len()),
                "{}",
                p.name
            );
            assert_eq!(
                differences(&p, &back).unwrap(),
                [] as [String; 0],
                "{}",
                p.name
            );
            for (a, b) in p.pins.iter().zip(&back.pins) {
                assert_eq!(a, b, "{}", p.name);
            }
        }
    }
    #[test]
    fn a_rename_is_whole_or_not_at_all() {
        let dir = crate::tests::folder("rename");
        let l = Library::create(&dir, "Old").unwrap();
        let p = soic();
        l.save(&p, "").unwrap();
        l.save(&p, "").unwrap();
        let whole = |l: &Library| {
            assert!(l.part(&p.name).unwrap().footprint.is_some());
            assert_eq!(l.versions(&p.name).len(), 1);
            assert_eq!(Library::all(&dir), std::slice::from_ref(l));
        };
        // Something is left of an older library.
        std::fs::create_dir_all(dir.join("New.versions/x")).unwrap();
        assert!(l.rename(&dir, "New").unwrap_err().contains("New.versions"));
        whole(&l);
        std::fs::remove_dir_all(dir.join("New.versions")).unwrap();
        let l = l.rename(&dir, "old").unwrap();
        whole(&l);
        let l = l.rename(&dir, "New").unwrap();
        whole(&l);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn names_that_windows_refuses_are_refused_everywhere() {
        let dir = crate::tests::folder("devices");
        for bad in [
            "CON", "nul", "LPT1", "com9", "Aux.x", "Mine.", "Mine ", " Mine",
        ] {
            assert!(Library::create(&dir, bad).is_err(), "{bad:?}");
        }
        for good in ["Con parts", "COM", "COM10", "Nullable", "LPT0"] {
            Library::create(&dir, good).unwrap();
        }
        // Parts may be called so; their files get another name.
        let l = Library::open(&dir, "COM").unwrap();
        for name in ["CON", "x.", "y "] {
            let mut p = soic();
            p.name = name.into();
            p.footprint.as_mut().unwrap().name = name.into();
            l.save(&p, "").unwrap();
            l.save(&p, "").unwrap();
            assert!(l.part(name).unwrap().footprint.is_some());
            assert_eq!(l.versions(name).len(), 1, "{name}");
        }
        assert!(!l.folder().join("CON.kicad_mod").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn boxes_and_areas_come_back_as_they_were() {
        let ring = |r: i64| [(-r, -r), (r, -r), (r, r), (-r, r)].map(|(x, y)| Pt::new(x, y));
        let area = |outer: &[Pt], holes: &[&[Pt]]| Drawing {
            layer: LayerId(0),
            width: Nm(150_000),
            kind: DrawingKind::Poly(Poly {
                outer: outer.to_vec(),
                holes: holes.iter().map(|h| h.to_vec()).collect(),
            }),
        };
        let mm = 1_000_000;
        let arrow = [Pt::mm(0.0, 1.0), Pt::mm(1.0, 0.0), Pt::mm(1.0, 2.0)];
        let mut p = soic();
        p.drawings = vec![
            area(&ring(4 * mm), &[]),
            area(&arrow, &[]),
            area(&ring(3 * mm), &[&ring(mm), &arrow]),
        ];
        let file = |p: &Part| format!("{HEAD}\n{}\n)", symbol(p, &[]).unwrap());
        let back = read(&file(&p), &p.name).unwrap();
        assert_eq!(back.drawings, p.drawings);
        p.footprint = None;
        assert_eq!(differences(&p, &back).unwrap(), [] as [String; 0]);
        // In every unit, and what KiCad's own areas say needs no property.
        p.units = vec![PartUnit::default(), PartUnit::default()];
        p.units[1].drawings = std::mem::take(&mut p.drawings);
        p.arrange_units();
        assert_eq!(read(&file(&p), &p.name).unwrap().units, p.units);
        p.units.clear();
        p.drawings = vec![area(&[&arrow[..], &arrow[..1]].concat(), &[])];
        assert!(!file(&p).contains(AREAS));
        // Moved in KiCad: the file is right, not the property.
        p.drawings = vec![area(&ring(4 * mm), &[])];
        let moved = file(&p).replacen("(xy -4 4)", "(xy -5 4)", 1);
        let back = read(&moved, &p.name).unwrap();
        assert!(
            back.drawings
                .iter()
                .all(|d| matches!(d.kind, DrawingKind::Seg(_)))
        );
        assert_eq!(back.drawings.len(), 4);
    }
    #[test]
    fn a_part_lives_in_an_own_library() {
        let dir = crate::tests::folder("own");
        assert!(
            Library::open(&dir, "Mine")
                .unwrap_err()
                .contains("none yet")
        );
        for bad in ["", "../x", "a/b", ".hidden", "a:b"] {
            assert!(Library::create(&dir, bad).is_err(), "{bad}");
        }
        let l = Library::create(&dir, "Mine").unwrap();
        assert!(Library::create(&dir, "mine").is_err());
        let mut p = soic();
        l.save(&p, "first").unwrap();
        assert_eq!(l.parts().unwrap(), [p.name.clone()]);
        let back = l.part(&p.name).unwrap();
        assert_eq!(differences(&p, &back).unwrap(), [] as [String; 0]);
        assert_eq!(back.footprint.as_ref().unwrap().height, Nm::mm(1.75));
        assert_eq!(back.fields[NOTE], "first");
        // Through the index as every other library.
        let folders = Folders {
            symbols: vec![dir.clone()],
            footprints: vec![dir.clone()],
        };
        let mut x = Index::open(&folders, &dir.join("cache"), &Cancel::default()).unwrap();
        assert_eq!(x.part(&format!("Mine:{}", p.name), None).unwrap(), back);
        // A change keeps what was there.
        p.pins[1].name = "OUT".into();
        p.pins.remove(7);
        p.footprint.as_mut().unwrap().pads[0].size.x = Nm::mm(3.0);
        assert_eq!(
            differences(&back, &p).unwrap(),
            [
                "Pin 8 is removed",
                "Pin 2 is different",
                "The drawing of the symbol is different",
                "Pad 1 is different"
            ]
        );
        l.save(&p, "second").unwrap();
        x.reload(&l.file);
        assert_eq!(
            x.part(&format!("Mine:{}", p.name), None)
                .unwrap()
                .pins
                .len(),
            7
        );
        let old = l.versions(&p.name);
        assert_eq!((old.len(), old[0].note.as_str()), (1, "first"));
        l.restore(&p.name, &old[0].version).unwrap();
        assert_eq!(l.part(&p.name).unwrap().footprint, back.footprint);
        assert!(l.restore(&p.name, "nope").is_err());
        // Another part may bring another footprint of the same name.
        let mut other = soic();
        other.name = "Other".into();
        other
            .footprint
            .iter_mut()
            .for_each(|f| f.height = Nm::mm(9.0));
        l.save(&other, "").unwrap();
        assert_eq!(l.part(&p.name).unwrap().footprint, back.footprint);
        let it = l.part("Other").unwrap();
        assert!(it.fields["footprint"].ends_with("_2"));
        assert_eq!(it.footprint.unwrap().height, Nm::mm(9.0));
        l.remove("Other").unwrap();
        let mut ground = samples::parts().remove(0);
        (ground.name, ground.prefix) = ("Earth".into(), "#PWR".into());
        ground.fields.insert("value".into(), "0".into());
        ground.pins.truncate(1);
        ground.pins[0].kind = PinKind::PowerIn;
        l.save(&ground, "").unwrap();
        l.remove("Earth").unwrap();
        l.restore("Earth", &l.versions("Earth")[0].replaced)
            .unwrap();
        assert!(l.parts().unwrap().contains(&"Earth".into()));
        l.remove("Earth").unwrap();
        // Another name for the library, then without the part.
        let l = l.rename(&dir, "Ours").unwrap();
        assert!(l.part(&p.name).unwrap().footprint.is_some());
        l.remove(&p.name).unwrap();
        assert!(l.parts().unwrap().is_empty() && l.remove(&p.name).is_err());
        assert!(!l.versions(&p.name).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn other_symbols_of_the_file_stay_as_they_are() {
        let text = "(kicad_symbol_lib (version 1)\n (symbol \"A\" (property \"Value\" \")(\")\n  (odd thing))\n (symbol \"B\"))\n";
        let new = put(text, "B", Some("(symbol \"B\" (x))")).unwrap();
        assert_eq!(new, text.replace("(symbol \"B\")", "(symbol \"B\" (x))"));
        let new = put(&new, "C", Some("(symbol \"C\")")).unwrap();
        assert_eq!(
            symbols(&new)
                .unwrap()
                .iter()
                .map(|s| s.0.as_str())
                .collect::<Vec<_>>(),
            ["A", "B", "C"]
        );
        assert_eq!(symbols(&put(&new, "A", None).unwrap()).unwrap().len(), 2);
        assert!(put("(kicad_symbol_lib (symbol \"A\"", "A", None).is_err());
    }
    #[test]
    fn the_time_is_a_date() {
        let t = now();
        assert_eq!((t.len(), &t[8..9]), (15, "T"));
        assert!(
            t.as_str() > "20250101T000000" && t.as_str() < "21000101T000000",
            "{t}"
        );
    }
    #[test]
    fn names_that_differ_only_in_case_share_no_file() {
        let dir = crate::tests::folder("case");
        let l = Library::create(&dir, "Case").unwrap();
        let part = |name: &str, print: &str, height| {
            let mut p = soic();
            p.name = name.into();
            let f = p.footprint.as_mut().unwrap();
            (f.name, f.height) = (print.into(), Nm::mm(height));
            p
        };
        l.save(&part("P1", "Foo", 1.0), "").unwrap();
        l.save(&part("p1", "foo", 2.0), "").unwrap();
        let height = |n: &str| l.part(n).unwrap().footprint.unwrap().height;
        assert_eq!((height("P1"), height("p1")), (Nm::mm(1.0), Nm::mm(2.0)));
        // The own footprint in another spelling is the same file; its history has the one before.
        l.save(&part("P1", "FOO", 3.0), "").unwrap();
        assert_eq!((height("P1"), height("p1")), (Nm::mm(3.0), Nm::mm(2.0)));
        assert_eq!(l.part("P1").unwrap().fields["footprint"], "Case:Foo");
        assert_eq!((l.versions("P1").len(), l.versions("p1").len()), (1, 0));
        let old = l.versions("P1").remove(0).version;
        l.restore("P1", &old).unwrap();
        assert_eq!((height("P1"), height("p1")), (Nm::mm(1.0), Nm::mm(2.0)));
        assert_eq!(Library::open(&dir, "case").unwrap(), l);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn every_name_can_be_read_by_kicad() {
        let dir = crate::tests::folder("names");
        let l = Library::create(&dir, "Names").unwrap();
        let names = [
            "ok",
            "a/b",
            "../../evil",
            "x\"y",
            "p%q",
            "\u{fc} \u{df}",
            "a{slash}b",
            "{brace}",
            "trail.",
            "$(x)",
            "a\\b",
            "~",
            "_1_1",
            "q_1_1",
            "a b",
            "a<b",
            "a>b",
            "a|b",
            "x{y}",
            "a:b",
            "a'b",
            "a*?b",
        ];
        for n in names {
            let mut p = soic();
            p.name = n.into();
            l.save(&p, "").unwrap();
            let back = l.part(n).unwrap();
            assert_eq!(back.name, n);
            assert_eq!(differences(&p, &back).unwrap(), [] as [String; 0], "{n}");
            // Again, which has to replace it.
            l.save(&p, "").unwrap();
            assert_eq!(l.versions(n).len(), 1, "{n}");
        }
        assert_eq!(l.parts().unwrap(), names);
        let mut bad = soic();
        bad.name = "a\nb".into();
        assert!(l.save(&bad, "").is_err());
        let folders = Folders {
            symbols: vec![dir.clone()],
            footprints: vec![dir.clone()],
        };
        let x = Index::open(&folders, &dir.join("cache"), &Cancel::default()).unwrap();
        for n in names {
            assert_eq!(x.part(&format!("Names:{n}"), None).unwrap().name, n);
        }
        // As older projects have it.
        assert_eq!(x.part("Names:a{lt}b", None).unwrap().name, "a<b");
        let kicad = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli";
        if Path::new(kicad).exists() {
            let out = std::process::Command::new(kicad)
                .args(["sym", "export", "svg", "-o"])
                .args([&dir.join("svg"), &l.file])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let plotted = String::from_utf8_lossy(&out.stdout)
                .matches("Plotting symbol")
                .count();
            assert_eq!(plotted, names.len());
        }
        for n in names {
            l.remove(n).unwrap();
        }
        assert!(l.parts().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Installed symbols survive a copy into our library: a sample, skipped without KiCad.
    #[test]
    fn installed_parts_survive_a_copy() {
        let dir = crate::tests::folder("copies");
        let x = Index::open(&Folders::detect(), &dir.join("cache"), &Cancel::default()).unwrap();
        let l = Library::create(&dir, "Copies").unwrap();
        for e in x.entries.iter().step_by(311) {
            let name = e.id.split_once(':').unwrap().1;
            let Ok(p) = x.part(&e.id, None) else { continue };
            let p = Part {
                name: name.into(),
                ..p
            };
            if l.parts().unwrap().contains(&p.name) {
                continue;
            }
            l.save(&p, "").unwrap_or_else(|m| panic!("{}: {m}", e.id));
            let back = l.part(name).unwrap();
            assert_eq!(
                differences(&p, &back).unwrap(),
                [] as [String; 0],
                "{}",
                e.id
            );
            assert_eq!(
                (back.pins.len(), &back.spice),
                (p.pins.len(), &p.spice),
                "{}",
                e.id
            );
        }
        println!("{} parts copied", l.parts().unwrap().len());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
