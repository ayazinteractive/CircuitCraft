//! The single owner of connectivity extraction.
mod board;
pub use board::{ratsnest, update_board};
use cc_geom::{place, strictly_inside};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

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
}

pub fn extract(p: &Project) -> (Vec<Net>, Vec<Finding>) {
    let mut findings = Vec::new();
    let mut members = Vec::new();
    // (member, name, is it a wire)
    let mut names: Vec<(usize, String, bool)> = Vec::new();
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
                    names.push((m, "0".into(), false));
                } else if is_port(part) {
                    names.push((m, part.name.clone(), false));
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
                names.push((m, n.trim().into(), true));
            }
            members.push(Member::Wire(sid, id));
        }
        let mut first: HashMap<Pt, usize> = HashMap::new();
        for &(q, m) in &points {
            joins.push((*first.entry(q).or_insert(m), m));
        }
        // shortcut: scans points x segments, needs a spatial index beyond ~10k wires per sheet
        for (&q, &m) in &first {
            for &(a, b, w) in &segs {
                if strictly_inside(q, a, b) {
                    joins.push((m, w));
                }
            }
        }
        for &j in &sheet.junctions {
            let mut on: Vec<usize> = first.get(&j).copied().into_iter().collect();
            on.extend(
                segs.iter()
                    .filter(|s| strictly_inside(j, s.0, s.1))
                    .map(|s| s.2),
            );
            joins.extend(on.windows(2).map(|w| (w[0], w[1])));
        }
    }
    // On the board a net is identified by its name, so pieces with the same name are one net.
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for (m, n, _) in &names {
        joins.push((*by_name.entry(n).or_insert(*m), *m));
    }
    let mut dsu = Dsu::new(members.len());
    for (a, b) in joins {
        dsu.union(a, b);
    }
    let mut named: BTreeMap<usize, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    for (m, n, wire) in names {
        used.insert(n.clone());
        let e = named.entry(dsu.find(m)).or_default();
        if wire { &mut e.0 } else { &mut e.1 }.insert(n);
    }
    let mut nets: BTreeMap<usize, Net> = BTreeMap::new();
    let mut next = 0;
    for (i, m) in members.into_iter().enumerate() {
        let root = dsu.find(i);
        let net = nets.entry(root).or_insert_with(|| {
            let (wires, ports) = named.remove(&root).unwrap_or_default();
            let ground = wires.contains("0") || ports.contains("0");
            let all: BTreeSet<_> = wires.union(&ports).cloned().collect();
            let name = if ground {
                "0".into()
            } else if let Some(n) = wires.first().or(ports.first()) {
                n.clone()
            } else {
                loop {
                    next += 1;
                    let n = format!("N{next:03}");
                    if !used.contains(&n) {
                        break n;
                    }
                }
            };
            if all.len() > 1 {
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
        }
    }
    (nets.into_values().collect(), findings)
}

pub fn erc(p: &Project) -> Vec<Finding> {
    let (nets, mut out) = extract(p);
    if p.sheets.values().any(|s| !s.symbols.is_empty()) && !nets.iter().any(|n| n.is_ground) {
        out.push(finding(
            "no-ground",
            Severity::Error,
            "Schematic has no ground; add a GND symbol".into(),
            None,
            vec![],
        ));
    }
    for net in &nets {
        let [(sid, r)] = net.pins.as_slice() else {
            continue;
        };
        let Some(sheet) = p.sheets.get(sid) else {
            continue;
        };
        let Some(s) = sheet.symbols.get(&r.symbol) else {
            continue;
        };
        let Some(pin) = p
            .parts
            .get(&s.part)
            .and_then(|q| q.pins.iter().find(|x| x.number == r.pin))
        else {
            continue;
        };
        let at = pin_at(s, pin);
        if pin.kind == PinKind::NoConnect || sheet.no_connects.contains(&at) {
            continue;
        }
        let (code, msg) = if net.wires.is_empty() {
            ("floating-pin", "is not connected")
        } else {
            ("single-pin-net", "is the only pin on its net")
        };
        out.push(finding(
            code,
            Severity::Warning,
            format!("{}.{} {msg}", s.designator, r.pin),
            Some(at),
            vec![Item::Symbol(*sid, r.symbol), Item::Net(net.name.clone())],
        ));
    }
    let mut seen: BTreeMap<&str, Vec<(Item, Pt)>> = BTreeMap::new();
    for (&sid, sheet) in &p.sheets {
        for (&id, s) in &sheet.symbols {
            let Some(part) = p.parts.get(&s.part) else {
                continue;
            };
            if is_port(part) {
                continue;
            }
            seen.entry(&s.designator)
                .or_default()
                .push((Item::Symbol(sid, id), s.at));
            let needs = s.spice_override.is_none()
                && part.spice.as_ref().is_some_and(|m| {
                    m.card.is_none() && "RCLVI".contains(m.element.to_ascii_uppercase())
                });
            let value = s.fields.get("value").or(part.fields.get("value"));
            if needs && value.is_none_or(|v| v.trim().is_empty()) {
                out.push(finding(
                    "missing-value",
                    Severity::Error,
                    format!("{}: value is missing", s.designator),
                    Some(s.at),
                    vec![Item::Symbol(sid, id)],
                ));
            }
        }
    }
    for (name, items) in seen.into_iter().filter(|(_, v)| v.len() > 1) {
        out.push(finding(
            "duplicate-designator",
            Severity::Error,
            format!("{name} is used {} times", items.len()),
            items.first().map(|i| i.1),
            items.into_iter().map(|i| i.0).collect(),
        ));
    }
    out
}

#[cfg(test)]
mod tests;
