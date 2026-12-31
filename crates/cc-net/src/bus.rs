//! Buses. The name decides, there is no other kind of wire:
//!
//! - `D[0..7]` (also `D[7..0]`, `D[0..7]_N`) is a bus of D0 to D7; `{SDA SCL D[0..3]}` is a bus of the names in it.
//!   A wire or a sheet port with such a name is a bus. A wire without a name is never one, even if it touches a bus.
//! - A bus wire groups its members: each is a label on that sheet, so everything with the label `D3` there is on it.
//!   Two bus wires that share a member name share that member, touching or not.
//! - What touches a bus wire (by the rules that join wires) is not joined to all of it. A net joins the member it is
//!   named after, wherever on the net the name is. A sheet port named after a member joins that member. A net with
//!   another name is `bus-member-missing`, one without a name and a bare pin are `bus-plain-net`.
//! - Two bus wires that touch must be the same bus or a part of it, else `bus-member-missing`.
//! - A bus port joins its members to the labels of the same names inside its sheet. Outside, where it touches a bus
//!   wire or another bus port, members join by name if one side has all names of the other, else in order if both have
//!   as many (`A[0..3]` on `D[4..7]` joins A0 to D4), else `bus-width`.
//! - `Repeat(IN)` on a box of 4 channels is the bus port `IN[1..4]`, whose member n is the label IN of channel n.
//! - A harness is a list of different signals that the project knows by a name, such as SPI for `SCK MOSI MISO CS D[0..3]`.
//!   `FLASH{SPI}` is a bus of `FLASH.SCK`, `FLASH.MOSI`...; `{SPI}` is one of SCK, MOSI... and `{SPI IRQ}` one with IRQ
//!   too. A harness may hold others: `A{SPI}` in BOARD makes `X{BOARD}` hold `X.A.SCK`.
//! - Where a port with a harness is joined to another harness or bus, SCK joins SCK whatever is before the dot. Members
//!   are never joined by their order then: `harness-member-missing` says what one side does not have.
//! - A name that looks like a bus but cannot be read (`D[0..x]`, more than 256 members) is a plain name and `bus-name`.
//! - A bus shows up in `extract` as a net of its own, with its wires and without pins.
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// More than any real bus; a file must not make us create millions of nets.
const MAX: usize = 256;

/// The harnesses of a project: name and members.
pub type Harnesses = BTreeMap<String, String>;

/// The members if the name is that of a bus, in order. `Err`: it looks like one but cannot be read.
fn parse(all: &Harnesses, name: &str) -> Result<Option<Vec<String>>, &'static str> {
    let name = name.trim();
    let mut out = Vec::new();
    if let Some(list) = name.strip_prefix('{') {
        let list = list.strip_suffix('}').ok_or("the closing } is missing")?;
        for item in items(list) {
            match all.get(item) {
                Some(own) => members(all, own, 0, &mut out)?,
                None => member(all, item, 0, &mut out)?,
            }
        }
        if out.is_empty() {
            return Err("the group is empty");
        }
    } else if instance(name).is_some() {
        member(all, name, 0, &mut out)?;
    } else {
        match range(name)? {
            Some(all) => out = all,
            None => return Ok(None),
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|x| seen.insert(x.clone()));
    Ok(Some(out))
}
/// Is a harness in this bus name? Its signals are different things and never joined by their place in the list.
pub(crate) fn holds_harness(all: &Harnesses, name: &str) -> bool {
    let name = name.trim();
    let group = name.strip_prefix('{').and_then(|n| n.strip_suffix('}'));
    instance(name).is_some()
        || items(group.unwrap_or("")).any(|x| all.contains_key(x) || instance(x).is_some())
}
/// Harness names that a group in this bus name would mean; they are plain signals as long as there is no such harness.
pub fn group_items(name: &str) -> impl Iterator<Item = &str> {
    let group = name
        .trim()
        .strip_prefix('{')
        .and_then(|n| n.strip_suffix('}'));
    items(group.unwrap_or(""))
}
fn items(list: &str) -> impl Iterator<Item = &str> {
    list.split([' ', ',', '\t']).filter(|x| !x.is_empty())
}
/// `FLASH{SPI}`: the prefix and the harness. `~{CS}`, `V_{CC}` and `x^{2}` are how KiCad writes a bar and small letters.
fn instance(name: &str) -> Option<(&str, &str)> {
    let (head, own) = name.strip_suffix('}')?.split_once('{')?;
    let own = own.trim();
    let plain = head.is_empty() || head.ends_with(['~', '_', '^']);
    (!plain && !own.is_empty() && !own.contains(['{', '}', ' ', ','])).then_some((head, own))
}
/// The members of a harness.
fn members(
    all: &Harnesses,
    list: &str,
    depth: u8,
    out: &mut Vec<String>,
) -> Result<(), &'static str> {
    for item in items(list) {
        member(all, item, depth, out)?;
    }
    Ok(())
}
/// One name in a group or a harness: a signal, a range, or a harness inside with a prefix of its own.
fn member(
    all: &Harnesses,
    item: &str,
    depth: u8,
    out: &mut Vec<String>,
) -> Result<(), &'static str> {
    if let Some((head, own)) = instance(item) {
        if depth > 4 {
            return Err("the harnesses in it nest too deeply");
        }
        let own = all.get(own).ok_or("no harness has that name")?;
        let mut inner = Vec::new();
        members(all, own, depth + 1, &mut inner)?;
        // Without this, empty ones could be nested without end and never reach the limit.
        if inner.is_empty() {
            return Err("a harness in it is empty");
        }
        out.extend(inner.iter().map(|n| format!("{head}.{n}")));
    } else if item.contains(['{', '}']) && !item.contains("~{") {
        return Err("a group cannot hold another group");
    } else {
        match range(item)? {
            Some(all) => out.extend(all),
            None => out.push(item.to_owned()),
        }
    }
    if out.len() > MAX {
        return Err("a bus has at most 256 members");
    }
    Ok(())
}
/// The members a harness with this list would have, or why it cannot be one.
pub fn harness_members(all: &Harnesses, list: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    members(all, list, 0, &mut out)?;
    let mut seen = BTreeSet::new();
    if let Some(twice) = out.iter().find(|x| !seen.insert(x.as_str())) {
        return Err(format!("{twice} is in it twice"));
    }
    if out.is_empty() {
        return Err("it needs at least one member".into());
    }
    Ok(out)
}
fn range(name: &str) -> Result<Option<Vec<String>>, &'static str> {
    let parts = name.split_once('[').and_then(|(head, rest)| {
        let (inside, tail) = rest.split_once(']')?;
        Some((head, inside.split_once("..")?, tail))
    });
    let Some((head, (a, b), tail)) = parts else {
        return Ok(None);
    };
    let number = |t: &str| t.parse::<u32>().ok().filter(|n| n.to_string() == t);
    let (Some(a), Some(b)) = (number(a), number(b)) else {
        return Err("the range needs two whole numbers, such as [0..7]");
    };
    if head.is_empty() || tail.contains(['[', ']']) {
        return Err("it needs a name and one range, such as D[0..7]");
    }
    if a.abs_diff(b) as usize >= MAX {
        return Err("a bus has at most 256 members");
    }
    let one = |n: u32| format!("{head}{n}{tail}");
    Ok(Some(if a <= b {
        (a..=b).map(one).collect()
    } else {
        (b..=a).rev().map(one).collect()
    }))
}
/// The names of the members if `name` is that of a bus, such as "D[0..7]", "{SDA SCL}" or "FLASH{SPI}".
pub fn bus_members(all: &Harnesses, name: &str) -> Option<Vec<String>> {
    // Called for every wire: most names are done here.
    if !name.contains(['[', '{']) {
        return None;
    }
    parse(all, name).ok().flatten()
}
/// Why a name that looks like a bus is not one.
pub(crate) fn fault(all: &Harnesses, name: &str) -> Option<&'static str> {
    if !name.contains(['[', '{']) {
        return None;
    }
    parse(all, name).err()
}

/// A bus wire or bus port on a sheet.
pub(crate) struct Bus<'a> {
    pub name: &'a str,
    /// Member name and its place in the list of all members.
    pub members: Vec<(String, usize)>,
    pub port: bool,
    /// Its members come from a harness.
    pub harness: bool,
    pub item: Item,
}
impl Bus<'_> {
    /// `FLASH` for `FLASH{SPI}`: its members are called `FLASH.SCK`.
    pub fn prefix(&self) -> Option<&str> {
        instance(self.name.trim()).map(|x| x.0)
    }
    /// What a member is called in the harness.
    pub fn short<'b>(&self, member: &'b str) -> &'b str {
        let own = self.prefix().and_then(|p| member.strip_prefix(p));
        own.and_then(|n| n.strip_prefix('.')).unwrap_or(member)
    }
}
type Fault = (&'static str, Severity, String);
/// How the members of two buses that touch are joined, and what is wrong with that.
pub(crate) fn pair(a: &Bus, b: &Bus) -> (Vec<(usize, usize)>, Option<Fault>) {
    let by_name = |full: bool| -> Vec<(usize, usize)> {
        let of = |x: &Bus, n: &str| {
            if full {
                n.to_owned()
            } else {
                x.short(n).to_owned()
            }
        };
        let there: HashMap<String, usize> = b.members.iter().map(|m| (of(b, &m.0), m.1)).collect();
        let all = a.members.iter();
        all.filter_map(|m| Some((m.1, *there.get(&of(a, &m.0))?)))
            .collect()
    };
    let (small, large) = if a.members.len() <= b.members.len() {
        (a, b)
    } else {
        (b, a)
    };
    let joins = by_name(true);
    if joins.len() == small.members.len() {
        return (joins, None);
    }
    let port = a.port || b.port;
    if port && (a.harness || b.harness) {
        let joins = by_name(false);
        let lacks = |x: &Bus, y: &Bus| -> Vec<String> {
            let there: BTreeSet<&str> = y.members.iter().map(|m| y.short(&m.0)).collect();
            let own = x.members.iter().map(|m| x.short(&m.0));
            own.filter(|n| !there.contains(n))
                .map(str::to_owned)
                .collect()
        };
        let not = lacks(small, large);
        if joins.is_empty() || !not.is_empty() {
            let why = format!(
                "{} has no member {} of {}",
                large.name,
                not.join(", "),
                small.name
            );
            return (
                Vec::new(),
                Some(("harness-member-missing", Severity::Error, why)),
            );
        }
        let open = lacks(large, small);
        let why = || {
            format!(
                "{} leaves out {} of {}",
                small.name,
                open.join(", "),
                large.name
            )
        };
        let open = (!open.is_empty()).then(|| ("harness-member-missing", Severity::Warning, why()));
        return (joins, open);
    }
    if !port {
        let has = |n: &String| large.members.iter().any(|m| m.0 == *n);
        let lost = small.members.iter().find(|m| !has(&m.0));
        let why = format!(
            "Bus {} touches bus {}, which has no member {}",
            small.name,
            large.name,
            lost.map_or("", |m| &m.0)
        );
        return (
            Vec::new(),
            Some(("bus-member-missing", Severity::Error, why)),
        );
    }
    if a.members.len() == b.members.len() {
        let all = a.members.iter().zip(&b.members);
        return (all.map(|(x, y)| (x.1, y.1)).collect(), None);
    }
    let why = format!(
        "Bus {} has {} members and bus {} has {}",
        a.name,
        a.members.len(),
        b.name,
        b.members.len()
    );
    (Vec::new(), Some(("bus-width", Severity::Error, why)))
}

type Segs = Vec<(Pt, Pt, usize)>;
/// The points and pieces of wires on one sheet, each with the thing it belongs to.
#[derive(Default)]
pub(crate) struct Lines {
    pub points: Vec<(Pt, usize)>,
    pub segs: Segs,
}
/// Where a bus touches something: (bus, the other thing) and the first point.
pub(crate) fn touches(
    bus: &Lines,
    plain: &Lines,
    junctions: &[Pt],
) -> BTreeMap<(usize, usize), Pt> {
    let mut on: HashMap<Pt, BTreeSet<usize>> = HashMap::new();
    for (q, b) in &bus.points {
        on.entry(*q).or_default().insert(*b);
    }
    let points = plain.points.iter().chain(&bus.points).map(|q| q.0);
    crate::points_inside(
        points.chain(junctions.iter().copied()),
        &bus.segs,
        |q, b| {
            on.entry(q).or_default().insert(b);
        },
    );
    let mut other: BTreeMap<Pt, BTreeSet<usize>> = BTreeMap::new();
    for (q, m) in &plain.points {
        if on.contains_key(q) {
            other.entry(*q).or_default().insert(*m);
        }
    }
    // As with wires, a crossing alone is no contact: an end, a corner or a junction must be there.
    let marks: BTreeSet<Pt> = junctions.iter().copied().collect();
    let ends = bus.points.iter().map(|q| q.0);
    let spots = ends.chain(on.keys().copied().filter(|q| marks.contains(q)));
    crate::points_inside(spots, &plain.segs, |q, m| {
        other.entry(q).or_default().insert(m);
    });
    let mut out = BTreeMap::new();
    for (q, buses) in &on {
        for b in buses {
            let more = buses.iter().filter(|x| *x > b);
            for x in other.get(q).into_iter().flatten().chain(more) {
                let first = out.entry((*b, *x)).or_insert(*q);
                *first = (*first).min(*q);
            }
        }
    }
    out
}
