//! The single owner of connectivity extraction.
mod board;
mod bus;
mod erc;
mod peers;
mod wire;
pub use board::{ratsnest, update_board};
use bus::{Bus, Lines};
pub use bus::{Harnesses, bus_members, group_items, harness_members};
use cc_geom::{place, strictly_inside};
use cc_model::*;
pub use erc::erc;
pub use peers::other_channels;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, btree_map};
pub use wire::{bodies, bodies_crossed, route_wire};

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
/// The net a pin joins by its name alone. Old KiCad symbols hide their supply pins and expect that; the net is the
/// one of the power ports with that name, so "GND" is ground as it is for them.
fn hidden_net<'a>(part: &Part, pin: &'a Pin) -> Option<&'a str> {
    let supply = pin.hidden && pin.kind == PinKind::PowerIn && !is_port(part);
    match pin.name.trim() {
        "" | "~" => None,
        "GND" => Some("0"),
        name => Some(name),
    }
    .filter(|_| supply)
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
    /// A port of a child sheet or a member of a bus; it only joins and never shows up in a net.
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
                if let btree_map::Entry::Vacant(e) = t.depth.entry(c.sheet) {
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

fn bus_name(all: &Harnesses, name: &str, at: Option<Pt>, item: Item) -> Option<Finding> {
    let why = bus::fault(all, name)?;
    let message = format!("\"{name}\" is not read as a bus: {why}");
    Some(finding(
        "bus-name",
        Severity::Warning,
        message,
        at,
        vec![item],
    ))
}

/// Members of harnesses that lead nowhere, and labels such as `FLASH.SKC` that no harness has.
fn harness_members_used(
    buses: &BTreeMap<usize, Bus>,
    members: &[Member],
    names: &[(usize, SheetId, String, bool)],
    dsu: &mut Dsu,
    findings: &mut Vec<Finding>,
) {
    let on = |b: &Bus| match (&b.item, b.port) {
        (Item::Wire(sheet, _), false) => Some(*sheet),
        _ => None,
    };
    if !buses
        .values()
        .any(|b| b.prefix().is_some() && on(b).is_some())
    {
        return;
    }
    let pins = members.iter().enumerate();
    let pins = pins.filter(|m| matches!(m.1, Member::Pin(..)));
    let live: HashSet<usize> = pins.map(|m| dsu.find(m.0)).collect();
    let mut known: HashMap<(SheetId, &str), HashSet<&str>> = HashMap::new();
    let mut told: HashSet<usize> = HashSet::new();
    for b in buses.values() {
        let (Some(prefix), Some(sheet)) = (b.prefix(), on(b)) else {
            continue;
        };
        let all = b.members.iter().map(|m| m.0.as_str());
        known.entry((sheet, prefix)).or_default().extend(all);
        let open = b.members.iter().filter(|m| {
            let net = dsu.find(m.1);
            !live.contains(&net) && told.insert(net)
        });
        let open: Vec<&str> = open.map(|m| b.short(&m.0)).collect();
        if !open.is_empty() {
            findings.push(finding(
                "harness-member-missing",
                Severity::Warning,
                format!("Nothing is connected to {} of {}", open.join(", "), b.name),
                None,
                vec![b.item.clone()],
            ));
        }
    }
    for (m, sheet, name, _) in names.iter().filter(|n| n.3 && !n.2.contains(['{', '['])) {
        let ends = name.match_indices('.').map(|x| &name[..x.0]);
        let own: Vec<_> = ends.filter_map(|p| known.get(&(*sheet, p))).collect();
        if let (false, Some(Member::Wire(s, w))) = (
            own.is_empty() || own.iter().any(|x| x.contains(name.as_str())),
            members.get(*m),
        ) {
            findings.push(finding(
                "harness-member-unknown",
                Severity::Warning,
                format!("The harness has no member {name}"),
                None,
                vec![Item::Wire(*s, *w)],
            ));
        }
    }
}

/// `Repeat(IN)`: the name inside the channels and the bus outside.
fn repeated(name: &str, channel: Option<(u16, u16)>) -> Option<(&str, String)> {
    let own = name.strip_prefix("Repeat(")?.strip_suffix(')')?.trim();
    let (_, of) = channel?;
    Some((own, format!("{own}[1..{of}]")))
}
/// Findings of a project with channels, about the drawing: what is wrong in every channel is said once.
fn at_the_drawing(p: &Project, all: Vec<Finding>) -> Vec<Finding> {
    if !p.has_channels() {
        return all;
    }
    let uses = p.uses();
    let of: HashMap<SheetId, &Use> = uses.iter().map(|u| (u.id, u)).collect();
    let mut symbols: HashMap<SymbolId, (SymbolId, SheetId)> = HashMap::new();
    let mut wires: HashMap<WireId, (WireId, SheetId)> = HashMap::new();
    for u in &uses {
        let Some(s) = p.sheets.get(&u.drawing) else {
            continue;
        };
        symbols.extend(s.symbols.keys().map(|k| (u.symbol(*k), (*k, u.id))));
        wires.extend(s.wires.keys().map(|k| (u.wire(*k), (*k, u.id))));
    }
    let drawing = |id: SheetId| of.get(&id).map_or(id, |u| u.drawing);
    let mut out: Vec<(Finding, usize)> = Vec::new();
    // What reads alike in several uses is one fault; twice in one use are two.
    type Said = (String, Option<Pt>, Vec<Item>, String);
    let mut same: HashMap<(Said, usize), usize> = HashMap::new();
    let mut times: HashMap<(SheetId, Said), usize> = HashMap::new();
    for mut f in all {
        let mut places = Vec::new();
        let mut message = f.message.clone();
        let mut here: Option<SheetId> = None;
        for i in &mut f.subjects {
            match i {
                Item::Symbol(s, id) => {
                    let (own, u) = symbols.get(id).copied().unwrap_or((*id, *s));
                    here = here.or(Some(u));
                    (*s, *id) = (drawing(*s), own);
                }
                Item::Wire(s, id) => {
                    let (own, u) = wires.get(id).copied().unwrap_or((*id, *s));
                    here = here.or(Some(u));
                    (*s, *id) = (drawing(*s), own);
                }
                Item::Sheet(up, child) => {
                    here = here.or(Some(*child));
                    let parent = drawing(*up);
                    let place = of.get(child).and_then(|u| u.parent);
                    let boxes = p.sheets.get(&parent).map(|s| &s.children);
                    let own = place.and_then(|x| boxes?.get(x.1));
                    *child = own.map_or(*child, |c| c.sheet);
                    *up = parent;
                }
                Item::Net(n) => {
                    message = message.replace(&n.0, "");
                    continue;
                }
                _ => continue,
            }
            places.push(i.clone());
        }
        let Some(here) = here else {
            out.push((f, 1));
            continue;
        };
        if let Some(u) = of.get(&here).filter(|u| !u.suffix.is_empty()) {
            message = message.replace(&u.name, "").replace(&u.suffix, "");
        }
        let said = (f.code.clone(), f.at, places, message);
        let nth = times.entry((here, said.clone())).or_default();
        *nth += 1;
        match same.entry((said, *nth)) {
            Entry::Occupied(e) => out[*e.get()].1 += 1,
            Entry::Vacant(e) => {
                e.insert(out.len());
                out.push((f, 1));
            }
        }
    }
    let more = |(mut f, n): (Finding, usize)| {
        if n > 1 {
            f.message = format!("{} (and in {} more channels)", f.message, n - 1);
        }
        f
    };
    out.into_iter().map(more).collect()
}
/// Every net with its pins and wires, and what is wrong with the connections. The rule for buses is in `bus.rs`.
/// In a project with channels the nets are those of `Project::expanded`, with the ids it gives; the findings are about
/// the drawing.
pub fn extract(p: &Project) -> (Vec<Net>, Vec<Finding>) {
    let (nets, findings) = flat_nets(&p.expanded());
    (nets, at_the_drawing(p, findings))
}
fn flat_nets(p: &Project) -> (Vec<Net>, Vec<Finding>) {
    let harnesses = &p.harnesses;
    let mut findings = Vec::new();
    let tree = tree(p, &mut findings);
    let mut members = Vec::new();
    // (member, sheet it is on, name, is it a wire)
    let mut names: Vec<(usize, SheetId, String, bool)> = Vec::new();
    // (member, parent, child, port name, position)
    let mut ports: Vec<(usize, SheetId, SheetId, &str, Pt)> = Vec::new();
    let mut joins: Vec<(usize, usize)> = Vec::new();
    let mut shared: HashMap<(PartId, &str, String), usize> = HashMap::new();
    let mut buses: BTreeMap<usize, Bus> = BTreeMap::new();
    // (bus port, its member for this channel, parent, child, name inside, position)
    let mut fanned: Vec<(usize, usize, SheetId, SheetId, &str, Pt)> = Vec::new();
    // (sheet, bus, what touches it, where)
    let mut on_bus: Vec<(SheetId, usize, usize, Pt)> = Vec::new();
    for (&sid, sheet) in &p.sheets {
        let mut plain = Lines::default();
        let mut thick = Lines::default();
        let mut virtual_of: HashMap<String, usize> = HashMap::new();
        for (&id, s) in &sheet.symbols {
            let Some(part) = p.shown_part(s) else {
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
                plain.points.push((pin_at(s, pin), m));
                if is_ground(&part) {
                    names.push((m, sid, "0".into(), false));
                } else if is_port(&part) {
                    names.push((m, sid, part.name.clone(), false));
                } else if let Some(name) = hidden_net(&part, pin) {
                    names.push((m, sid, name.into(), false));
                }
                // A pin that every unit shows is one pad, whatever the units are wired to.
                if pin.unit == 0
                    && let Some((part, designator)) = s.group()
                {
                    let key = (part, designator, pin.number.clone());
                    joins.push((*shared.entry(key).or_insert(m), m));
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
            let name = w.net_name.as_deref().map_or("", str::trim);
            members.push(Member::Wire(sid, id));
            let mut lines = &mut plain;
            if let Some(all) = bus_members(harnesses, name) {
                lines = &mut thick;
                let mut node = |n: String| {
                    let m = *virtual_of.entry(n.clone()).or_insert_with(|| {
                        names.push((members.len(), sid, n.clone(), true));
                        members.push(Member::Port);
                        members.len() - 1
                    });
                    (n, m)
                };
                let bus = Bus {
                    name,
                    members: all.into_iter().map(&mut node).collect(),
                    port: false,
                    harness: bus::holds_harness(harnesses, name),
                    item: Item::Wire(sid, id),
                };
                buses.insert(m, bus);
            }
            lines.points.extend(w.path.iter().map(|&q| (q, m)));
            let pieces = w.path.windows(2).map(|s| (s[0], s[1], m));
            lines.segs.extend(pieces);
            if !name.is_empty() {
                names.push((m, sid, name.into(), true));
                let at = w.path.first().copied();
                findings.extend(bus_name(harnesses, name, at, Item::Wire(sid, id)));
            }
        }
        // The bus that the channels of a repeated box share at a port: (its place, the first of its members).
        let mut fans: HashMap<(Pt, String), (usize, usize)> = HashMap::new();
        for (i, c) in sheet.children.iter().enumerate() {
            if tree.refs.contains(&(sid, i)) {
                for (name, at) in &c.ports {
                    let name = name.trim();
                    if let Some((own, bus)) = repeated(name, c.channel)
                        && bus_members(harnesses, own).is_none()
                    {
                        let item = Item::Sheet(sid, c.sheet);
                        let (n, of) = c.channel.unwrap_or_default();
                        let (m, first) = *fans.entry((*at, bus)).or_insert_with(|| {
                            let m = members.len();
                            members.extend((0..=of).map(|_| Member::Port));
                            thick.points.push((*at, m));
                            let of = (1..=of).map(|k| (format!("{own}{k}"), m + usize::from(k)));
                            let bus = Bus {
                                name,
                                members: of.collect(),
                                port: true,
                                harness: false,
                                item,
                            };
                            buses.insert(m, bus);
                            (m, m + 1)
                        });
                        fanned.push((m, first + usize::from(n) - 1, sid, c.sheet, own, *at));
                        continue;
                    }
                    let m = members.len();
                    ports.push((m, sid, c.sheet, name, *at));
                    members.push(Member::Port);
                    let item = Item::Sheet(sid, c.sheet);
                    findings.extend(bus_name(harnesses, name, Some(*at), item.clone()));
                    let Some(all) = bus_members(harnesses, name) else {
                        plain.points.push((*at, m));
                        continue;
                    };
                    thick.points.push((*at, m));
                    let first = members.len();
                    members.extend(all.iter().map(|_| Member::Port));
                    let bus = Bus {
                        name,
                        members: all.into_iter().zip(first..).collect(),
                        port: true,
                        harness: bus::holds_harness(harnesses, name),
                        item,
                    };
                    buses.insert(m, bus);
                }
            }
        }
        let mut first: HashMap<Pt, usize> = HashMap::new();
        for &(q, m) in &plain.points {
            joins.push((*first.entry(q).or_insert(m), m));
        }
        let spots = plain.points.iter().map(|q| q.0);
        let spots = spots.chain(sheet.junctions.iter().copied());
        // A junction on a bare crossing belongs to the first wire that reaches it and joins the others.
        points_inside(spots, &plain.segs, |q, w| {
            joins.push((*first.entry(q).or_insert(w), w));
        });
        if !thick.points.is_empty() {
            let all = bus::touches(&thick, &plain, &sheet.junctions);
            on_bus.extend(all.into_iter().map(|((b, x), at)| (sid, b, x, at)));
        }
    }
    let touched: HashSet<usize> = joins
        .iter()
        .copied()
        .chain(on_bus.iter().map(|x| (x.1, x.2)))
        .filter(|(a, b)| a != b)
        .flat_map(|(a, b)| [a, b])
        .collect();
    // Two buses join their members; what else touches a bus is looked at when the nets have their names.
    on_bus.retain(|(_, b, x, at)| {
        let (Some(a), Some(b)) = (buses.get(b), buses.get(x)) else {
            return true;
        };
        let (all, fault) = bus::pair(a, b);
        joins.extend(all);
        if let Some((code, severity, why)) = fault {
            let both = vec![a.item.clone(), b.item.clone()];
            findings.push(finding(code, severity, why, Some(*at), both));
        }
        false
    });
    let member = |bus: usize, name: &str| {
        let all = buses.get(&bus).map_or(&[][..], |b| &b.members);
        all.iter().find(|m| m.0 == name).map(|m| m.1)
    };
    if !on_bus.is_empty() {
        let port_names: HashMap<usize, &str> = ports.iter().map(|x| (x.0, x.3)).collect();
        for (_, b, x, _) in &on_bus {
            if let Some(m) = port_names.get(x).and_then(|n| member(*b, n)) {
                joins.push((m, *x));
            }
        }
    }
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
    // As a pair: where it is on the outside, and what joins the label inside.
    let ports = ports
        .into_iter()
        .map(|(m, a, b, n, at)| (m, m, a, b, n, at));
    for (outside, m, parent, child, name, at) in ports.chain(fanned) {
        let mut report = |code, severity, why: &str| {
            let message = format!("Port \"{name}\" of sheet \"{}\" {why}", title(&child));
            let subject = vec![Item::Sheet(parent, child)];
            findings.push(finding(code, severity, message, Some(at), subject));
        };
        let single = [(name.to_owned(), m)];
        let wanted = buses.get(&m).map_or(&single[..], |b| &b.members);
        let mut lost = Vec::new();
        for (n, m) in wanted {
            match labels.get(&(child, n.as_str())) {
                Some(&label) => joins.push((label, *m)),
                None => lost.push(n.as_str()),
            }
        }
        if lost.len() == wanted.len() {
            let why = "has no wire with that name inside the sheet";
            report("port-without-label", Severity::Error, why);
        } else if !lost.is_empty() {
            let why = format!("has no wire inside the sheet for {}", lost.join(", "));
            report("bus-member-missing", Severity::Error, &why);
        }
        let marked = p
            .sheets
            .get(&parent)
            .is_some_and(|s| s.no_connects.contains(&at));
        if !touched.contains(&outside) && !marked {
            report("unconnected-port", Severity::Warning, "is not connected");
        }
    }
    let mut dsu = Dsu::new(members.len());
    for (a, b) in joins {
        dsu.union(a, b);
    }
    harness_members_used(&buses, &members, &names, &mut dsu, &mut findings);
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
    let mut told = HashSet::new();
    for (sid, b, x, at) in on_bus {
        let (Some(bus), net) = (buses.get(&b), dsu.find(x)) else {
            continue;
        };
        if bus.members.iter().any(|m| dsu.find(m.1) == net) || !told.insert((b, net)) {
            continue;
        }
        let here = named.get(&net).and_then(|n| n.sheets.get(&sid));
        let (code, why) = match here.and_then(|n| n.first()) {
            Some(n) => (
                "bus-member-missing",
                match bus.members.iter().find(|m| bus.short(&m.0) == n) {
                    Some((full, _)) => {
                        format!("{n} touches {}; call it {full} to join it", bus.name)
                    }
                    None => format!(
                        "Bus {} has no member {n}; a net with that name touches it",
                        bus.name
                    ),
                },
            ),
            None => (
                "bus-plain-net",
                format!(
                    "Bus {} touches a net without a name; name it after a member",
                    bus.name
                ),
            ),
        };
        let mut both = vec![bus.item.clone()];
        both.extend(match members.get(x) {
            Some(Member::Pin(s, r)) => Some(Item::Symbol(*s, r.symbol)),
            Some(Member::Wire(s, w)) => Some(Item::Wire(*s, *w)),
            _ => None,
        });
        findings.push(finding(code, Severity::Error, why, Some(at), both));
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
