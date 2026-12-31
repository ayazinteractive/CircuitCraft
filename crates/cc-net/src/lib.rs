//! The single owner of connectivity extraction.
mod board;
mod erc;
pub use board::{ratsnest, update_board};
use cc_geom::{place, strictly_inside};
use cc_model::*;
pub use erc::erc;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub name: NetName,
    pub pins: Vec<(SheetId, PinRef)>,
    pub wires: Vec<(SheetId, WireId)>,
    pub is_ground: bool,
}

pub(crate) struct Dsu(Vec<usize>);
impl Dsu {
    pub(crate) fn new(n: usize) -> Self {
        Dsu((0..n).collect())
    }
    pub(crate) fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    /// The smaller index stays the root: naming order depends on it.
    pub(crate) fn union(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
        a != b
    }
}

fn is_ground(p: &Part) -> bool {
    p.pins.len() == 1 && p.spice.as_ref().is_some_and(|s| s.nodes == ["0"])
}
fn is_port(p: &Part) -> bool {
    is_ground(p) || (p.pins.len() == 1 && p.prefix == "#PWR")
}
fn pin_at(s: &Symbol, pin: &Pin) -> Pt {
    place(pin.at, s.at, s.rot, s.mirror)
}
fn finding(
    code: &str,
    severity: Severity,
    message: String,
    at: Option<Pt>,
    subjects: Vec<Item>,
) -> Finding {
    Finding {
        code: code.into(),
        severity,
        message,
        at,
        subjects,
    }
}

enum Member {
    Pin(SheetId, PinRef),
    Wire(SheetId, WireId),
    /// A port of a child sheet; it only joins and never shows up in a net.
    Port,
}

/// Where a name is valid: `None` is the whole project (power ports, ground and labels on the root sheet).
type Key = (Option<SheetId>, String);

struct Tree {
    depth: BTreeMap<SheetId, usize>,
    /// Usable references as (parent, index in `children`).
    refs: BTreeSet<(SheetId, usize)>,
    root: Option<SheetId>,
}

/// Walks the hierarchy from the root, then from the sheets nobody references, then through what only a cycle holds.
fn tree(p: &Project, findings: &mut Vec<Finding>) -> Tree {
    let used: HashSet<SheetId> = p
        .sheets
        .values()
        .flat_map(|s| s.children.iter().map(|c| c.sheet))
        .collect();
    let tops = p.sheets.keys().copied().filter(|id| !used.contains(id));
    let seeds: Vec<SheetId> = Some(p.root)
        .filter(|r| p.sheets.contains_key(r))
        .into_iter()
        .chain(tops)
        .chain(p.sheets.keys().copied())
        .collect();
    let mut t = Tree {
        depth: BTreeMap::new(),
        refs: BTreeSet::new(),
        root: seeds.first().copied(),
    };
    let mut parent: HashMap<SheetId, SheetId> = HashMap::new();
    for seed in seeds {
        if t.depth.contains_key(&seed) {
            continue;
        }
        t.depth.insert(seed, 0);
        let mut open = vec![seed];
        while let Some(id) = open.pop() {
            let depth = t.depth.get(&id).copied().unwrap_or_default();
            let Some(sheet) = p.sheets.get(&id) else {
                continue;
            };
            for (i, c) in sheet.children.iter().enumerate() {
                let Some(child) = p.sheets.get(&c.sheet) else {
                    findings.push(finding(
                        "missing-sheet",
                        Severity::Error,
                        format!(
                            "Sheet \"{}\" refers to a sheet that is not in the project",
                            sheet.name
                        ),
                        Some(c.at),
                        vec![Item::Sheet(id, c.sheet)],
                    ));
                    continue;
                };
                if let Entry::Vacant(e) = t.depth.entry(c.sheet) {
                    e.insert(depth + 1);
                    parent.insert(c.sheet, id);
                    t.refs.insert((id, i));
                    open.push(c.sheet);
                    continue;
                }
                let mut up = Some(&id);
                while up.is_some_and(|u| *u != c.sheet) {
                    up = up.and_then(|u| parent.get(u));
                }
                let (code, why) = if up.is_some() {
                    ("sheet-cycle", "contains itself")
                } else {
                    (
                        "sheet-reused",
                        "is used more than once; only the first use is connected",
                    )
                };
                findings.push(finding(
                    code,
                    Severity::Error,
                    format!(
                        "Sheet \"{}\" {why} (placed on \"{}\")",
                        child.name, sheet.name
                    ),
                    Some(c.at),
                    vec![Item::Sheet(id, c.sheet)],
                ));
            }
        }
    }
    t
}

/// `base`, or `base_2`, `base_3`… when it is taken; `taken` holds lower-case names because ngspice ignores case.
pub fn unique_name(base: &str, taken: &mut HashSet<String>) -> String {
    let mut name = base.to_string();
    let mut n = 1;
    while !taken.insert(name.to_lowercase()) {
        n += 1;
        name = format!("{base}_{n}");
    }
    name
}

/// Calls `hit(point, segment)` for every point strictly inside a segment.
fn points_inside(
    points: impl Iterator<Item = Pt>,
    segs: &[(Pt, Pt, usize)],
    mut hit: impl FnMut(Pt, usize),
) {
    let mut xy: Vec<(Nm, Nm)> = points.map(|q| (q.x, q.y)).collect();
    xy.sort_unstable();
    xy.dedup();
    let mut yx: Vec<(Nm, Nm)> = xy.iter().map(|&(x, y)| (y, x)).collect();
    yx.sort_unstable();
    for &(a, b, w) in segs {
        // Along a straight wire the sorted list holds exactly its points.
        // shortcut: a diagonal wire checks every point in its x range, use a grid when long diagonals are common
        let flat = a.y == b.y;
        let (list, a2, b2) = if flat {
            (&yx, (a.y, a.x), (b.y, b.x))
        } else {
            (&xy, (a.x, a.y), (b.x, b.y))
        };
        let (lo, hi) = (a2.min(b2), a2.max(b2));
        let from = list.partition_point(|q| *q < lo);
        for &(u, v) in list[from..].iter().take_while(|q| **q <= hi) {
            let q = if flat {
                Pt { x: v, y: u }
            } else {
                Pt { x: u, y: v }
            };
            if strictly_inside(q, a, b) {
                hit(q, w);
            }
        }
    }
}

pub fn extract(p: &Project) -> (Vec<Net>, Vec<Finding>) {
    let mut findings = Vec::new();
    let tree = tree(p, &mut findings);
    let mut members = Vec::new();
    // (member, sheet it is on, name, is it a wire)
    let mut names: Vec<(usize, SheetId, String, bool)> = Vec::new();
    // (member, parent, child, port name, position)
    let mut ports: Vec<(usize, SheetId, SheetId, &str, Pt)> = Vec::new();
    let mut joins: Vec<(usize, usize)> = Vec::new();
    for (&sid, sheet) in &p.sheets {
        let mut points: Vec<(Pt, usize)> = Vec::new();
        let mut segs: Vec<(Pt, Pt, usize)> = Vec::new();
        for (&id, s) in &sheet.symbols {
            let Some(part) = p.parts.get(&s.part) else {
                findings.push(finding(
                    "missing-part",
                    Severity::Error,
                    format!(
                        "{}: part definition is missing from the project",
                        s.designator
                    ),
                    Some(s.at),
                    vec![Item::Symbol(sid, id)],
                ));
                continue;
            };
            for pin in &part.pins {
                let m = members.len();
                points.push((pin_at(s, pin), m));
                if is_ground(part) {
                    names.push((m, sid, "0".into(), false));
                } else if is_port(part) {
                    names.push((m, sid, part.name.clone(), false));
                }
                members.push(Member::Pin(
                    sid,
                    PinRef {
                        symbol: id,
                        pin: pin.number.clone(),
                    },
                ));
            }
        }
        for (&id, w) in &sheet.wires {
            let m = members.len();
            points.extend(w.path.iter().map(|&q| (q, m)));
            segs.extend(w.path.windows(2).map(|s| (s[0], s[1], m)));
            if let Some(n) = w.net_name.as_ref().filter(|n| !n.trim().is_empty()) {
                names.push((m, sid, n.trim().into(), true));
            }
            members.push(Member::Wire(sid, id));
        }
        for (i, c) in sheet.children.iter().enumerate() {
            if tree.refs.contains(&(sid, i)) {
                for (name, at) in &c.ports {
                    points.push((*at, members.len()));
                    ports.push((members.len(), sid, c.sheet, name.trim(), *at));
                    members.push(Member::Port);
                }
            }
        }
        let mut first: HashMap<Pt, usize> = HashMap::new();
        for &(q, m) in &points {
            joins.push((*first.entry(q).or_insert(m), m));
        }
        let spots = points.iter().map(|q| q.0).chain(sheet.junctions.clone());
        // A junction on a bare crossing belongs to the first wire that reaches it and joins the others.
        points_inside(spots, &segs, |q, w| {
            joins.push((*first.entry(q).or_insert(w), w));
        });
    }
    let touched: HashSet<usize> = joins
        .iter()
        .filter(|(a, b)| a != b)
        .flat_map(|&(a, b)| [a, b])
        .collect();
    let mut labels: HashMap<(SheetId, &str), usize> = HashMap::new();
    let mut by_name: HashMap<(Option<SheetId>, &str), usize> = HashMap::new();
    let mut keys: BTreeSet<Key> = BTreeSet::new();
    let scope = |sid: SheetId, n: &str, wire: bool| {
        (wire && n != "0" && Some(sid) != tree.root).then_some(sid)
    };
    for (m, sid, n, wire) in &names {
        // On the board a net is identified by its name, so pieces with the same name are one net.
        let key = scope(*sid, n, *wire);
        joins.push((*by_name.entry((key, n)).or_insert(*m), *m));
        keys.insert((key, n.clone()));
        if *wire {
            labels.entry((*sid, n)).or_insert(*m);
        } else {
            // A label joins the power port of the same name on its own sheet, as it does on the root sheet.
            joins.push((*by_name.entry((Some(*sid), n)).or_insert(*m), *m));
        }
    }
    let title = |id: &SheetId| p.sheets.get(id).map_or("", |s| s.name.trim());
    for (m, parent, child, name, at) in ports {
        let mut report = |code, severity, why: &str| {
            let message = format!("Port \"{name}\" of sheet \"{}\" {why}", title(&child));
            let subject = vec![Item::Sheet(parent, child)];
            findings.push(finding(code, severity, message, Some(at), subject));
        };
        match labels.get(&(child, name)) {
            Some(&label) => joins.push((label, m)),
            None => report(
                "port-without-label",
                Severity::Error,
                "has no wire with that name inside the sheet",
            ),
        }
        let marked = p
            .sheets
            .get(&parent)
            .is_some_and(|s| s.no_connects.contains(&at));
        if !touched.contains(&m) && !marked {
            report("unconnected-port", Severity::Warning, "is not connected");
        }
    }
    let mut dsu = Dsu::new(members.len());
    for (a, b) in joins {
        dsu.union(a, b);
    }
    // Shown names: global ones as written, the others behind the name of their sheet.
    let mut taken = HashSet::new();
    let prefix: HashMap<SheetId, String> = p
        .sheets
        .keys()
        .map(|id| {
            let base = Some(title(id)).filter(|t| !t.is_empty()).unwrap_or("Sheet");
            (*id, unique_name(base, &mut taken))
        })
        .collect();
    let mut used: HashSet<String> = keys
        .iter()
        .filter(|k| k.0.is_none())
        .map(|k| k.1.to_lowercase())
        .collect();
    let shown: HashMap<Key, String> = keys
        .into_iter()
        .map(|k| {
            let name = match k.0.and_then(|id| prefix.get(&id)) {
                Some(s) => unique_name(&format!("{s}/{}", k.1), &mut used),
                None => k.1.clone(),
            };
            (k, name)
        })
        .collect();
    let auto_taken: HashSet<String> = shown.values().cloned().collect();
    #[derive(Default)]
    struct Named {
        /// (rank, depth, name); the smallest wins.
        names: BTreeSet<(u8, usize, String)>,
        power: BTreeSet<String>,
        sheets: BTreeMap<SheetId, BTreeSet<String>>,
    }
    let mut named: HashMap<usize, Named> = HashMap::new();
    for (m, sid, n, wire) in names {
        let e = named.entry(dsu.find(m)).or_default();
        let key = (scope(sid, &n, wire), n);
        let rank = match (&key, wire) {
            ((_, n), _) if n == "0" => 0,
            ((None, _), true) => 1,
            (_, false) => 2,
            _ => 3,
        };
        let depth = if rank == 3 {
            tree.depth.get(&sid).copied().unwrap_or_default()
        } else {
            0
        };
        if let Some(name) = shown.get(&key) {
            e.names.insert((rank, depth, name.clone()));
        }
        e.sheets.entry(sid).or_default().insert(key.1.clone());
        if !wire {
            e.power.insert(key.1);
        }
    }
    let mut nets: BTreeMap<usize, Net> = BTreeMap::new();
    let mut next = 0;
    for (i, m) in members.into_iter().enumerate() {
        if matches!(m, Member::Port) {
            continue;
        }
        let root = dsu.find(i);
        let net = nets.entry(root).or_insert_with(|| {
            let named = named.remove(&root).unwrap_or_default();
            let (ground, name) = match named.names.into_iter().next() {
                Some((rank, _, n)) => (rank == 0, n),
                None => loop {
                    next += 1;
                    let n = format!("N{next:03}");
                    if !auto_taken.contains(&n) {
                        break (false, n);
                    }
                },
            };
            // A port joins different names on purpose; two names on one sheet or two power names do not belong together.
            let all: BTreeSet<String> = named
                .sheets
                .into_values()
                .chain([named.power])
                .filter(|s| s.len() > 1)
                .flatten()
                .collect();
            if !all.is_empty() {
                findings.push(finding(
                    "conflicting-net-names",
                    Severity::Warning,
                    format!(
                        "Net has more than one name: {}",
                        all.into_iter().collect::<Vec<_>>().join(", ")
                    ),
                    None,
                    vec![Item::Net(NetName(name.clone()))],
                ));
            }
            Net {
                name: NetName(name),
                pins: vec![],
                wires: vec![],
                is_ground: ground,
            }
        });
        match m {
            Member::Pin(s, r) => net.pins.push((s, r)),
            Member::Wire(s, w) => net.wires.push((s, w)),
            Member::Port => {}
        }
    }
    (nets.into_values().collect(), findings)
}

#[cfg(test)]
mod tests;
