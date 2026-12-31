//! Custom rules (`.kicad_dru`): design rules for an area, one net or two nets.
//!
//! KiCad takes the last rule that fits both items. Ours asks each item for its value (its net, then its class, then the
//! area it is in, then the board) and keeps the larger one. So the clearances are written from the smallest to the
//! largest, each for the items that take their value from there.
use crate::import::{Log, matches};
use crate::sexp::{self, S};
use crate::{ZONE_FREE, layer_name, pts, q};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// The area rules with a name that is unique and safe inside a condition.
pub(crate) fn areas(p: &Project) -> Vec<(&Rule, String, &[Pt])> {
    let mut taken = BTreeSet::new();
    let mut out = Vec::new();
    for r in p.rules.values() {
        let Scope::Area(ring) = &r.scope else {
            continue;
        };
        if ring.len() < 3 {
            continue;
        }
        let safe = |c: char| c.is_control() || "'\"\\*?".contains(c);
        let name = r.name.replace(safe, "_");
        let base = Some(name.trim()).filter(|n| !n.is_empty());
        let name = unique(base.unwrap_or("Area"), &mut taken);
        out.push((r, name, &ring[..]));
    }
    out
}
fn unique(base: &str, taken: &mut BTreeSet<String>) -> String {
    let mut name = base.to_string();
    let mut k = 1;
    while !taken.insert(name.clone()) {
        k += 1;
        name = format!("{base} {k}");
    }
    name
}
/// The areas as KiCad's rule areas, which ban nothing.
pub(crate) fn write_areas(p: &Project, copper: &BTreeSet<LayerId>) -> Result<String, String> {
    let layers: Vec<String> = copper
        .iter()
        .map(|l| layer_name(*l).map(|n| q(&n)))
        .collect::<Result<_, _>>()?;
    let mut o = String::new();
    for (_, name, ring) in areas(p) {
        let _ = writeln!(
            o,
            "(zone (net 0) (net_name \"\") (layers {}) (name {}) (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) {ZONE_FREE} (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon {}))",
            layers.join(" "),
            q(&name),
            pts(ring)
        );
    }
    Ok(o)
}

/// What an item is asked, with `{}` for the item. A quote cannot be written, `?` stands for any character.
fn test(kind: &str, name: &str) -> String {
    let name = name.replace(['\'', '"', '\\'], "?");
    match kind {
        "area" => format!("{{}}.intersectsArea('{name}')"),
        kind => format!("{{}}.{kind} == '{name}'"),
    }
}
fn but_not(list: &[String]) -> String {
    list.iter().map(|t| format!(" && !({t})")).collect()
}
fn mm(v: Nm) -> String {
    format!("{}mm", v.to_mm())
}
const MARK: &str = "# Made by CircuitCraft ";
/// Changes with every character, so a file that somebody has edited is known.
fn sum(text: &str) -> u64 {
    let next = |h: u64, b: u8| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    text.bytes().fold(0xcbf2_9ce4_8422_2325, next)
}
/// Is it a file of `write_rules` that nobody has changed?
pub fn own_rules(text: &str) -> bool {
    let rest = text.strip_prefix(MARK).and_then(|t| t.split_once('\n'));
    rest.is_some_and(|(n, body)| n == format!("{:016x}", sum(body)))
}
/// The whole `.kicad_dru`. `base` are the limits of the board with the defaults filled in.
pub fn write_rules(p: &Project, base: &Limits) -> String {
    let body = body(p, base);
    format!("{MARK}{:016x}\n{body}", sum(&body))
}
fn body(p: &Project, base: &Limits) -> String {
    let mut out = String::from("(version 1)\n");
    let mut rule = |name: &str, what: &str, condition: &str, constraints: String| {
        let _ = write!(out, "(rule {}", q(&format!("{name}: {what}")));
        if !condition.is_empty() {
            let _ = write!(out, "\n  (condition {})", q(condition));
        }
        let _ = writeln!(out, "\n  {constraints})");
    };
    let areas = areas(p);
    let mut nets: Vec<(&str, &NetName, Limits)> = Vec::new();
    let mut pairs: Vec<(&str, &NetName, &NetName, &Limits)> = Vec::new();
    for r in p.rules.values() {
        match &r.scope {
            // The first rule of a net wins, field by field.
            Scope::Net(n) => match nets.iter_mut().find(|x| x.1 == n) {
                Some(had) => had.2 = over(&r.limits, &had.2),
                None => nets.push((&r.name, n, r.limits.clone())),
            },
            Scope::Pair(a, b) => pairs.push((&r.name, a, b, &r.limits)),
            _ => {}
        }
    }
    // The first one wins here, the last one there.
    pairs.reverse();
    let classes: Vec<(&str, &[NetName], Limits)> = p
        .classes
        .values()
        .filter(|c| !c.nets.is_empty())
        .map(|c| (&c.name[..], &c.nets[..], c.firm()))
        .collect();

    let special = areas.iter().any(|a| a.0.limits.clearance.is_some())
        || nets.iter().any(|n| n.2.clearance.is_some())
        || pairs.iter().any(|n| n.3.clearance.is_some());
    if special {
        let of_net = |n: &NetName| test("NetName", &n.0);
        let own: Vec<_> = nets.iter().filter(|n| n.2.clearance.is_some()).collect();
        let grouped = classes.iter().filter(|c| c.2.clearance.is_some());
        let mut guard: Vec<String> = own.iter().map(|n| of_net(n.1)).collect();
        let mut list: Vec<(Nm, &str, String)> = Vec::new();
        for n in &own {
            list.extend(n.2.clearance.map(|v| (v, n.0, of_net(n.1))));
        }
        for c in grouped {
            let mine = own.iter().filter(|n| c.1.contains(n.1));
            let mine: Vec<String> = mine.map(|n| of_net(n.1)).collect();
            let class = test("NetClass", c.0);
            let who = format!("{class}{}", but_not(&mine));
            list.extend(c.2.clearance.map(|v| (v, c.0, who)));
            guard.push(class);
        }
        // A pour is as large as the board; the other item says where the gap is.
        let zone = "{}.Type != 'Zone'";
        let mut outside = guard.clone();
        for (r, name, _) in &areas {
            if let Some(v) = r.limits.clearance {
                let here = test("area", name);
                let who = format!("{zone} && {here}{}", but_not(&guard));
                list.push((v, name, who));
                outside.push(here);
            }
        }
        let who = format!("{zone}{}", but_not(&outside));
        list.extend(base.clearance.map(|v| (v, "Board", who)));
        list.sort_by_key(|x| x.0);
        for (v, name, who) in list {
            let both = format!(
                "({}) || ({})",
                who.replace("{}", "A"),
                who.replace("{}", "B")
            );
            let limit = format!("(constraint clearance (min {}))", mm(v));
            rule(name, "clearance", &both, limit);
        }
        for (name, a, b, l) in &pairs {
            if let Some(v) = l.clearance {
                let limit = format!("(constraint clearance (min {}))", mm(v));
                rule(name, "clearance", &two(a, b), limit);
            }
        }
    }

    // One item has these, so the order is all that counts.
    let mut one: Vec<(&str, String, &Limits)> = vec![("Board", String::new(), base)];
    let mut inside: Vec<_> = areas.iter().collect();
    inside.sort_by_key(|a| (a.0.limits.width.map(|w| w.0), a.0.limits.via));
    for (r, name, _) in inside {
        one.push((name, test("area", name), &r.limits));
    }
    for c in &classes {
        one.push((c.0, test("NetClass", c.0), &c.2));
    }
    for (name, n, l) in &nets {
        one.push((name, test("NetName", &n.0), l));
    }
    for (name, who, l) in &one {
        let who = who.replace("{}", "A");
        let via = match who.is_empty() {
            true => "A.Type == 'Via'".to_string(),
            false => format!("A.Type == 'Via' && {who}"),
        };
        if let Some((min, best, max)) = l.width {
            let (min, best, max) = (mm(min), mm(best), mm(max));
            let limit = format!("(constraint track_width (min {min}) (opt {best}) (max {max}))");
            rule(name, "track width", &who, limit);
        }
        if let Some((size, drill)) = l.via {
            let limit = format!("(constraint via_diameter (min {}))", mm(size));
            rule(name, "via size", &who, limit);
            let limit = format!("(constraint hole_size (min {}))", mm(drill));
            rule(name, "via hole", &via, limit);
        }
        if let Some(v) = l.annular {
            let limit = format!("(constraint annular_width (min {}))", mm(v));
            rule(name, "annular ring", &who, limit);
        }
        // Not checked in areas.
        if let Some(w) = l.length.filter(|_| !who.contains("Area(")) {
            rule(name, "length", &who, length(w));
        }
    }
    for (name, a, b, l) in &pairs {
        if let Some(v) = l.pair_gap {
            let limit = format!("(constraint diff_pair_gap (opt {}))", mm(v));
            rule(name, "pair gap", &two(a, b), limit);
        }
        if let Some(w) = l.length {
            let one = |n: &NetName| test("NetName", &n.0).replace("{}", "A");
            let who = format!("{} || {}", one(a), one(b));
            rule(name, "pair length", &who, length(w));
        }
    }
    out
}
fn length((min, max): (Nm, Nm)) -> String {
    format!("(constraint length (min {}) (max {}))", mm(min), mm(max))
}
fn two(a: &NetName, b: &NetName) -> String {
    let is = |x: &str, n: &NetName| test("NetName", &n.0).replace("{}", x);
    format!(
        "({} && {}) || ({} && {})",
        is("A", a),
        is("B", b),
        is("A", b),
        is("B", a)
    )
}
/// `new` where it is set.
fn over(old: &Limits, new: &Limits) -> Limits {
    Limits {
        clearance: new.clearance.or(old.clearance),
        width: new.width.or(old.width),
        via: new.via.or(old.via),
        annular: new.annular.or(old.annular),
        pair_gap: new.pair_gap.or(old.pair_gap),
        length: new.length.or(old.length),
        mask: new.mask.or(old.mask),
    }
}

/// A rule area or a pour with a name; `free`: it bans nothing, so it is only there for the rules.
pub(crate) struct Named {
    pub name: String,
    pub ring: Vec<Pt>,
    pub free: bool,
    /// Not on every copper layer.
    pub partly: bool,
}

/// In the order in which our own rules win.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum To {
    All,
    Area(String),
    Class(String),
    Net(String),
    Pair(String, String),
    /// `A.Type`; no scope of its own.
    Type(String),
}
impl To {
    fn rank(&self) -> u8 {
        match self {
            To::All => 0,
            To::Area(_) => 1,
            To::Class(_) => 2,
            To::Net(_) => 3,
            To::Pair(..) => 4,
            To::Type(_) => 5,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Test {
    second: bool,
    yes: bool,
    what: To,
}
/// Alternatives, each a list of tests that must all hold.
type Any = Vec<Vec<Test>>;
const NOT_KNOWN: &str = "its condition has no counterpart here";
const MOST: usize = 2000;

struct Reader<'a> {
    rest: &'a str,
    depth: usize,
}
impl<'a> Reader<'a> {
    fn eat(&mut self, word: &str) -> bool {
        self.rest = self.rest.trim_start();
        let left = self.rest.strip_prefix(word);
        self.rest = left.unwrap_or(self.rest);
        left.is_some()
    }
    fn word(&mut self) -> &'a str {
        self.rest = self.rest.trim_start();
        let end = |c: char| !(c.is_alphanumeric() || "._".contains(c));
        let (w, rest) = self
            .rest
            .split_at(self.rest.find(end).unwrap_or(self.rest.len()));
        self.rest = rest;
        w
    }
    fn string(&mut self) -> Option<&'a str> {
        let quote = if self.eat("'") {
            '\''
        } else if self.eat("\"") {
            '"'
        } else {
            return None;
        };
        let (s, rest) = self.rest.split_once(quote)?;
        self.rest = rest;
        Some(s)
    }
    /// `no`: the opposite is wanted.
    fn any(&mut self, no: bool) -> Option<Any> {
        let mut all = self.all(no)?;
        while self.eat("||") {
            let next = self.all(no)?;
            all = if no {
                both(all, next)?
            } else {
                either(all, next)?
            };
        }
        Some(all)
    }
    fn all(&mut self, no: bool) -> Option<Any> {
        let mut all = self.one(no)?;
        while self.eat("&&") {
            let next = self.one(no)?;
            all = if no {
                either(all, next)?
            } else {
                both(all, next)?
            };
        }
        Some(all)
    }
    fn one(&mut self, no: bool) -> Option<Any> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let out = if self.eat("!") {
            self.one(!no)?
        } else if self.eat("(") {
            let v = self.any(no)?;
            self.eat(")").then_some(v)?
        } else {
            self.test(no)?
        };
        self.depth -= 1;
        Some(out)
    }
    fn test(&mut self, no: bool) -> Option<Any> {
        let (side, what) = self.word().split_once('.')?;
        let second = match side {
            "A" => false,
            "B" => true,
            _ => return None,
        };
        let (yes, name) = if what.starts_with("Net") || what == "Type" {
            let yes = self.eat("==");
            (yes || self.eat("!=").then_some(false)?, self.string()?)
        } else {
            let name = self.eat("(").then(|| self.string())??;
            (self.eat(")").then_some(true)?, name)
        };
        let name = name.to_string();
        let what = match what.to_ascii_lowercase().as_str() {
            "netname" => To::Net(name),
            "netclass" | "hasnetclass" | "hasexactnetclass" if name == "Default" => return None,
            "netclass" | "hasnetclass" | "hasexactnetclass" => To::Class(name),
            "type" => To::Type(name),
            "insidearea" | "intersectsarea" | "enclosedbyarea" => To::Area(name),
            _ => return None,
        };
        let yes = yes != no;
        Some(vec![vec![Test { second, yes, what }]])
    }
}
fn either(mut a: Any, b: Any) -> Option<Any> {
    a.extend(b);
    (a.iter().map(Vec::len).sum::<usize>() <= MOST).then_some(a)
}
fn both(a: Any, b: Any) -> Option<Any> {
    let size = |v: &Any| v.iter().map(Vec::len).sum::<usize>().max(1);
    if a.len() * size(&b) + b.len() * size(&a) > 2 * MOST {
        return None;
    }
    let joined = |x: &Vec<Test>| {
        let x = x.clone();
        b.iter().map(move |y| [&x[..], y].concat())
    };
    Some(a.iter().flat_map(joined).collect())
}
/// What the condition is about, if our model can say the same. `types`: the kinds of items the limit is for anyway.
/// The flag tells whether nets and classes with values of their own are left out.
fn scopes(condition: &str, types: &[&str]) -> Option<Vec<(To, bool)>> {
    if condition.trim().is_empty() {
        return Some(vec![(To::All, true)]);
    }
    let mut r = Reader {
        rest: condition,
        depth: 0,
    };
    let any = r.any(false)?;
    if !r.rest.trim().is_empty() {
        return None;
    }
    let mut out: Vec<(To, bool)> = Vec::new();
    for term in any {
        let mut yes: Vec<(bool, To)> = Vec::new();
        let mut no = Vec::new();
        for t in term {
            match (t.what, t.yes) {
                (To::Type(t), true) if types.contains(&t.as_str()) => {}
                (To::Type(t), false) if t == "Zone" => {}
                (To::Type(_), _) => return None,
                (what, true) => yes.push((t.second, what)),
                (what, false) => no.push(what),
            }
        }
        yes.sort();
        yes.dedup();
        let to = match &yes[..] {
            [] => To::All,
            [(_, one)] => one.clone(),
            [(false, To::Net(a)), (true, To::Net(b))] => {
                To::Pair(a.min(b).clone(), a.max(b).clone())
            }
            [(false, To::Area(a)), (true, To::Area(b))] if a == b => To::Area(a.clone()),
            _ => return None,
        };
        // What it leaves out must be what wins over it here anyway.
        if no.iter().any(|g| g.rank() <= to.rank()) {
            return None;
        }
        let guarded = to == To::All || !no.is_empty();
        if !out.iter().any(|x| x.0 == to) {
            out.push((to, guarded));
        }
    }
    Some(out)
}

/// "0.2mm", "8mil", "0.01in"; a number alone is taken as mm.
fn length_of(s: &str) -> Option<Nm> {
    let at = s.find(|c: char| c.is_ascii_alphabetic() || c == '"');
    let (n, unit) = s.split_at(at.unwrap_or(s.len()));
    let unit = match unit.trim() {
        "" | "mm" => 1.0,
        "um" => 1e-3,
        "mil" | "mils" => 0.0254,
        "in" | "\"" => 25.4,
        _ => return None,
    };
    let v = n.trim().parse::<f64>().ok()? * unit;
    (0.0..1e4).contains(&v).then(|| Nm::mm(v))
}
/// A rule in the making; a via needs both of its sizes.
#[derive(Default)]
struct Made {
    name: String,
    limits: Limits,
    size: Option<Nm>,
    drill: Option<Nm>,
    /// The width has a smallest value.
    least: bool,
    /// One of its ends is not given.
    open: bool,
}
impl Made {
    fn set(&mut self, c: &S) -> Option<()> {
        // `(min 0.2mm)`, also `(min 0.2 mm)`.
        let get = |k: &str| {
            let v = c.get(k)?;
            length_of(&format!("{}{}", v.arg(1), v.arg(2)))
        };
        let (min, opt, max) = (get("min"), get("opt"), get("max"));
        let l = &mut self.limits;
        match c.arg(1) {
            "clearance" => l.clearance = Some(min?),
            "track_width" => {
                self.least = min.is_some();
                self.open = min.and(max).is_none();
                let low = min.unwrap_or(Nm(1)).max(Nm(1));
                let high = max.unwrap_or(Nm::mm(100.0)).max(low);
                l.width = Some((low, opt.unwrap_or(low).clamp(low, high), high));
            }
            "via_diameter" => self.size = Some(min?),
            "hole_size" => self.drill = Some(min?),
            "annular_width" => l.annular = Some(min?),
            "diff_pair_gap" => l.pair_gap = Some(opt.or(min).filter(|v| v.0 > 0)?),
            "length" => {
                let low = min.unwrap_or_default();
                l.length = Some((low, max.unwrap_or(Nm::mm(9999.0)).max(low)));
            }
            _ => return None,
        }
        Some(())
    }
}
/// Reads the file into the rules and the classes. `names`: every name each net goes by. Returns which areas are in use.
pub(crate) fn read_rules(
    text: &str,
    p: &mut Project,
    areas: &[Named],
    names: &BTreeMap<String, Vec<String>>,
    log: &mut Log,
) -> BTreeSet<usize> {
    let mut used = BTreeSet::new();
    let lines = text.lines().filter(|l| !l.trim_start().starts_with('#'));
    let whole = format!("(rules {}\n)", lines.collect::<Vec<_>>().join("\n"));
    let root = match sexp::parse(&whole) {
        Ok(r) => r,
        Err(e) => {
            log.note("custom rules (.kicad_dru) cannot be read", &e);
            return used;
        }
    };
    let mut made: Vec<(To, Made)> = Vec::new();
    for r in root.all("rule") {
        let name = r.arg(1);
        let mut skip = |why: &str| log.note(&format!("custom rule is not imported, {why}"), name);
        if r.get("layer").is_some() {
            skip("rules for one layer have no counterpart here");
            continue;
        }
        if r.get("severity").is_some_and(|s| s.arg(1) == "ignore") {
            skip("it switches a check off");
            continue;
        }
        let condition = r.get("condition").map_or("", |c| c.arg(1));
        let mut notes = BTreeSet::new();
        for c in r.all("constraint") {
            let kind = c.arg(1);
            let types: &[&str] = match kind {
                "track_width" | "length" => &["Track", "Arc"],
                "via_diameter" | "hole_size" => &["Via"],
                _ => &[],
            };
            // Without this a limit for every hole would become one for the vias.
            if kind == "hole_size" && !condition.contains("Via") {
                skip("a hole limit for more than the vias has no counterpart here");
                continue;
            }
            let Some(list) = scopes(condition, types) else {
                skip(NOT_KNOWN);
                continue;
            };
            for (to, guarded) in list {
                let fits = match kind {
                    "diff_pair_gap" => matches!(to, To::Pair(..)),
                    "clearance" => true,
                    "length" => !matches!(to, To::Area(_) | To::Pair(..)),
                    _ => !matches!(to, To::Pair(..)),
                };
                if !fits {
                    skip(NOT_KNOWN);
                    continue;
                }
                let area = matches!(to, To::Area(_));
                let i = made.iter().position(|m| m.0 == to).unwrap_or_else(|| {
                    made.push((to, Made::default()));
                    made.len() - 1
                });
                let m = &mut made[i].1;
                if m.name.is_empty() {
                    let what = [
                        "clearance",
                        "track width",
                        "via size",
                        "via hole",
                        "annular ring",
                        "length",
                        "pair gap",
                        "pair length",
                    ];
                    let own = name.rsplit_once(": ").filter(|n| what.contains(&n.1));
                    m.name = own.map_or(name, |n| n.0).into();
                }
                if m.set(c).is_none() {
                    skip(&format!("limit {} has no counterpart here", c.arg(1)));
                } else if area && !guarded && kind == "clearance" {
                    notes.insert(
                        "in an area with a custom rule, nets keep the clearance of their class",
                    );
                }
            }
        }
        if p.classes.values().any(|c| c.limits.clearance.is_some()) {
            notes.iter().for_each(|n| log.note(n, name));
        }
    }
    apply(made, p, areas, names, log, &mut used);
    used
}
fn apply(
    made: Vec<(To, Made)>,
    p: &mut Project,
    areas: &[Named],
    names: &BTreeMap<String, Vec<String>>,
    log: &mut Log,
    used: &mut BTreeSet<usize>,
) {
    let hits = |pattern: &str| -> Vec<NetName> {
        let fits = |n: &String| matches(pattern, n);
        let all = names.iter().filter(|(_, all)| all.iter().any(fits));
        all.map(|(n, _)| NetName(n.clone())).collect()
    };
    let board = p
        .rules
        .iter()
        .find(|r| r.1.scope == Scope::All)
        .map(|r| *r.0);
    let base = board.map_or(Limits::default(), |id| p.rules[&id].limits.clone());
    let mut taken: BTreeSet<String> = p.rules.values().map(|r| r.name.clone()).collect();
    let in_area = |m: &(To, Made)| matches!(m.0, To::Area(_)) && m.1.limits.width.is_some();
    let in_area = made.iter().any(in_area);
    for (to, m) in made {
        let mut limits = m.limits;
        if m.size.or(m.drill).is_some() {
            let whole = base.via.unwrap_or_default();
            let via = (m.size.unwrap_or(whole.0), m.drill.unwrap_or(whole.1));
            limits.via = Some(via).filter(|v| v.0 > v.1 && v.1.0 > 0);
        }
        if limits == Limits::default() {
            continue;
        }
        // The side a rule leaves open is that of the board.
        if let (Some(w), Some(b)) = (&mut limits.width, base.width) {
            if in_area && m.open && matches!(to, To::Class(_) | To::Net(_)) {
                log.note(
                    "custom rule names only one end of the track width; in areas the other end is that of the board here",
                    &m.name,
                );
            }
            if !m.least {
                w.0 = b.0.min(w.2);
            }
            w.1 = w.1.max(w.0);
        }
        let scopes = match &to {
            To::All => {
                let id = board.unwrap_or_else(RuleId::new);
                let r = p.rules.entry(id).or_insert_with(|| Rule {
                    name: "Default".into(),
                    scope: Scope::All,
                    limits: Limits::default(),
                });
                r.limits = over(&r.limits, &limits);
                continue;
            }
            To::Class(name) => {
                let mut any = false;
                for c in p.classes.values_mut().filter(|c| matches(name, &c.name)) {
                    c.limits = over(&c.limits, &limits);
                    c.soft_width &= limits.width.is_none();
                    c.soft_via &= limits.via.is_none();
                    any = true;
                }
                if !any {
                    log.note("custom rule names a net class that does not exist", name);
                }
                continue;
            }
            To::Area(name) => {
                let mut rings = Vec::new();
                for (i, a) in areas.iter().enumerate() {
                    if matches(name, &a.name) {
                        used.insert(i);
                        rings.push(Scope::Area(a.ring.clone()));
                        if a.partly {
                            log.note("rule area now holds on all layers", name);
                        }
                    }
                }
                rings
            }
            To::Net(name) => hits(name).into_iter().map(Scope::Net).collect(),
            To::Pair(a, b) => {
                let (a, b) = (hits(a), hits(b));
                if a.len() * b.len() > 1000 {
                    log.note(
                        "custom rule is not imported, it is for too many nets",
                        &m.name,
                    );
                    continue;
                }
                let with = |x: &NetName| {
                    let x = x.clone();
                    let others = b.iter().filter(|y| **y != x).cloned();
                    others
                        .map(|y| Scope::Pair(x.clone(), y))
                        .collect::<Vec<_>>()
                };
                a.iter().flat_map(with).collect()
            }
            To::Type(_) => continue,
        };
        if scopes.is_empty() {
            log.note(
                "custom rule names an area or a net that does not exist",
                &m.name,
            );
        }
        for scope in scopes {
            let name = unique(&m.name, &mut taken);
            let limits = limits.clone();
            p.rules.insert(
                RuleId::new(),
                Rule {
                    name,
                    scope,
                    limits,
                },
            );
        }
    }
}

/// The areas with a larger clearance than the board that a track only runs through in part. KiCad judges the whole
/// track there, we only the part inside, so its check can find more.
pub fn judged_whole(p: &Project, base: &Limits) -> Vec<String> {
    let tracks = || p.board.iter().flat_map(|b| b.tracks.values());
    let partly = |ring: &[Pt]| {
        let next = ring.iter().cycle().skip(1);
        let sides: Vec<(Pt, Pt)> = ring.iter().copied().zip(next.copied()).collect();
        tracks().any(|t| {
            let path = flatten(&t.seg);
            path.windows(2).any(|w| {
                sides
                    .iter()
                    .any(|s| cc_geom::segments_touch(w[0], w[1], s.0, s.1))
            })
        })
    };
    let strict = |r: &Rule| r.limits.clearance > base.clearance;
    let all = areas(p).into_iter().filter(|a| strict(a.0) && partly(a.2));
    all.map(|a| a.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conditions() {
        let of =
            |s: &str| scopes(s, &["Via"]).map(|v| v.into_iter().map(|x| x.0).collect::<Vec<_>>());
        let area = |s: &str| Some(vec![To::Area(s.into())]);
        assert_eq!(of("A.insideArea('X') || B.insideArea('X')"), area("X"));
        assert_eq!(of("A.insideArea('X') && B.insideArea('X')"), area("X"));
        assert_eq!(
            of("A.intersectsArea('X') && !(A.NetClass == 'C' || A.NetName == 'n')"),
            area("X")
        );
        assert_eq!(of("!A.insideArea('X')"), Some(vec![To::All]));
        assert_eq!(
            of("B.NetName=='b'&&A.NetName=='a' || A.NetName == 'b' && B.NetName == 'a'"),
            Some(vec![To::Pair("a".into(), "b".into())])
        );
        assert_eq!(
            of("A.Type == 'Via' && A.hasNetclass(\"C\") || A.NetName == 'n'"),
            Some(vec![To::Class("C".into()), To::Net("n".into())])
        );
        for other in [
            "A.NetName == 'a' && !A.insideArea('X')",
            "A.NetName == 'a' && A.insideArea('X')",
            "A.Type == 'Pad'",
            "A.inDiffPair('*')",
            "A.Width > 1mm",
            "A.NetName == 'a' garbage",
            "(A.NetName == 'a'",
            "L == 'F.Cu'",
            "é",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
        assert_eq!(of(&"(".repeat(10_000)), None);
        let wide = vec!["(A.NetName == 'a' || A.NetName == 'b')"; 40].join(" && ");
        assert_eq!(of(&wide), None);
        assert_eq!(length_of("8mil"), Some(Nm(203_200)));
        assert_eq!(length_of("0.2 mm"), Some(Nm(200_000)));
        assert_eq!(length_of("-1mm"), None);
    }
}
