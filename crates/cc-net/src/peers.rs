//! Net classes and rules name nets of the board. A net drawn on a sheet that is used several times is another net in
//! every use; here is which ones belong together, and what keeps classes and rules the same in all of them.
use crate::{Net, extract};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// More rules than this from one would only slow every check down.
const MAX_COPIES: usize = 4096;

/// One net, or the two of a pair.
type Names = Vec<NetName>;
#[derive(Clone, PartialEq, Eq, Hash)]
enum Mark {
    Pin(SymbolId, String),
    Wire(WireId),
}
struct Peers<'a> {
    nets: &'a [Net],
    by_name: HashMap<&'a NetName, usize>,
    uses: Vec<Use>,
    /// Of every use the place of the one it is on.
    above: Vec<Option<usize>>,
    /// The uses of each drawing that has several.
    same: BTreeMap<SheetId, Vec<usize>>,
    /// By the use it is on and the number of its box and channel there.
    child: HashMap<(usize, usize, u16), usize>,
    /// For every net something of it in each use it is in.
    touched: Vec<BTreeMap<usize, Mark>>,
    at: HashMap<(usize, Mark), usize>,
}
impl<'a> Peers<'a> {
    /// `nets` are those of `extract`.
    fn new(p: &Project, nets: &'a [Net]) -> Self {
        let uses = p.uses();
        let place: HashMap<SheetId, usize> =
            uses.iter().enumerate().map(|(i, u)| (u.id, i)).collect();
        let mut same: BTreeMap<SheetId, Vec<usize>> = BTreeMap::new();
        let mut child = HashMap::new();
        let mut above = Vec::new();
        let mut symbols: HashMap<SymbolId, SymbolId> = HashMap::new();
        let mut wires: HashMap<WireId, WireId> = HashMap::new();
        for (i, u) in uses.iter().enumerate() {
            same.entry(u.drawing).or_default().push(i);
            let up = u.parent.and_then(|(k, n)| Some((*place.get(&k)?, n)));
            above.push(up.map(|x| x.0));
            if let Some((up, n)) = up {
                child.insert((up, n, u.number), i);
            }
            if let Some(s) = p.sheets.get(&u.drawing) {
                symbols.extend(s.symbols.keys().map(|k| (u.symbol(*k), *k)));
                wires.extend(s.wires.keys().map(|k| (u.wire(*k), *k)));
            }
        }
        same.retain(|_, all| all.len() > 1);
        let mut touched = vec![BTreeMap::new(); nets.len()];
        let mut at = HashMap::new();
        for ((i, net), touched) in nets.iter().enumerate().zip(&mut touched) {
            let pins = net.pins.iter().filter_map(|(s, r)| {
                let own = symbols.get(&r.symbol)?;
                Some((s, Mark::Pin(*own, r.pin.clone())))
            });
            let wires = net
                .wires
                .iter()
                .filter_map(|(s, w)| Some((s, Mark::Wire(*wires.get(w)?))));
            for (s, mark) in pins.chain(wires) {
                if let Some(u) = place.get(s) {
                    touched.entry(*u).or_insert_with(|| mark.clone());
                    at.insert((*u, mark), i);
                }
            }
        }
        let by_name = nets.iter().enumerate().map(|(i, n)| (&n.name, i)).collect();
        Peers {
            nets,
            by_name,
            uses,
            above,
            same,
            child,
            touched,
            at,
        }
    }
    /// The use itself and those it is in.
    fn way(&self, u: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(u), |i| self.above.get(*i).copied().flatten())
    }
    /// Is the net one of this use alone: inside it, or a repeated port that leads out of it?
    fn owns(&self, u: usize, net: usize) -> bool {
        let touched = &self.touched[net];
        let own = &self.uses[u];
        let mut inside = false;
        for t in touched.keys() {
            if self.way(*t).any(|i| i == u) {
                inside = true;
            } else if own.number == 0
                || self
                    .way(*t)
                    .any(|i| self.uses[i].parent == own.parent && i != u)
            {
                return false;
            }
        }
        inside
    }
    /// The net that is in the use `to` what this one is in the use `from`.
    fn moved(&self, from: usize, to: usize, net: usize) -> Option<usize> {
        self.there(from, to, net).filter(|n| self.owns(to, *n))
    }
    /// The same, also for a net that reaches out of the use.
    fn there(&self, from: usize, to: usize, net: usize) -> Option<usize> {
        let touched = self.touched[net].iter();
        let (here, mark, steps) = touched
            .filter_map(|(t, mark)| {
                let steps = self.way(*t).position(|i| i == from)?;
                Some((*t, mark, steps))
            })
            .next()?;
        let mut way: Vec<usize> = self.way(here).take(steps).collect();
        way.reverse();
        let mut there = to;
        for i in way {
            let u = &self.uses[i];
            there = *self.child.get(&(there, u.parent?.1, u.number))?;
        }
        self.at.get(&(there, mark.clone())).copied()
    }
    /// The same nets in the next channel after `from` that has them.
    fn next(&self, from: usize, nets: &[usize]) -> Option<Vec<usize>> {
        let same = self.same.get(&self.uses[from].drawing)?;
        let owned: Vec<bool> = nets.iter().map(|n| self.owns(from, *n)).collect();
        // A rule between two channels is about these two.
        let elsewhere = |(n, own): (&usize, &bool)| {
            let first = self.touched[*n].keys().next();
            !own && first
                .is_some_and(|t| self.way(*t).any(|i| same.contains(&i) && self.owns(i, *n)))
        };
        if !owned.contains(&true) || nets.iter().zip(&owned).any(elsewhere) {
            return None;
        }
        let here = same.iter().position(|i| *i == from)?;
        let (before, after) = same.split_at(here);
        after.iter().skip(1).chain(before).find_map(|to| {
            let all = nets.iter().zip(&owned);
            all.map(|(n, own)| {
                if *own {
                    self.moved(from, *to, *n)
                } else {
                    Some(*n)
                }
            })
            .collect()
        })
    }
    /// Nets outside that go into the other uses of a sheet where this one goes into one of them, such as VIN2 for VIN1.
    /// Whether they are alike is for the user to say: a class does not follow them.
    fn outer(&self, net: usize) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        if self.nets[net].is_ground {
            return out;
        }
        for t in self.touched[net].keys() {
            for from in self.way(*t) {
                let Some(same) = self.same.get(&self.uses[from].drawing) else {
                    continue;
                };
                let others = same.iter().filter(|to| **to != from);
                out.extend(others.filter_map(|to| self.there(from, *to, net)));
            }
        }
        out.retain(|n| *n != net && !self.nets[*n].is_ground);
        out
    }
    /// These nets and the same ones of every other channel; `None` when there are too many.
    fn all(&self, names: &[NetName]) -> Option<BTreeSet<Names>> {
        let start: Option<Vec<usize>> =
            names.iter().map(|n| self.by_name.get(n).copied()).collect();
        let Some(start) = start else {
            return Some([names.to_vec()].into());
        };
        let mut seen: BTreeSet<Vec<usize>> = [start.clone()].into();
        let mut open = vec![start];
        while let Some(nets) = open.pop() {
            let from: BTreeSet<usize> = nets
                .iter()
                .flat_map(|n| self.touched[*n].keys())
                .flat_map(|t| self.way(*t))
                .filter(|i| self.same.contains_key(&self.uses[*i].drawing))
                .collect();
            for u in from {
                if let Some(new) = self.next(u, &nets)
                    && seen.insert(new.clone())
                {
                    open.push(new);
                }
            }
            if seen.len() > MAX_COPIES {
                return None;
            }
        }
        let name = |i: &usize| self.nets[*i].name.clone();
        Some(seen.iter().map(|x| x.iter().map(name).collect()).collect())
    }
    /// "CH/HV" as it was before CH had channels, for a net that was never on the board.
    fn rename(&self, p: &Project, n: &mut NetName) {
        if self.by_name.contains_key(n) {
            return;
        }
        let Some((sheet, label)) = n.0.split_once('/') else {
            return;
        };
        let new = self.same.iter().find_map(|(drawing, all)| {
            (p.sheets.get(drawing)?.name.trim() == sheet).then_some(())?;
            let first = self.uses.get(*all.first()?)?;
            Some(NetName(format!("{}/{label}", first.name)))
        });
        if let Some(new) = new.filter(|x| self.by_name.contains_key(x)) {
            *n = new;
        }
    }
}

fn names_of(s: &Scope) -> Names {
    match s {
        Scope::Net(n) => vec![n.clone()],
        Scope::Pair(a, b) => vec![a.clone(), b.clone()],
        Scope::All | Scope::Area(_) => Vec::new(),
    }
}
fn scope_of(names: &[NetName]) -> Option<Scope> {
    match names {
        [n] => Some(Scope::Net(n.clone())),
        [a, b] => Some(Scope::Pair(a.clone(), b.clone())),
        _ => None,
    }
}
fn sorted(mut names: Names) -> Names {
    names.sort();
    names
}
fn text(names: &[NetName]) -> String {
    let all: Vec<&str> = names.iter().map(|n| n.0.as_str()).collect();
    all.join(" - ")
}
/// The first few, so 64 channels do not fill the page.
fn listed(all: &[String]) -> String {
    let (first, rest) = all.split_at(all.len().min(6));
    let more = match rest.len() {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    format!("{}{more}", first.join(", "))
}
/// What else a class or rule for these nets has to name to hold in every channel. Each entry is one net, or a pair.
pub fn other_channels(p: &Project, scopes: &[Vec<NetName>]) -> Vec<Vec<NetName>> {
    if !p.has_channels() || scopes.is_empty() {
        return Vec::new();
    }
    let nets = extract(p).0;
    let peers = Peers::new(p, &nets);
    let mut done: HashSet<Names> = scopes.iter().cloned().map(sorted).collect();
    let mut out = Vec::new();
    for names in scopes {
        // One that was found through another scope has the same peers.
        for x in peers.all(names).into_iter().flatten() {
            if done.insert(sorted(x.clone())) {
                out.push(x);
            }
        }
        for net in names.iter().filter_map(|n| peers.by_name.get(n)) {
            for n in peers.outer(*net) {
                let n = vec![nets[n].name.clone()];
                if names.len() == 1 && done.insert(n.clone()) {
                    out.push(n);
                }
            }
        }
    }
    out
}

/// Classes and rules let go of the nets of channels that are gone.
pub(crate) fn forget(p: &mut Project, gone: &BTreeSet<NetName>, log: &mut Vec<String>) {
    if gone.is_empty() {
        return;
    }
    for c in p.classes.values_mut() {
        let lost = c.nets.extract_if(.., |n| gone.contains(n)).map(|n| n.0);
        let lost: Vec<String> = lost.collect();
        if !lost.is_empty() {
            log.push(format!(
                "Net class {} let go of {}: that channel is gone",
                c.name,
                listed(&lost)
            ));
        }
    }
    p.rules.retain(|_, r| {
        let lost = names_of(&r.scope).iter().any(|n| gone.contains(n));
        if lost {
            log.push(format!("Rule {} removed: its channel is gone", r.name));
        }
        !lost
    });
}

/// A class or rule that held a net in every channel the board had holds it in the new ones too. One that was given to
/// some channels only stays with them. `old`: the nets, by their new names, that pads were on before.
pub(crate) fn follow(
    p: &mut Project,
    nets: &[Net],
    old: &BTreeSet<NetName>,
    log: &mut Vec<String>,
) {
    let named = |r: &Rule| matches!(r.scope, Scope::Net(_) | Scope::Pair(..));
    let used = p.classes.values().any(|c| !c.nets.is_empty()) || p.rules.values().any(named);
    if !used || !p.has_channels() {
        return;
    }
    let peers = Peers::new(p, nets);
    let mut classes = std::mem::take(&mut p.classes);
    let mut rules = std::mem::take(&mut p.rules);
    let known = |x: &Names| x.iter().all(|n| old.contains(n));
    for c in classes.values_mut() {
        c.nets.iter_mut().for_each(|n| peers.rename(p, n));
        let mut held: BTreeSet<NetName> = BTreeSet::new();
        c.nets.retain(|n| held.insert(n.clone()));
        let mut done: BTreeSet<NetName> = BTreeSet::new();
        let mut new: Vec<NetName> = Vec::new();
        for n in &c.nets {
            if done.contains(n) {
                continue;
            }
            // One net has at most one peer in each of 1000 uses, so there is always an answer.
            let all = peers.all(std::slice::from_ref(n)).unwrap_or_default();
            if all.iter().all(|x| !known(x) || held.contains(&x[0])) {
                new.extend(all.iter().flatten().filter(|x| !held.contains(*x)).cloned());
            }
            done.extend(all.into_iter().flatten());
        }
        if !new.is_empty() {
            let shown: Vec<String> = new.iter().map(|n| n.0.clone()).collect();
            log.push(format!(
                "Net class {} now also holds {}: the same net in other channels",
                c.name,
                listed(&shown)
            ));
            c.nets.extend(new);
        }
    }
    for r in rules.values_mut() {
        match &mut r.scope {
            Scope::Net(n) => peers.rename(p, n),
            Scope::Pair(a, b) => {
                peers.rename(p, a);
                peers.rename(p, b);
            }
            Scope::All | Scope::Area(_) => {}
        }
    }
    let key = |l: &Limits, names: Names| (format!("{l:?}"), sorted(names));
    let mut held: HashSet<(String, Names)> = (rules.values())
        .map(|r| key(&r.limits, names_of(&r.scope)))
        .collect();
    let mut taken: HashSet<String> = rules.values().map(|r| r.name.to_lowercase()).collect();
    let mut done: HashSet<(String, Names)> = HashSet::new();
    let mut new: Vec<Rule> = Vec::new();
    for r in rules.values() {
        let names = names_of(&r.scope);
        if names.is_empty() || done.contains(&key(&r.limits, names.clone())) {
            continue;
        }
        let Some(all) = peers.all(&names) else {
            log.push(format!(
                "Rule {} would need more than {MAX_COPIES} copies for the other channels; use a net class",
                r.name
            ));
            continue;
        };
        let holds = |x: &Names| held.contains(&key(&r.limits, x.clone()));
        let every = all.iter().all(|x| !known(x) || holds(x));
        let mut shown = Vec::new();
        for x in &all {
            if !every || holds(x) {
                continue;
            }
            let Some(scope) = scope_of(x) else { continue };
            let name = format!("{} {}", r.name, text(x));
            new.push(Rule {
                name: crate::unique_name(&name, &mut taken),
                scope,
                limits: r.limits.clone(),
            });
            shown.push(text(x));
        }
        if !shown.is_empty() {
            log.push(format!(
                "Rule {} was copied for {}: the same in other channels",
                r.name,
                listed(&shown)
            ));
        }
        done.extend(all.iter().map(|x| key(&r.limits, x.clone())));
        held.extend(all.into_iter().filter(|_| every).map(|x| key(&r.limits, x)));
    }
    rules.extend(new.into_iter().map(|r| (RuleId::new(), r)));
    (p.classes, p.rules) = (classes, rules);
}
