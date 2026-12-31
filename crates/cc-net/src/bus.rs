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
//! - A name that looks like a bus but cannot be read (`D[0..x]`, more than 256 members) is a plain name and `bus-name`.
//! - A bus shows up in `extract` as a net of its own, with its wires and without pins.
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// More than any real bus; a file must not make us create millions of nets.
const MAX: usize = 256;

/// The members if the name is that of a bus, in order. `Err`: it looks like one but cannot be read.
fn parse(name: &str) -> Result<Option<Vec<String>>, &'static str> {
    let name = name.trim();
    let mut out = Vec::new();
    if let Some(list) = name.strip_prefix('{') {
        let list = list.strip_suffix('}').ok_or("the closing } is missing")?;
        for item in list.split([' ', ',', '\t']).filter(|x| !x.is_empty()) {
            if item.contains(['{', '}']) {
                return Err("a group cannot hold another group");
            }
            match range(item)? {
                Some(all) => out.extend(all),
                None => out.push(item.to_owned()),
            }
            if out.len() > MAX {
                return Err("a bus has at most 256 members");
            }
        }
        if out.is_empty() {
            return Err("the group is empty");
        }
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
/// The names of the members if `name` is that of a bus, such as "D[0..7]" or "{SDA SCL}".
pub fn bus_members(name: &str) -> Option<Vec<String>> {
    // Called for every wire: most names are done here.
    if !name.contains(['[', '{']) {
        return None;
    }
    parse(name).ok().flatten()
}
/// Why a name that looks like a bus is not one.
pub(crate) fn fault(name: &str) -> Option<&'static str> {
    if !name.contains(['[', '{']) {
        return None;
    }
    parse(name).err()
}

/// A bus wire or bus port on a sheet.
pub(crate) struct Bus<'a> {
    pub name: &'a str,
    /// Member name and its place in the list of all members.
    pub members: Vec<(String, usize)>,
    pub port: bool,
    pub item: Item,
}
/// How the members of two buses that touch are joined.
pub(crate) fn pair(a: &Bus, b: &Bus) -> Result<Vec<(usize, usize)>, (&'static str, String)> {
    let by_name = |a: &Bus, b: &Bus| -> Vec<(usize, usize)> {
        let there: HashMap<&str, usize> = b.members.iter().map(|m| (m.0.as_str(), m.1)).collect();
        let of = |m: &(String, usize)| Some((m.1, *there.get(m.0.as_str())?));
        a.members.iter().filter_map(of).collect()
    };
    let joins = by_name(a, b);
    if joins.len() == a.members.len().min(b.members.len()) {
        return Ok(joins);
    }
    if !a.port && !b.port {
        let (small, large) = if a.members.len() <= b.members.len() {
            (a, b)
        } else {
            (b, a)
        };
        let has = |n: &String| large.members.iter().any(|m| m.0 == *n);
        let lost = small.members.iter().find(|m| !has(&m.0));
        return Err((
            "bus-member-missing",
            format!(
                "Bus {} touches bus {}, which has no member {}",
                small.name,
                large.name,
                lost.map_or("", |m| &m.0)
            ),
        ));
    }
    if a.members.len() == b.members.len() {
        return Ok(a
            .members
            .iter()
            .zip(&b.members)
            .map(|(x, y)| (x.1, y.1))
            .collect());
    }
    Err((
        "bus-width",
        format!(
            "Bus {} has {} members and bus {} has {}",
            a.name,
            a.members.len(),
            b.name,
            b.members.len()
        ),
    ))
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
