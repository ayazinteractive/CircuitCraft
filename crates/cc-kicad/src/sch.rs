//! Schematics (`.kicad_sch`), mapped so that `cc_net::extract` finds the nets KiCad finds.
use crate::import::{Host, Log, clean, expand};
use crate::sexp::{self, S};
use crate::symbol::{bodies, own_fields, properties, unit_letter, units, usable};
use crate::{angle, bounds, graphic, hidden, lines, map_pts, text};
use cc_geom::{place, strictly_inside};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 1000;
/// A sheet file used several times becomes several sheets; files that use each other twice would double each time.
const MAX_PAGES: usize = 2000;
const GRID: i64 = 1_270_000;
const PEN: Nm = Nm(152_400);
/// Half the length of the detour around a point a wire passes without touching it.
const HOP: i64 = 300_000;

struct Child {
    name: String,
    file: Option<usize>,
}
pub(crate) struct File {
    path: PathBuf,
    text: String,
    /// By the uuid of the sheet symbol.
    children: HashMap<String, Child>,
}
fn uuid<'a>(s: &'a S) -> &'a str {
    s.get("uuid").or(s.get("tstamp")).map_or("", |u| u.arg(1))
}
fn property<'a>(s: &'a S, names: &[&str]) -> &'a str {
    let mut all = s.all("property");
    all.find(|p| names.contains(&p.arg(1)))
        .map_or("", |p| p.arg(2))
}
/// The root file and every sheet file below it.
pub(crate) fn load(root: &Path, host: &Host, log: &mut Log) -> Result<Vec<File>, String> {
    let text = (host.read)(root)?.ok_or_else(|| format!("{} does not exist", root.display()))?;
    let home = root.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut files = vec![File {
        path: root.to_path_buf(),
        text,
        children: HashMap::new(),
    }];
    let mut known: HashMap<PathBuf, Option<usize>> = HashMap::from([(root.to_path_buf(), Some(0))]);
    let mut i = 0;
    while i < files.len() {
        let mut found: Vec<(String, String, String)> = Vec::new();
        match schematic(&files[i].text) {
            Ok(s) => found.extend(s.all("sheet").map(|c| {
                let name = property(c, &["Sheetname", "Sheet name"]);
                let file = property(c, &["Sheetfile", "Sheet file"]);
                (uuid(c).into(), clean(name), file.into())
            })),
            Err(e) if i == 0 => return Err(format!("{}: {e}", root.display())),
            Err(e) => {
                log.note(
                    "sheet file cannot be read",
                    &format!("{}: {e}", files[i].path.display()),
                );
                files[i].text = "(kicad_sch)".into();
            }
        }
        let dir = files[i].path.parent().unwrap_or(&home).to_path_buf();
        for (id, name, file) in found {
            let mut at = None;
            for path in [dir.join(&file), home.join(&file)] {
                if let Some(k) = known.get(&path) {
                    at = *k;
                } else if files.len() < MAX_FILES {
                    match (host.read)(&path) {
                        Ok(Some(text)) => {
                            at = Some(files.len());
                            known.insert(path.clone(), at);
                            files.push(File {
                                path,
                                text,
                                children: HashMap::new(),
                            });
                        }
                        Ok(None) => {}
                        Err(e) => log.note("sheet file cannot be read", &e),
                    }
                }
                if at.is_some() {
                    break;
                }
            }
            if at.is_none() {
                log.note("sheet file is missing, the sheet stays empty", &file);
            }
            files[i].children.insert(id, Child { name, file: at });
        }
        i += 1;
    }
    Ok(files)
}
fn schematic(text: &str) -> Result<S<'_>, String> {
    let s = sexp::parse(text)?;
    if s.head() != "kicad_sch" {
        return Err("not a KiCad 6 or later schematic".into());
    }
    Ok(s)
}

/// One use of a sheet file.
struct Page {
    file: Option<usize>,
    /// "/<sheet uuid>/<sheet uuid>", empty for the root.
    chain: String,
    /// The files it is inside of, its own included.
    line: Vec<usize>,
    id: SheetId,
    name: String,
    children: HashMap<String, usize>,
}
fn pages(files: &[File], log: &mut Log) -> Vec<Page> {
    let mut out = vec![Page {
        file: Some(0),
        chain: String::new(),
        line: vec![0],
        id: SheetId::new(),
        name: "Main".into(),
        children: HashMap::new(),
    }];
    let mut i = 0;
    while i < out.len() {
        let mut children: Vec<_> = out[i]
            .file
            .and_then(|f| files.get(f))
            .map_or(vec![], |f| f.children.iter().collect());
        children.sort_by_key(|c| c.0);
        for (id, c) in children {
            if out.len() >= MAX_PAGES {
                log.note("too many sheets, left out", &c.name);
                continue;
            }
            if c.file.is_some_and(|f| out[i].line.contains(&f)) {
                log.note("sheet contains itself, left out", &c.name);
                continue;
            }
            let index = out.len();
            out[i].children.insert(id.clone(), index);
            out.push(Page {
                file: c.file,
                chain: format!("{}/{id}", out[i].chain),
                line: out[i].line.iter().copied().chain(c.file).collect(),
                id: SheetId::new(),
                name: c.name.clone(),
                children: HashMap::new(),
            });
        }
        i += 1;
    }
    out
}

/// A footprint that is already on the board.
pub(crate) struct OnBoard<'a> {
    pub by_path: HashMap<&'a str, &'a Footprint>,
    pub by_name: HashMap<&'a str, &'a Footprint>,
}
pub(crate) struct Read {
    pub project: Project,
    /// Symbols by "/<sheet uuid>/<symbol uuid>"; every unit of a part leads to the same one.
    pub symbols: HashMap<String, SymbolId>,
    /// Net class marks: sheet, position, class.
    pub flags: Vec<(SheetId, Pt, String)>,
}

/// One unit as it stands on a sheet.
struct Unit<'a> {
    page: usize,
    item: &'a S<'a>,
    lib: &'a S<'a>,
    id: String,
    name: String,
    unit: u32,
    view: u32,
    designator: String,
    at: Pt,
    rot: Angle,
    mirror: bool,
    props: BTreeMap<&'a str, &'a str>,
}
/// A unit on another sheet than the rest of its part.
struct Away {
    page: usize,
    stand_in: SymbolId,
    home: (usize, SymbolId),
    letter: String,
}

/// A sheet while it is wired up.
#[derive(Default)]
struct Wiring {
    sheet: Sheet,
    segs: Vec<(Pt, Pt)>,
    names: Vec<Option<String>>,
    /// Points of each wire that it passes without a connection.
    hops: BTreeMap<usize, BTreeSet<Pt>>,
    /// Everything that connects by position.
    spots: HashSet<Pt>,
    pins: HashSet<Pt>,
    globals: BTreeSet<String>,
    grounded: bool,
}
impl Wiring {
    fn touching(&self, q: Pt) -> Vec<usize> {
        let on = |(i, (a, b)): (usize, &(Pt, Pt))| {
            let hop = || self.hops.get(&i).is_some_and(|h| h.contains(&q));
            (q == *a || q == *b || (strictly_inside(q, *a, *b) && !hop())).then_some(i)
        };
        self.segs.iter().enumerate().filter_map(on).collect()
    }
    fn wire(&mut self, a: Pt, b: Pt, name: Option<String>) {
        self.segs.push((a, b));
        self.names.push(name);
        self.spots.extend([a, b]);
    }
    fn free(&self, q: Pt, end: Pt) -> bool {
        !self.spots.contains(&end)
            && self.touching(end).is_empty()
            && !self.spots.iter().any(|s| strictly_inside(*s, q, end))
    }
    /// A short wire that carries a name, on whatever is at `q`.
    fn stub(&mut self, q: Pt, name: &str, first: Pt) {
        let around = [(1, 0), (0, -1), (-1, 0), (0, 1)].map(|(x, y)| Pt::new(x, y));
        let steps = [GRID, GRID / 2, GRID / 10];
        let mut ends = steps
            .iter()
            .flat_map(|l| [first].into_iter().chain(around).map(move |d| (d, l)))
            .map(|(d, l)| q + Pt::new(d.x.0 * l, d.y.0 * l));
        let end = ends.find(|e| self.free(q, *e)).unwrap_or(q);
        self.wire(q, end, Some(name.into()));
    }
    fn label(&mut self, q: Pt, name: &str) {
        let on = self.join(q);
        let fits = |i: &&usize| self.names[**i].as_deref().is_none_or(|n| n == name);
        match on.iter().find(fits) {
            Some(i) => self.names[*i] = Some(name.into()),
            None => self.stub(q, name, Pt::new(0, -1)),
        }
    }
    /// A label on a crossing joins both wires.
    fn join(&mut self, q: Pt) -> Vec<usize> {
        let on = self.touching(q);
        let ends = |i: &usize| self.segs[*i].0 == q || self.segs[*i].1 == q;
        if on.len() > 1 && !on.iter().any(ends) && !self.sheet.junctions.contains(&q) {
            self.sheet.junctions.push(q);
        }
        on
    }
    /// KiCad joins an end or a pin to the middle of a wire only at a junction or a label; the model always does.
    fn pass(&mut self, labels: &HashSet<Pt>, log: &mut Log) {
        let junctions: HashSet<Pt> = self.sheet.junctions.iter().copied().collect();
        for (i, (a, b)) in self.segs.iter().enumerate() {
            for p in &self.spots {
                if !strictly_inside(*p, *a, *b)
                    || junctions.contains(p)
                    || (labels.contains(p) && !self.pins.contains(p))
                {
                    continue;
                }
                let over = |(c, d): &(Pt, Pt)| {
                    (c == p || d == p)
                        && cc_geom::cross(*a, *b, *c) == 0
                        && cc_geom::cross(*a, *b, *d) == 0
                };
                if self.segs.iter().any(over) {
                    let at = format!("{}, {} mm", p.x.to_mm(), p.y.to_mm());
                    log.note("wires that lie on each other are connected now", &at);
                } else if a.x == b.x || a.y == b.y {
                    self.hops.entry(i).or_default().insert(*p);
                } else {
                    let at = format!("{}, {} mm", p.x.to_mm(), p.y.to_mm());
                    log.note(
                        "touches a slanted wire without a junction and is now connected",
                        &at,
                    );
                }
            }
        }
    }
    /// The wire with its detours.
    fn path(&self, i: usize) -> Vec<Pt> {
        let (a, b) = self.segs[i];
        let Some(hops) = self.hops.get(&i) else {
            return vec![a, b];
        };
        let sign = |v: Nm| v.0.signum();
        let along = Pt::new(sign(b.x - a.x), sign(b.y - a.y));
        let mut hops: Vec<Pt> = hops.iter().copied().collect();
        if (b.x, b.y) < (a.x, a.y) {
            hops.reverse();
        }
        let times = |d: Pt, k: i64| Pt::new(d.x.0 * k, d.y.0 * k);
        let mut out = vec![a];
        for p in hops {
            let room = cc_geom::dist(a, p).min(cc_geom::dist(p, b)) as i64 / 2;
            let k = HOP.min(room);
            let mut side = Pt::new(along.y.0, -along.x.0);
            // Away from the wire that ends here.
            let blocked = |s: Pt| {
                self.segs.iter().any(|(c, d)| {
                    let other = if *c == p {
                        *d
                    } else if *d == p {
                        *c
                    } else {
                        return false;
                    };
                    sign(other.x - p.x) == s.x.0 && sign(other.y - p.y) == s.y.0
                })
            };
            if blocked(side) {
                side = times(side, -1);
            }
            let (from, to) = (p + times(along, -k), p + times(along, k));
            out.extend([from, from + times(side, k), to + times(side, k), to]);
        }
        out.push(b);
        out
    }
    fn finish(mut self) -> Sheet {
        for i in 0..self.segs.len() {
            let path = self.path(i);
            let net_name = self.names[i].take();
            let wire = Wire {
                path,
                from: None,
                to: None,
                net_name,
            };
            self.sheet.wires.insert(WireId::new(), wire);
        }
        self.sheet
    }
}

/// Members, position, and whether the whole project knows them.
type BusLabel = (Vec<(String, String)>, Pt, bool);
/// Members of a bus name as (key, name): the same key on both sides of a sheet pin is the same wire. `None`: no bus.
fn members(name: &str, aliases: &HashMap<String, Vec<String>>) -> Option<Vec<(String, String)>> {
    if let Some((head, tail)) = name.strip_suffix(']').and_then(|n| n.rsplit_once('['))
        && let Some((a, b)) = tail.split_once("..")
    {
        let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        let (a, b) = (a.min(b), a.max(b));
        // More wires than any bus has: a typing error or an attack.
        return (b - a < 1024).then(|| {
            let one = |n| (format!("{}", n - a), format!("{head}{n}"));
            (a..=b).map(one).collect()
        });
    }
    let (head, list) = name.strip_suffix('}')?.split_once('{')?;
    // "~{RESET}" is a bar over the name, "_{x}" and "^{x}" move it down and up.
    if head.ends_with(['~', '_', '^', '$']) || list.contains(['{', '}']) {
        return None;
    }
    let mut out = Vec::new();
    for word in list.split_whitespace() {
        let own = [word.to_string()];
        let words = aliases.get(word).map_or(&own[..], Vec::as_slice);
        for w in words {
            let one = |n: String| match head {
                "" => (n.clone(), n),
                h => (n.clone(), format!("{h}.{n}")),
            };
            match members(w, &HashMap::new()) {
                Some(m) => out.extend(m.into_iter().map(|m| one(m.1))),
                None => out.push(one(w.clone())),
            }
        }
    }
    Some(out)
}

struct Reader<'a, 'h> {
    host: &'a Host<'h>,
    vars: &'a BTreeMap<String, String>,
    board: &'a OnBoard<'a>,
    parts: BTreeMap<PartId, Part>,
    /// The parts under the names they had in KiCad.
    originals: Vec<(Part, PartId)>,
    part_names: HashSet<String>,
    footprints: HashMap<String, Option<Footprint>>,
    ports: usize,
}
impl Reader<'_, '_> {
    fn part(&mut self, part: Part) -> PartId {
        if let Some((_, id)) = self.originals.iter().find(|(p, _)| *p == part) {
            return *id;
        }
        let id = PartId::new();
        self.originals.push((part.clone(), id));
        let mut named = part;
        // The name of a power symbol is its net.
        if named.prefix != "#PWR" {
            let base = named.name.clone();
            let mut n = 1;
            while !self.part_names.insert(named.name.to_lowercase()) {
                n += 1;
                named.name = format!("{base}_{n}");
            }
        }
        self.parts.insert(id, named);
        id
    }
    /// A symbol that gives whatever is at its position a name the whole project knows.
    fn port(&mut self, w: &mut Wiring, name: &str, at: Pt, (rot, mirror): (Angle, bool)) {
        let ground = is_ground(name);
        let p = |x, y| Pt::new(x * GRID / 2, y * GRID / 2);
        let flag = [p(0, 0), p(1, -1), p(4, -1), p(4, 1), p(1, 1), p(0, 0)];
        let part = self.part(Part {
            name: name.into(),
            prefix: "#PWR".into(),
            pins: vec![Pin {
                number: "1".into(),
                name: name.into(),
                at: Pt::default(),
                dir: Angle(180_000),
                kind: PinKind::PowerIn,
            }],
            drawings: drawn(lines(&flag), PEN),
            spice: ground.then(|| SpiceModel {
                element: '#',
                nodes: vec!["0".into()],
                card: None,
            }),
            ..Part::default()
        });
        self.ports += 1;
        let symbol = Symbol {
            part,
            designator: format!("#GLB{}", self.ports),
            at,
            rot,
            mirror,
            fields: BTreeMap::new(),
            spice_override: None,
        };
        w.sheet.symbols.insert(SymbolId::new(), symbol);
        w.spots.insert(at);
        w.globals.insert(name.into());
        w.grounded |= ground;
    }
    /// The one on the board if it is the one the symbol asks for, otherwise the one from the library.
    fn footprint(
        &mut self,
        path: &str,
        designator: &str,
        name: &str,
        log: &mut Log,
    ) -> Option<Footprint> {
        let board = self.board;
        let placed = board.by_path.get(path).or(board.by_name.get(designator));
        if let Some(f) = placed
            && (name.is_empty() || f.name == name)
        {
            return Some((*f).clone());
        }
        if name.is_empty() {
            return None;
        }
        let host = self.host;
        let load = || (host.footprint)(name);
        let found = self
            .footprints
            .entry(name.into())
            .or_insert_with(load)
            .clone();
        if found.is_none() {
            log.note(
                "footprint is not in the installed libraries",
                &format!("{designator} {name}"),
            );
        }
        found.or(placed.map(|f| (*f).clone()))
    }
    /// The part of one unit without its footprint, and the hidden supply pins that name a net.
    fn unit(&self, u: &Unit) -> Result<(Part, Vec<(Pt, String)>), String> {
        let mut props = properties(&[u.lib]);
        props.extend(u.props.iter().filter(|p| p.0.starts_with("Sim.")));
        let get = |k: &str| props.get(k).copied().unwrap_or_default();
        let mut parts = units(u.lib, u.view, true)?;
        let mut own = parts.remove(&0).unwrap_or_default();
        let unit = parts.remove(&u.unit).unwrap_or_default();
        own.pins.extend(unit.pins);
        own.drawings.extend(unit.drawings);
        for pin in u.item.all("pin") {
            let Some(name) = pin.get("alternate").map(|a| a.arg(1)) else {
                continue;
            };
            for p in own.pins.iter_mut().filter(|p| p.number == pin.arg(1)) {
                p.name = name.into();
            }
        }
        let mut part = Part {
            name: u.name.rsplit(':').next().unwrap_or_default().into(),
            prefix: get("Reference").into(),
            pins: own.pins,
            drawings: own.drawings,
            fields: own_fields(&props, false),
            ..Part::default()
        };
        part.fields.insert("library".into(), u.name.clone());
        part.fields.remove("footprint");
        let value = clean(&expand(
            u.props.get("Value").copied().unwrap_or(""),
            self.vars,
        ));
        let power = u.lib.get("power");
        let local = power.is_some_and(|p| p.arg(1) == "local");
        if power.is_some() {
            part.fields.insert("value".into(), value.clone());
        }
        if !local {
            usable(&mut part, power.is_some(), &get);
        }
        let supply = part.pins.iter().all(|p| p.kind == PinKind::PowerIn);
        if part.prefix == "#PWR" && part.pins.len() == 1 && (local || power.is_none() || !supply) {
            // Not a name for the whole project, which this prefix means.
            part.prefix = "#FLG".into();
        }
        let mut names = Vec::new();
        if power.is_some() {
            if !local && part.pins.len() > 1 {
                let pins = part.pins.iter().filter(|p| p.kind == PinKind::PowerIn);
                names.extend(pins.map(|p| (p.at, value.clone())));
            }
        } else {
            for (unit, body) in bodies(u.lib, u.view) {
                let all = body.all("pin").filter(|_| unit == 0 || unit == u.unit);
                for pin in all.filter(|p| p.arg(1) == "power_in" && hidden(p)) {
                    let at = pin.pt_of("at")?;
                    let name = clean(pin.get("name").map_or("", |n| n.arg(1)));
                    if !matches!(name.as_str(), "" | "~") {
                        names.push((Pt::new(at.x.0, -at.y.0), name));
                    }
                }
            }
            names.sort();
            names.dedup();
        }
        Ok((part, names))
    }
}
fn is_ground(name: &str) -> bool {
    matches!(name, "GND" | "0")
}
fn drawn(kinds: Vec<DrawingKind>, width: Nm) -> Vec<Drawing> {
    let layer = LayerId::default();
    let one = |kind| Drawing { layer, width, kind };
    kinds.into_iter().map(one).collect()
}
/// Turns a unit's body the way it stands on the sheet.
fn turn(part: &mut Part, at: Pt, rot: Angle, mirror: bool) {
    let full = |a: i32| Angle(a.rem_euclid(360_000));
    for d in &mut part.drawings {
        map_pts(&mut d.kind, |p| place(p, at, rot, mirror));
        if let DrawingKind::Text { rot: r, .. } = &mut d.kind {
            *r = full(if mirror { rot.0 - r.0 } else { rot.0 + r.0 });
        }
    }
    for p in &mut part.pins {
        p.at = place(p.at, at, rot, mirror);
        p.dir = full(rot.0 + if mirror { 180_000 - p.dir.0 } else { p.dir.0 });
    }
}
/// The corners of everything a part draws, its pins included.
fn extent(part: &Part) -> (Pt, Pt) {
    let drawn = part.drawings.iter().filter_map(|d| bounds(&d.kind));
    drawn
        .chain(part.pins.iter().map(|p| (p.at, p.at)))
        .reduce(|(a, b), (c, d)| {
            (
                Pt::new(a.x.0.min(c.x.0), a.y.0.min(c.y.0)),
                Pt::new(b.x.0.max(d.x.0), b.y.0.max(d.y.0)),
            )
        })
        .unwrap_or_default()
}
/// The unit's name over its upper left corner, as in "A".
fn title(part: &mut Part, name: String) {
    let kind = DrawingKind::Text {
        at: extent(part).0 - Pt::new(0, GRID / 2),
        text: name,
        height: Nm(GRID),
        rot: Angle(0),
    };
    part.drawings.extend(drawn(vec![kind], PEN));
}
/// KiCad turns first and then mirrors; the model does it the other way round.
fn orientation(s: &S) -> Result<(Pt, Angle, bool), String> {
    let at = s.need("at")?;
    let rot = angle(at)?.0;
    let (rot, mirror) = match s.get("mirror").map(|m| m.arg(1)) {
        Some("x") => (180_000 - rot, true),
        Some("y") => (-rot, true),
        _ => (rot, false),
    };
    Ok((at.pt()?, Angle(rot.rem_euclid(360_000)), mirror))
}
/// Designator, unit, value and footprint of a symbol in one use of its sheet.
type Instance<'a> = (&'a str, Option<u32>, &'a str, &'a str);
fn instance<'a>(
    root: &str,
    chain: &str,
    item: &'a S,
    old: &HashMap<&str, &'a S<'a>>,
) -> Option<Instance<'a>> {
    let word = |s: &'a S, k: &str| s.get(k).map_or("", |v| v.arg(1));
    let read = |s: &'a S| {
        let unit = word(s, "unit").parse().ok();
        (
            word(s, "reference"),
            unit,
            word(s, "value"),
            word(s, "footprint"),
        )
    };
    if let Some(s) = old.get(format!("{chain}/{}", uuid(item)).as_str()) {
        return Some(read(s));
    }
    let all = || {
        let projects = item.get("instances").map_or(&[][..], S::items).iter();
        projects
            .flat_map(|p| p.items())
            .filter(|p| p.head() == "path")
    };
    let exact = format!("/{root}{chain}");
    // A copied project may keep the root id of its original.
    let tail = |p: &'a str| {
        p.get(1..)
            .and_then(|p| p.find('/').map(|i| p.split_at(i).1))
    };
    all()
        .find(|p| p.arg(1) == exact)
        .or_else(|| all().find(|p| tail(p.arg(1)).unwrap_or("") == chain))
        .map(read)
}

const KNOWN: &[&str] = &[
    "at",
    "lib_id",
    "lib_name",
    "mirror",
    "unit",
    "convert",
    "body_style",
    "uuid",
    "property",
    "pin",
    "instances",
    "dnp",
    "in_bom",
    "on_board",
    "in_pos_files",
    "exclude_from_sim",
    "fields_autoplaced",
    "default_instance",
    "embedded_fonts",
    "locked",
];

pub(crate) fn read(
    files: &[File],
    host: &Host,
    vars: &BTreeMap<String, String>,
    board: &OnBoard,
    log: &mut Log,
) -> Result<Read, String> {
    let pages = pages(files, log);
    let roots: Vec<S> = files
        .iter()
        .map(|f| schematic(&f.text))
        .collect::<Result<_, _>>()?;
    let blank = S::List(vec![]);
    let root = |p: &Page| p.file.and_then(|f| roots.get(f)).unwrap_or(&blank);
    let top = roots.first().unwrap_or(&blank);
    let old: HashMap<&str, &S> = top
        .get("symbol_instances")
        .map_or(&[][..], S::items)
        .iter()
        .map(|p| (p.arg(1), p))
        .collect();
    let mut aliases: HashMap<String, Vec<String>> = HashMap::new();
    for a in roots.iter().flat_map(|r| r.all("bus_alias")) {
        let list = a.get("members").map_or(&[][..], S::items).iter().skip(1);
        aliases.insert(clean(a.arg(1)), list.map(|m| clean(m.text())).collect());
    }
    let mut r = Reader {
        host,
        vars,
        board,
        parts: BTreeMap::new(),
        originals: Vec::new(),
        part_names: HashSet::new(),
        footprints: HashMap::new(),
        ports: 0,
    };
    let mut wiring: Vec<Wiring> = pages.iter().map(|_| Wiring::default()).collect();

    // Symbols: units with one designator are one part.
    let empty = S::List(vec![]);
    let mut found: Vec<Unit> = Vec::new();
    for (n, page) in pages.iter().enumerate() {
        let library = root(page).get("lib_symbols");
        let library: HashMap<&str, &S> = library
            .iter()
            .flat_map(|l| l.all("symbol"))
            .map(|s| (s.arg(1), s))
            .collect();
        for item in root(page).all("symbol") {
            let word = |k: &str| item.get(k).map_or("", |v| v.arg(1));
            let mut props = properties(&[item]);
            let mut designator = props.get("Reference").copied().unwrap_or("?");
            let mut unit = word("unit").parse().unwrap_or(1);
            if let Some((name, u, value, footprint)) = instance(uuid(top), &page.chain, item, &old)
            {
                designator = if name.is_empty() { designator } else { name };
                unit = u.unwrap_or(unit);
                for (k, v) in [("Value", value), ("Footprint", footprint)] {
                    if !matches!(v, "" | "~") {
                        props.insert(k, v);
                    }
                }
            }
            let name = Some(word("lib_name")).filter(|n| !n.is_empty());
            let lib = library.get(name.unwrap_or(word("lib_id"))).copied();
            if lib.is_none_or(|l| l.get("extends").is_some()) {
                log.note("symbol has no drawing and pins in the file", designator);
            }
            let (at, rot, mirror) = match orientation(item) {
                Ok(o) => o,
                Err(e) => {
                    log.note(&format!("symbol left out: {e}"), designator);
                    continue;
                }
            };
            for (key, normal) in [
                ("in_bom", "yes"),
                ("on_board", "yes"),
                ("in_pos_files", "yes"),
                ("exclude_from_sim", "no"),
            ] {
                let power = lib.is_some_and(|l| l.get("power").is_some());
                if !power && !matches!(word(key), v if v.is_empty() || v == normal) {
                    log.note(
                        &format!("setting ({key} {}) is not kept", word(key)),
                        designator,
                    );
                }
            }
            log.rest("symbol", item, KNOWN, designator);
            let view = item.get("convert").or(item.get("body_style"));
            found.push(Unit {
                page: n,
                item,
                lib: lib.unwrap_or(&empty),
                id: format!("{}/{}", page.chain, uuid(item)),
                name: clean(word("lib_id")),
                unit,
                view: view.and_then(|v| v.arg(1).parse().ok()).unwrap_or(1),
                designator: designator.into(),
                at,
                rot,
                mirror,
                props,
            });
        }
    }
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, u) in found.iter().enumerate() {
        let real = !u.designator.starts_with('#') && !u.designator.ends_with('?');
        let key = if real {
            u.designator.clone()
        } else {
            format!("#{i}")
        };
        groups.entry(key).or_default().push(i);
    }
    let mut symbols: HashMap<String, SymbolId> = HashMap::new();
    let mut away: Vec<Away> = Vec::new();
    let mut lists: Vec<Vec<usize>> = Vec::new();
    for list in groups.into_values() {
        let numbers: HashSet<u32> = list.iter().map(|i| found[*i].unit).collect();
        let same = list.iter().all(|i| found[*i].name == found[list[0]].name);
        if numbers.len() == list.len() && same {
            lists.push(list);
        } else {
            log.note(
                "designator is used more than once",
                &found[list[0]].designator,
            );
            lists.extend(list.into_iter().map(|i| vec![i]));
        }
    }
    // In file order, so that the net names do not depend on the designators.
    lists.sort();
    for list in lists {
        let first = &found[list[0]];
        let count = |page| list.iter().filter(|i| found[**i].page == page).count();
        let most = list.iter().map(|i| count(found[*i].page)).max();
        let home = list
            .iter()
            .find(|i| Some(count(found[**i].page)) == most)
            .map_or(first, |i| &found[*i]);
        let mut whole: Option<Part> = None;
        let id = SymbolId::new();
        let mut stand_ins = Vec::new();
        {
            let mut all: Vec<u32> = bodies(first.lib, first.view)
                .filter(|(n, b)| *n > 0 && b.get("pin").is_some())
                .map(|b| b.0)
                .collect();
            all.sort_unstable();
            all.dedup();
            if all.len() > list.len() {
                let what =
                    "not every unit is placed; the part has only the pins of the placed ones";
                log.note(what, &first.designator);
            }
        }
        for i in &list {
            let u = &found[*i];
            let (mut part, names) = match r.unit(u) {
                Ok(p) => p,
                Err(e) => {
                    log.note(
                        &format!("symbol drawn without its body: {e}"),
                        &u.designator,
                    );
                    let fields = BTreeMap::from([("library".into(), u.name.clone())]);
                    let name = u.name.clone();
                    (
                        Part {
                            name,
                            fields,
                            ..Part::default()
                        },
                        vec![],
                    )
                }
            };
            symbols.insert(u.id.clone(), id);
            let w = &mut wiring[u.page];
            for (at, name) in names {
                let at = place(at, u.at, u.rot, u.mirror);
                r.port(w, &name, at, (Angle(0), false));
            }
            let spots = part.pins.iter().map(|p| place(p.at, u.at, u.rot, u.mirror));
            let spots: Vec<Pt> = spots.collect();
            w.spots.extend(&spots);
            w.pins.extend(&spots);
            if part.prefix == "#PWR" && part.pins.len() == 1 {
                w.globals.insert(part.name.clone());
                w.grounded |= part.spice.is_some();
            }
            if let (Some(p), Some(at), Some(v)) =
                (u.lib.get("power"), spots.first(), part.fields.get("value"))
                && p.arg(1) == "local"
            {
                let v = v.clone();
                w.stub(*at, &v, Pt::new(0, -1));
            }
            if list.len() == 1 {
                whole = Some(part);
                continue;
            }
            let letter = unit_letter(u.unit.saturating_sub(1).min(700) as usize);
            title(&mut part, letter.clone());
            turn(&mut part, u.at, u.rot, u.mirror);
            if u.page == home.page {
                let base = Pt::default() - home.at;
                turn(&mut part, base, Angle(0), false);
                match &mut whole {
                    Some(all) => {
                        all.pins.extend(part.pins);
                        all.drawings.extend(part.drawings);
                    }
                    None => whole = Some(part),
                }
            } else {
                // Its nets are not known yet; until then it is a part of its own.
                let part = r.part(part);
                let stand_in = SymbolId::new();
                let symbol = Symbol {
                    part,
                    designator: u.designator.clone(),
                    at: Pt::default(),
                    rot: Angle(0),
                    mirror: false,
                    fields: BTreeMap::new(),
                    spice_override: None,
                };
                w.sheet.symbols.insert(stand_in, symbol);
                stand_ins.push((u.page, stand_in, letter));
            }
        }
        for (page, stand_in, letter) in stand_ins {
            away.push(Away {
                page,
                stand_in,
                home: (home.page, id),
                letter,
            });
        }
        let Some(mut part) = whole else { continue };
        let mut fields = own_fields(&home.props, true);
        for v in fields.values_mut() {
            *v = expand(v, vars);
        }
        if home.item.get("dnp").is_some_and(|d| d.arg(1) != "no") {
            fields.insert("dnp".into(), "yes".into());
        }
        if !part.prefix.starts_with('#') {
            let name = home.props.get("Footprint").copied().unwrap_or("");
            let path = list.iter().map(|i| found[*i].id.as_str());
            let path = path.into_iter().find(|p| board.by_path.contains_key(p));
            part.footprint = r.footprint(path.unwrap_or(""), &home.designator, name, log);
            if let Some(f) = &part.footprint {
                part.fields.insert("footprint".into(), f.name.clone());
            }
            if part.spice.is_none() && fields.keys().any(|k| k.starts_with("Sim.")) {
                log.note("simulation model is kept as fields only", &home.designator);
            }
        }
        // Several units stand in the part the way they stand on the sheet.
        let baked = list.len() > 1;
        let symbol = Symbol {
            part: r.part(part),
            designator: home.designator.clone(),
            at: home.at,
            rot: if baked { Angle(0) } else { home.rot },
            mirror: !baked && home.mirror,
            fields,
            spice_override: None,
        };
        wiring[home.page].sheet.symbols.insert(id, symbol);
    }

    // Wires and names; children first, because a sheet pin needs the names inside.
    let mut flags = Vec::new();
    for (n, page) in pages.iter().enumerate().rev() {
        let mut w = std::mem::take(&mut wiring[n]);
        w.sheet.name = page.name.clone();
        page_items(
            &mut r,
            &mut w,
            root(page),
            page,
            &pages,
            &wiring,
            &aliases,
            &mut flags,
            log,
        );
        wiring[n] = w;
    }
    // On the root sheet the model takes a label for a name of the whole project; KiCad does not.
    let elsewhere: HashSet<String> = wiring
        .iter()
        .skip(1)
        .flat_map(|w| w.globals.clone())
        .collect();
    if let Some(w) = wiring.first_mut() {
        let mut taken: HashSet<String> = w
            .names
            .iter()
            .flatten()
            .chain(&elsewhere)
            .cloned()
            .collect();
        let mut new: HashMap<String, String> = HashMap::new();
        for name in w.names.iter_mut().flatten() {
            if !elsewhere.contains(name) || w.globals.contains(name) || name == "0" {
                continue;
            }
            let to = new.entry(name.clone()).or_insert_with(|| {
                let mut k = 2;
                while !taken.insert(format!("{name}_{k}")) {
                    k += 1;
                }
                log.note(
                    "label on the main sheet renamed, another net has its name",
                    name,
                );
                format!("{name}_{k}")
            });
            name.clone_from(to);
        }
    }
    let mut project = Project {
        format: io::FORMAT,
        root: pages[0].id,
        info: info(top, vars, log),
        ..Project::default()
    };
    for (page, w) in pages.iter().zip(wiring) {
        project.sheets.insert(page.id, w.finish());
    }
    let ids: Vec<SheetId> = pages.iter().map(|p| p.id).collect();
    bring_home(&mut r, &mut project, &ids, away, log);
    project.parts = r.parts;
    let used: HashSet<PartId> = project
        .sheets
        .values()
        .flat_map(|s| s.symbols.values().map(|y| y.part))
        .collect();
    project.parts.retain(|id, _| used.contains(id));
    follow_pins(&mut project);
    Ok(Read {
        project,
        symbols,
        flags,
    })
}
pub(crate) fn info(
    root: &S,
    vars: &BTreeMap<String, String>,
    log: &mut Log,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for item in root
        .get("title_block")
        .map_or(&[][..], S::items)
        .iter()
        .skip(1)
    {
        let (key, value) = match item.head() {
            "title" | "company" | "date" => (item.head().to_string(), item.arg(1)),
            "rev" => ("revision".into(), item.arg(1)),
            "comment" => (format!("comment {}", item.arg(1)), item.arg(2)),
            other => {
                log.note(&format!("title block ({other}) is not imported"), "");
                continue;
            }
        };
        if !value.is_empty() {
            out.insert(key, expand(value, vars));
        }
    }
    out
}

/// Everything on a page but its symbols.
#[allow(clippy::too_many_arguments)]
fn page_items(
    r: &mut Reader,
    w: &mut Wiring,
    root: &S,
    page: &Page,
    pages: &[Page],
    done: &[Wiring],
    aliases: &HashMap<String, Vec<String>>,
    flags: &mut Vec<(SheetId, Pt, String)>,
    log: &mut Log,
) {
    let mut labels: Vec<(&str, String, Pt, i32)> = Vec::new();
    let mut buses: Vec<(Pt, Pt)> = Vec::new();
    let mut sheets: Vec<(&S, usize)> = Vec::new();
    let mut ends: Vec<(usize, String, Pt)> = Vec::new();
    for item in root.items() {
        let mut one = || -> Result<(), String> {
            match item.head() {
                "wire" | "bus" => {
                    let p = crate::points(item)?;
                    for s in p.windows(2).filter(|s| s[0] != s[1]) {
                        if item.head() == "wire" {
                            w.wire(s[0], s[1], None);
                        } else {
                            buses.push((s[0], s[1]));
                        }
                    }
                    if item.head() == "bus" {
                        shapes(w, lines(&p), Nm(300_000));
                    }
                }
                "bus_entry" => {
                    let a = item.pt_of("at")?;
                    shapes(w, lines(&[a, a + item.pt_of("size")?]), PEN);
                }
                "junction" => w.sheet.junctions.push(item.pt_of("at")?),
                "no_connect" => w.sheet.no_connects.push(item.pt_of("at")?),
                "label" | "global_label" | "hierarchical_label" => {
                    let at = item.need("at")?;
                    let name = clean(&expand(item.arg(1), r.vars)).trim().to_string();
                    if !name.is_empty() {
                        labels.push((item.head(), name, at.pt()?, angle(at)?.0));
                    }
                }
                "netclass_flag" | "directive_label" => {
                    let class = property(item, &["Netclass", "Net Class"]);
                    if !class.is_empty() {
                        flags.push((page.id, item.pt_of("at")?, class.into()));
                    }
                }
                "sheet" => {
                    if item.get("dnp").is_some_and(|d| d.arg(1) == "yes") {
                        log.note(
                            "setting (dnp yes) of a sheet is not kept",
                            property(item, &["Sheetname"]),
                        );
                    }
                    let Some(&child) = page.children.get(uuid(item)) else {
                        return Ok(());
                    };
                    sheets.push((item, child));
                    for pin in item.all("pin") {
                        ends.push((child, clean(&expand(pin.arg(1), r.vars)), pin.pt_of("at")?));
                    }
                }
                "text" => {
                    let words = expand(item.arg(1), r.vars);
                    let words = words.replace("\\n", "\n");
                    let rot = angle(item.need("at")?)?;
                    let kinds = text(item, &words, rot, 1)?.into_iter().collect();
                    shapes(w, kinds, PEN);
                    if words.starts_with('.') {
                        log.note("simulation command is kept as text only", &words);
                    }
                }
                "text_box" => boxed(w, item, r.vars)?,
                "table" => {
                    for cell in item.get("cells").map_or(&[][..], S::items) {
                        if cell.head() == "table_cell" {
                            boxed(w, cell, r.vars)?;
                        }
                    }
                }
                "rule_area" => {
                    let shape = item.items().iter().find(|i| i.get("pts").is_some());
                    if let Some(s) = shape {
                        shapes(w, lines(&crate::points(s)?), PEN);
                    }
                    log.note("rule area is imported as a drawing only", "");
                }
                "polyline" | "rectangle" | "arc" | "circle" | "bezier" => {
                    let pen = Some(item.width()?).filter(|p| p.0 > 0).unwrap_or(PEN);
                    shapes(w, graphic(item)?, pen);
                }
                "paper" => w.sheet.paper = paper(item, log),
                "" | "kicad_sch" | "version" | "generator" | "generator_version" | "uuid"
                | "title_block" | "lib_symbols" | "symbol" | "sheet_instances"
                | "symbol_instances" | "bus_alias" | "embedded_fonts" => {}
                "embedded_files" => log.note("embedded files are not imported", ""),
                other => log.note(&format!("({other}) in the schematic is not imported"), ""),
            }
            Ok(())
        };
        if let Err(e) = one() {
            log.note(
                &format!("({}) in the schematic left out: {e}", item.head()),
                "",
            );
        }
    }
    let marks: HashSet<Pt> = labels.iter().map(|l| l.2).collect();
    w.spots.extend(ends.iter().map(|e| e.2));
    w.pins.extend(ends.iter().map(|e| e.2));
    w.pass(&marks, log);
    w.spots.extend(&marks);
    // Names of the wires; a bus name only counts for the buses.
    let mut bus_names: Vec<BusLabel> = Vec::new();
    for (kind, name, at, rot) in labels {
        let global = kind == "global_label";
        let on_bus = || {
            buses
                .iter()
                .any(|(a, b)| at == *a || at == *b || strictly_inside(at, *a, *b))
        };
        if let Some(m) = members(&name, aliases) {
            if !on_bus() {
                log.note("bus label is not on a bus", &name);
            }
            // The label stays readable next to the drawn bus.
            let up = at - Pt::new(0, GRID);
            let kind = DrawingKind::Text {
                at: up,
                text: name,
                height: Nm(GRID),
                rot: Angle(0),
            };
            shapes(w, vec![kind], PEN);
            bus_names.push((m, at, global));
        } else if global {
            w.join(at);
            let flag = match rot.rem_euclid(360_000) {
                90_000 => (Angle(90_000), false),
                180_000 => (Angle(0), true),
                270_000 => (Angle(90_000), true),
                _ => (Angle(0), false),
            };
            r.port(w, &name, at, flag);
        } else {
            w.label(at, &name);
        }
    }
    // Child sheets with their pins.
    let labelled: HashSet<String> = w.names.iter().flatten().cloned().collect();
    for (item, child) in sheets {
        let (Ok(at), Ok(size)) = (item.pt_of("at"), item.pt_of("size")) else {
            log.note("sheet without a position left out", &pages[child].name);
            continue;
        };
        let inside: HashSet<&str> = done[child]
            .names
            .iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let port = |name: &str| match is_ground(name) && done[child].grounded {
            true => "0".to_string(),
            false => name.to_string(),
        };
        let mut ports = Vec::new();
        for (_, name, q) in ends.iter().filter(|e| e.0 == child) {
            let Some(list) = members(name, aliases) else {
                ports.push((port(name.trim()), *q));
                continue;
            };
            let outside = bus_at(*q, &buses, &bus_names, &ends, aliases);
            let mut lost = 0;
            for (key, own) in &list {
                if !inside.contains(port(own).as_str()) {
                    continue;
                }
                let Some(outer) = outside
                    .as_ref()
                    .map_or(Some(own), |o| o.iter().find(|m| m.0 == *key).map(|m| &m.1))
                else {
                    lost += 1;
                    continue;
                };
                // Without a bus the pin only finds labels.
                if outside.is_none() && !labelled.contains(outer) {
                    continue;
                }
                let (spot, out) = edge_spot(w, *q, at, size);
                w.stub(spot, outer, out);
                ports.push((port(own), spot));
            }
            if lost > 0 {
                log.note(
                    "bus pin has members its bus does not have",
                    &format!("{}/{name}", pages[child].name),
                );
            }
        }
        w.sheet.children.push(SheetRef {
            sheet: pages[child].id,
            at,
            size,
            ports,
        });
    }
    for (list, _, _) in bus_names.iter().filter(|b| b.2) {
        for (_, name) in list {
            let wire = w.names.iter().position(|n| n.as_ref() == Some(name));
            if let Some(i) = wire {
                let at = w.segs[i].0;
                r.port(w, name, at, (Angle(0), false));
            }
        }
    }
    if !buses.is_empty() {
        log.note(
            "buses are drawings now; their wires are joined by name",
            &page.name,
        );
    }
    if w.grounded {
        for n in w.names.iter_mut().flatten().filter(|n| is_ground(n)) {
            *n = "0".into();
        }
    }
}
/// The members of the bus a sheet pin sits on: those of its label, or else of the first sheet pin on it. `None`: the
/// pin touches no bus, and its own names count.
fn bus_at(
    q: Pt,
    buses: &[(Pt, Pt)],
    names: &[BusLabel],
    pins: &[(usize, String, Pt)],
    aliases: &HashMap<String, Vec<String>>,
) -> Option<Vec<(String, String)>> {
    let on = |p: Pt, (a, b): (Pt, Pt)| p == a || p == b || strictly_inside(p, a, b);
    let mut reached: Vec<bool> = buses.iter().map(|b| on(q, *b)).collect();
    let mut open: Vec<usize> = (0..buses.len()).filter(|i| reached[*i]).collect();
    while let Some(i) = open.pop() {
        for (j, b) in buses.iter().enumerate() {
            let (c, d) = buses[i];
            if !reached[j] && (on(c, *b) || on(d, *b) || on(b.0, (c, d)) || on(b.1, (c, d))) {
                reached[j] = true;
                open.push(j);
            }
        }
    }
    let here = |p: Pt| buses.iter().zip(&reached).any(|(b, r)| *r && on(p, *b));
    if let Some((m, _, _)) = names.iter().find(|n| here(n.1) || n.1 == q) {
        return Some(m.clone());
    }
    let mut others: Vec<&String> = pins.iter().filter(|p| here(p.2)).map(|p| &p.1).collect();
    others.sort();
    others.iter().find_map(|n| members(n, aliases))
}
/// A free place on the edge of a sheet's box, close to `q`, and the direction away from the box.
fn edge_spot(w: &Wiring, q: Pt, at: Pt, size: Pt) -> (Pt, Pt) {
    let end = at + size;
    let sides = [
        (Pt::new(at.x.0, 0), Pt::new(-1, 0)),
        (Pt::new(end.x.0, 0), Pt::new(1, 0)),
        (Pt::new(0, at.y.0), Pt::new(0, -1)),
        (Pt::new(0, end.y.0), Pt::new(0, 1)),
    ];
    let mut all: Vec<(i64, Pt, Pt)> = Vec::new();
    for step in [GRID, GRID / 10] {
        for (base, out) in sides {
            let upright = out.y.0 == 0;
            let (from, to) = if upright {
                (at.y.0, end.y.0)
            } else {
                (at.x.0, end.x.0)
            };
            let count = ((to - from) / step).clamp(0, 2000);
            for v in (1..count).map(|i| from + i * step) {
                let p = if upright {
                    Pt::new(base.x.0, v)
                } else {
                    Pt::new(v, base.y.0)
                };
                all.push((cc_geom::dist(p, q) as i64, p, out));
            }
        }
        all.sort_by_key(|a| (a.0, a.1));
        let free = |p: &Pt| !w.spots.contains(p) && w.touching(*p).is_empty();
        if let Some((_, p, out)) = all.iter().find(|a| free(&a.1)) {
            return (*p, *out);
        }
    }
    (q, Pt::new(1, 0))
}
fn shapes(w: &mut Wiring, kinds: Vec<DrawingKind>, pen: Nm) {
    for d in drawn(kinds, pen) {
        w.sheet.shapes.insert(ShapeId::new(), d);
    }
}
fn boxed(w: &mut Wiring, s: &S, vars: &BTreeMap<String, String>) -> Result<(), String> {
    let words = expand(s.arg(1), vars).replace("\\n", "\n");
    let (a, size) = (s.pt_of("at")?, s.pt_of("size")?);
    let mut kinds = crate::ring(crate::corners(a, a + size), false);
    if let Some(DrawingKind::Text {
        text, height, rot, ..
    }) = text(s, &words, angle(s.need("at")?)?, 1)?
    {
        let at = a + Pt::new(size.x.0 / 2, size.y.0 / 2);
        kinds.push(DrawingKind::Text {
            at,
            text,
            height,
            rot,
        });
    }
    shapes(w, kinds, PEN);
    Ok(())
}
fn paper(s: &S, log: &mut Log) -> String {
    if s.arg(2) == "portrait" {
        log.note("upright paper is shown lying", s.arg(1));
    }
    match s.arg(1) {
        n @ ("A4" | "A3" | "A2" | "A1" | "A0") => n.into(),
        "USLetter" | "A" => "letter".into(),
        "B" | "USLedger" => "ansi_b".into(),
        other => {
            log.note("paper size is not available, the sheet has no frame", other);
            String::new()
        }
    }
}
/// Puts units that stand on another sheet next to the rest of their part and joins their pins to where they were.
fn bring_home(r: &mut Reader, p: &mut Project, ids: &[SheetId], away: Vec<Away>, log: &mut Log) {
    if away.is_empty() {
        return;
    }
    p.parts.clone_from(&r.parts);
    let nets = (r.host.nets)(p);
    let mut net_of: HashMap<(SymbolId, &str), usize> = HashMap::new();
    for (i, n) in nets.iter().enumerate() {
        for (s, pin) in &n.pins {
            net_of.entry((*s, pin.as_str())).or_insert(i);
        }
    }
    let ports = p.sheets.values().flat_map(|s| s.symbols.values());
    let ports = ports
        .filter_map(|y| r.parts.get(&y.part))
        .filter(|x| x.prefix == "#PWR");
    let mut everywhere: HashSet<String> = ports.map(|x| x.name.clone()).collect();
    let main = p
        .sheets
        .get(&p.root)
        .into_iter()
        .flat_map(|s| s.wires.values());
    everywhere.extend(main.filter_map(|w| w.net_name.clone()));
    let mut names: HashMap<usize, String> = HashMap::new();
    for a in away {
        let (Some(from), Some(to)) = (ids.get(a.page), ids.get(a.home.0)) else {
            continue;
        };
        let Some(mut old) = p.sheets.remove(from) else {
            continue;
        };
        let (Some(new), Some(stand_in)) = (p.sheets.get_mut(to), old.symbols.remove(&a.stand_in))
        else {
            p.sheets.insert(*from, old);
            continue;
        };
        let Some(mut unit) = r.parts.get(&stand_in.part).cloned() else {
            p.sheets.insert(*from, old);
            continue;
        };
        let home_name = new.name.clone();
        log.note(
            &format!("unit moved to sheet \"{home_name}\", where the rest of its part is"),
            &format!("{}{}", stand_in.designator, a.letter),
        );
        for d in &unit.drawings {
            old.shapes.insert(ShapeId::new(), d.clone());
        }
        // Right of everything on the sheet, clear of the flags on both sides.
        let mut corner = Pt::new(0, 0);
        let boxes = new.children.iter().map(|c| c.at + c.size);
        let boxes = boxes.chain(new.wires.values().flat_map(|w| w.path.iter().copied()));
        let boxes: Vec<Pt> = boxes.collect();
        let mut top = i64::MAX;
        for q in boxes {
            corner.x = corner.x.max(q.x);
            top = top.min(q.y.0);
        }
        for y in new.symbols.values() {
            if let Some(x) = r.parts.get(&y.part) {
                let (lo, hi) = extent(x);
                for q in [lo, hi, Pt { x: lo.x, y: hi.y }, Pt { x: hi.x, y: lo.y }] {
                    let q = place(q, y.at, y.rot, y.mirror);
                    corner.x = corner.x.max(q.x);
                    top = top.min(q.y.0);
                }
            }
        }
        let (lo, _) = extent(&unit);
        let step = |v: i64| v.div_euclid(2 * GRID) * 2 * GRID;
        let by = Pt::new(
            step(corner.x.0 - lo.x.0) + 20 * GRID,
            step(top.clamp(0, i64::MAX / 4) - lo.y.0),
        );
        let (mut w_old, mut w_new) = (Wiring::default(), Wiring::default());
        let mut done = HashSet::new();
        for pin in &unit.pins {
            if let Some(i) = old.no_connects.iter().position(|q| *q == pin.at) {
                old.no_connects.remove(i);
                new.no_connects.push(pin.at + by);
            }
            let Some(&n) = net_of.get(&(a.stand_in, pin.number.as_str())) else {
                continue;
            };
            let net = &nets[n];
            if (net.pins.len() < 2 && net.wires.is_empty()) || !done.insert(pin.at) {
                continue;
            }
            let name = names.entry(n).or_insert_with(|| {
                if net.name == "0" || everywhere.contains(&net.name) || !net.automatic {
                    return net.name.clone();
                }
                format!("{}-{}", stand_in.designator, pin.number)
            });
            let flag = (Angle(pin.dir.0.rem_euclid(360_000)), false);
            let inward = (Angle((pin.dir.0 + 180_000).rem_euclid(360_000)), false);
            r.port(&mut w_old, name, pin.at, inward);
            r.port(&mut w_new, name, pin.at + by, flag);
        }
        old.symbols.extend(w_old.sheet.symbols);
        new.symbols.extend(w_new.sheet.symbols);
        // The part itself: its other units already stand as on the sheet, relative to the symbol.
        if let Some(y) = new.symbols.get_mut(&a.home.1)
            && let Some(mut part) = r.parts.get(&y.part).cloned()
        {
            turn(&mut unit, by - y.at, Angle(0), false);
            part.pins.extend(unit.pins);
            part.drawings.extend(unit.drawings);
            let id = PartId::new();
            r.parts.insert(id, part);
            y.part = id;
        }
        p.sheets.insert(*from, old);
    }
}
/// Wires follow the pins they end on.
fn follow_pins(p: &mut Project) {
    for sheet in p.sheets.values_mut() {
        let mut at: HashMap<Pt, PinRef> = HashMap::new();
        for (id, y) in &sheet.symbols {
            for pin in p.parts.get(&y.part).iter().flat_map(|x| &x.pins) {
                let spot = place(pin.at, y.at, y.rot, y.mirror);
                at.entry(spot).or_insert_with(|| PinRef {
                    symbol: *id,
                    pin: pin.number.clone(),
                });
            }
        }
        for w in sheet.wires.values_mut() {
            w.from = w.path.first().and_then(|q| at.get(q)).cloned();
            w.to = w.path.last().and_then(|q| at.get(q)).cloned();
        }
    }
}
