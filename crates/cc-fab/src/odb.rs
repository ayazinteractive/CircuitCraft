//! ODB++ version 8.1: a folder of text files. Rotations in this format run clockwise.
use crate::fabrication::{fabrication, mask_color, ounces, silk_color};
use crate::features::{
    Feature, Hole, Owner, Primitive, Symbol, features, on_board, pad_angle, pad_net, segment,
    symbol,
};
use crate::handoff::{
    Component, Frame, Job, Level, Names, bend, body, degrees, job_of, mm, now, up,
};
use crate::sheet::{info, title};
use crate::{Art, art, check_fills, common};
use cc_model::*;
use std::collections::BTreeMap;
use std::fmt::Write;

type Files = Vec<(String, Vec<u8>)>;

fn clockwise(a: Angle) -> String {
    degrees(Angle((-i64::from(a.0)).rem_euclid(360_000) as i32))
}
fn at(p: Pt) -> String {
    let (x, y) = up(p);
    format!("{x} {y}")
}
/// Symbol sizes are micrometres when the coordinates are millimetres.
fn um(v: Nm) -> String {
    mm(Nm(v.0.saturating_mul(1000)))
}
/// The files are ASCII, lines are at most 1,400 characters long, and property texts stand in single quotes.
fn quoted(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\'' => out.push('`'),
            ' '..='~' => out.push(c),
            '\u{b5}' | '\u{3bc}' => out.push('u'),
            '\u{2126}' | '\u{3a9}' => out.push_str("Ohm"),
            '\u{b1}' => out.push_str("+/-"),
            '\u{b0}' => out.push_str("deg"),
            '\u{2010}'..='\u{2015}' => out.push('-'),
            c if c.is_control() => out.push(' '),
            _ => out.push('_'),
        }
    }
    out.truncate(1000);
    out
}
/// One closed contour; an island runs clockwise, a hole counterclockwise.
fn contour(out: &mut String, ring: &[Seg], island: bool) {
    let ends = |s: &Seg| match s {
        Seg::Line { a, b } | Seg::Arc { a, b, .. } => (*a, *b),
    };
    let Some(first) = ring.first() else { return };
    let start = ends(first).0;
    let _ = writeln!(out, "OB {} {}", at(start), if island { 'I' } else { 'H' });
    for s in ring {
        let end = at(ends(s).1);
        let _ = match bend(s) {
            None => writeln!(out, "OS {end}"),
            Some((c, cw)) => {
                writeln!(out, "OC {end} {} {}", at(c), if cw { 'Y' } else { 'N' })
            }
        };
    }
    out.push_str("OE\n");
}
/// The same for corners in any direction.
fn polygon(out: &mut String, ring: &[Pt], island: bool) {
    let area: i128 = ring
        .windows(2)
        .map(|w| cc_geom::cross(ring[0], w[0], w[1]))
        .sum();
    // With y pointing down a positive area runs clockwise as seen.
    let turned: Vec<Pt>;
    let ring = if (area > 0) == island {
        ring
    } else {
        turned = ring.iter().rev().copied().collect();
        &turned
    };
    let sides: Vec<Seg> = crate::features::sides(ring).collect();
    contour(out, &sides, island);
}
fn surface(out: &mut String, q: &Poly) {
    polygon(out, &q.outer, true);
    for h in q.holes.iter().filter(|h| h.len() > 2) {
        polygon(out, h, false);
    }
}
/// Shapes that are not in the standard list: their corners and names.
#[derive(Default)]
struct Special(BTreeMap<Vec<Pt>, String>);
impl Special {
    fn name(&mut self, s: &Symbol) -> String {
        match s {
            Symbol::Round(d) => format!("r{}", um(*d)),
            Symbol::Rect(w, h) if w == h => format!("s{}", um(*w)),
            Symbol::Rect(w, h) => format!("rect{}x{}", um(*w), um(*h)),
            Symbol::Oval(w, h) => format!("oval{}x{}", um(*w), um(*h)),
            Symbol::RoundRect(w, h, r) => format!("rect{}x{}xr{}", um(*w), um(*h), um(*r)),
            Symbol::Poly(ring) => {
                let next = self.0.len() + 1;
                let name = self.0.entry(ring.clone());
                name.or_insert_with(|| format!("custom_pad_{next}")).clone()
            }
        }
    }
}
/// The content of one `features` file.
#[derive(Default)]
struct Drawn {
    symbols: BTreeMap<String, usize>,
    body: String,
    count: usize,
}
impl Drawn {
    fn symbol(&mut self, name: String) -> usize {
        let next = self.symbols.len();
        *self.symbols.entry(name).or_insert(next)
    }
    /// Adds a feature and returns its number.
    fn add(&mut self, special: &mut Special, q: &Primitive, dark: bool, attributes: &str) -> usize {
        let polarity = if dark { 'P' } else { 'N' };
        let mut pen = |w: Nm| self.symbol(special.name(&Symbol::Round(w)));
        let line = match q {
            Primitive::Flash(s, p, a) => {
                // Turned by a right angle these only swap their sides.
                let quarter = matches!(a.0, 90_000 | 270_000);
                let (s, a) = match s {
                    Symbol::Round(_) => (s.clone(), Angle(0)),
                    Symbol::Rect(w, h) if quarter => (Symbol::Rect(*h, *w), Angle(0)),
                    Symbol::Oval(w, h) if quarter => (Symbol::Oval(*h, *w), Angle(0)),
                    Symbol::RoundRect(w, h, r) if quarter => {
                        (Symbol::RoundRect(*h, *w, *r), Angle(0))
                    }
                    Symbol::Poly(_) => (s.clone(), *a),
                    _ if a.0 == 180_000 => (s.clone(), Angle(0)),
                    _ => (s.clone(), *a),
                };
                let turn = match clockwise(a) {
                    a if a == "0" => a,
                    a => format!("8 {a}"),
                };
                let n = self.symbol(special.name(&s));
                format!("P {} {n} {polarity} 0 {turn}", at(*p))
            }
            Primitive::Line(a, b, w) => {
                let n = pen(*w);
                format!("L {} {} {n} {polarity} 0", at(*a), at(*b))
            }
            Primitive::Arc {
                a,
                b,
                centre,
                clockwise,
                width,
            } => {
                let n = pen(*width);
                let cw = if *clockwise { 'Y' } else { 'N' };
                format!(
                    "A {} {} {} {n} {polarity} 0 {cw}",
                    at(*a),
                    at(*b),
                    at(*centre)
                )
            }
            Primitive::Fill(_) => format!("S {polarity} 0"),
        };
        self.body.push_str(&line);
        self.body.push_str(attributes);
        self.body.push('\n');
        if let Primitive::Fill(q) = q {
            surface(&mut self.body, q);
            self.body.push_str("SE\n");
        }
        self.count += 1;
        self.count - 1
    }
    fn finish(self, names: &[&str]) -> Vec<u8> {
        self.finish_with(names, 0)
    }
    /// Attributes that are text name their value by its number in a table; here that is the number itself.
    fn finish_with(self, names: &[&str], values: usize) -> Vec<u8> {
        let mut out = format!("UNITS=MM\nF {}\n#\n# Symbols\n#\n", self.count);
        let mut table: Vec<_> = self.symbols.into_iter().collect();
        table.sort_by_key(|s| s.1);
        for (name, n) in table {
            let _ = writeln!(out, "${n} {name}");
        }
        out.push_str("#\n# Attribute names\n#\n");
        for (i, name) in names.iter().enumerate() {
            let _ = writeln!(out, "@{i} {name}");
        }
        (0..values).for_each(|i| _ = writeln!(out, "&{i} {i}"));
        out.push_str("#\n# Features\n#\n");
        out.push_str(&self.body);
        out.into_bytes()
    }
}
/// Copper and hole features of a net member: layer in the `LYR` list, feature number, `C` or `H`.
type Parts = Vec<(usize, usize, char)>;
type Members = BTreeMap<Owner, Parts>;

fn matrix(j: &Job, names: &[String], steps: &[&str]) -> String {
    let mut out = String::new();
    for (i, name) in (1..).zip(steps) {
        let name = name.to_uppercase();
        let _ = write!(out, "STEP {{\n    COL={i}\n    NAME={name}\n}}\n\n");
    }
    let copper: Vec<&String> = j
        .layers
        .iter()
        .zip(names)
        .filter(|(l, _)| l.kind == LayerKind::Copper)
        .map(|(_, n)| n)
        .collect();
    let mut row = 0;
    let mut layer = |context: &str, kind: &str, name: &str, more: &str| {
        row += 1;
        let _ = write!(
            out,
            "LAYER {{\n    ROW={row}\n    CONTEXT={context}\n    TYPE={kind}\n    NAME={}\n    OLD_NAME=\n    POLARITY=POSITIVE\n{}}}\n\n",
            name.to_uppercase(),
            more.to_uppercase()
        );
    };
    layer("BOARD", "COMPONENT", "comp_+_top", "");
    let outside = |l: &Level| {
        matches!(
            l.kind,
            LayerKind::Edge | LayerKind::Fab | LayerKind::Courtyard | LayerKind::User
        )
    };
    for (l, name) in j.layers.iter().zip(names) {
        let kind = match l.kind {
            LayerKind::Copper => "SIGNAL",
            LayerKind::Dielectric => "DIELECTRIC",
            LayerKind::Mask => "SOLDER_MASK",
            LayerKind::Paste => "SOLDER_PASTE",
            LayerKind::Silk => "SILK_SCREEN",
            _ => continue,
        };
        let more = match l.kind {
            LayerKind::Dielectric if l.prepreg() => "    DIELECTRIC_TYPE=PREPREG\n",
            LayerKind::Dielectric => "    DIELECTRIC_TYPE=CORE\n",
            _ => "",
        };
        layer("BOARD", kind, name, more);
    }
    layer("BOARD", "COMPONENT", "comp_+_bot", "");
    for (name, _, a, b) in &j.drills {
        let more = format!(
            "    START_NAME={}\n    END_NAME={}\n",
            copper[*a], copper[*b]
        );
        layer("BOARD", "DRILL", name, &more);
    }
    if let Some(name) = &j.score {
        layer("BOARD", "ROUT", name, "    START_NAME=\n    END_NAME=\n");
    }
    for (_, name) in j.layers.iter().zip(names).filter(|(l, _)| outside(l)) {
        layer("MISC", "DOCUMENT", name, "");
    }
    out
}
fn attributes(l: &Level) -> String {
    let mut out = String::from("UNITS=MM\n");
    match l.kind {
        LayerKind::Dielectric => {
            let _ = writeln!(out, ".layer_dielectric={}", mm(l.thickness));
            if let Some(e) = l.epsilon.filter(|e| e.is_finite()) {
                let _ = writeln!(out, ".dielectric_constant={e}");
            }
        }
        LayerKind::Copper => {
            let ounces = ounces(l.thickness);
            out = format!("UNITS=INCH\n.copper_weight={ounces:.2}\n");
        }
        LayerKind::Mask => {
            let _ = writeln!(out, ".layer_dielectric={}", mm(l.thickness));
        }
        _ => {}
    }
    out
}
/// The lettering that a job must carry, although nothing here uses it: text is drawn as lines.
fn font() -> String {
    let mut out = String::from("XSIZE 0.302000\nYSIZE 0.302000\nOFFSET 0.000000\n");
    for c in '!'..='~' {
        let _ = writeln!(out, "CHAR {c}");
        let height = Nm(200_000);
        for s in crate::font::strokes(&c.to_string(), Pt::default(), height, Angle(0), false) {
            for line in common::trace(&DrawingKind::Seg(s)) {
                for w in line.windows(2) {
                    let _ = writeln!(out, "LINE {} {} P R 0.012", at(w[0]), at(w[1]));
                }
            }
        }
        out.push_str("ECHAR\n");
    }
    out
}
/// The attributes of a via that is covered, plugged or filled, in the numbers that the format gives the IPC-4761 types.
fn protection(v: ViaDone) -> String {
    use cc_model::Hole::{Capped, Empty, Filled, Plugged};
    let number = |open: bool| match (v.hole, open) {
        (Empty, true) => 0,
        (Empty, false) => 1,
        (Plugged, true) => 3,
        (Plugged, false) => 4,
        (Filled, true) => 5,
        (Filled, false) => 6,
        (Capped, _) => 7,
    };
    let all = (1..).zip(v.open.map(number)).filter(|n| n.1 > 0);
    all.map(|(i, n)| format!(",{i}={n}")).collect()
}
fn drill_layer(
    b: &Board,
    holes: &[Hole],
    (plated, from, to): (bool, usize, usize),
    layer: usize,
    special: &mut Special,
    members: &mut Members,
) -> (Vec<u8>, String) {
    let mut drawn = Drawn::default();
    // By use and diameter.
    let mut tools: BTreeMap<(&str, Nm), usize> = BTreeMap::new();
    let here = |h: &&Hole| (h.plated, h.from, h.to) == (plated, from, to);
    for h in holes.iter().filter(here) {
        let (kind, code) = match h.owner {
            Owner::Via(_) => ("VIA", 2),
            _ if plated => ("PLATED", 0),
            _ => ("NON_PLATED", 1),
        };
        *tools.entry((kind, h.tool)).or_default() += 1;
        let q = if h.a == h.b {
            Primitive::Flash(Symbol::Round(h.tool), h.a, Angle(0))
        } else {
            Primitive::Line(h.a, h.b, h.tool)
        };
        let more = match h.owner {
            Owner::Via(id) => b.vias.get(&id).map(|v| protection(b.via(v))),
            _ => None,
        };
        let text = format!(";0={code}{}", more.unwrap_or_default());
        let n = drawn.add(special, &q, true, &text);
        members.entry(h.owner).or_default().push((layer, n, 'H'));
    }
    let mut out = String::from("UNITS=MM\nTHICKNESS=0\nUSER_PARAMS=\n\n");
    for (i, (kind, d)) in (1..).zip(tools.keys()) {
        let d = um(*d);
        let _ = write!(
            out,
            "TOOLS {{\n    NUM={i}\n    TYPE={kind}\n    TYPE2=STANDARD\n    MIN_TOL=0\n    MAX_TOL=0\n    BIT=\n    FINISH_SIZE={d}\n    DRILL_SIZE={d}\n}}\n\n"
        );
    }
    let names = [".drill", ".ipc_via_type_top", ".ipc_via_type_bottom"];
    (drawn.finish_with(&names, 8), out)
}
/// For each pad its net and the number of its place in that net.
type Toes = BTreeMap<(FootprintId, usize), (usize, usize)>;

fn eda(j: &Job, layers: &[String], nets: &[String], members: &Members) -> (String, Toes) {
    let mut out = String::from("HDR CircuitCraft\nUNITS=MM\nLYR");
    for l in layers {
        let _ = write!(out, " {l}");
    }
    out.push('\n');
    let index: BTreeMap<&str, usize> = j.nets.iter().copied().zip(1..).collect();
    let net = |n: Option<&str>| n.and_then(|n| index.get(n)).copied().unwrap_or(0);
    let mut by_net: Vec<Vec<(String, Owner)>> = vec![Vec::new(); nets.len()];
    let mut toes = Toes::new();
    let mut counts = [0usize; 2];
    let b = j.art.b;
    for c in &j.components {
        let side = usize::from(c.placed.back);
        for (i, pad) in c.placed.footprint.pads.iter().enumerate() {
            let n = net(pad_net(c.placed, pad));
            toes.insert((c.id, i), (n, by_net[n].len()));
            let text = format!("TOP {} {} {i}", ['T', 'B'][side], counts[side]);
            by_net[n].push((text, Owner::Pin(c.id, i)));
        }
        counts[side] += 1;
    }
    let name = |n: &Option<NetName>| net(n.as_ref().map(|n| n.0.as_str()));
    for (id, v) in &b.vias {
        by_net[name(&v.net)].push(("VIA".into(), Owner::Via(*id)));
    }
    for (id, t) in &b.tracks {
        by_net[name(&t.net)].push(("TRC".into(), Owner::Track(*id)));
    }
    for owner in members.keys() {
        if let Owner::Zone(id, _) = owner
            && let Some(z) = b.zones.get(id)
        {
            by_net[name(&z.net)].push(("PLN S E 0".into(), *owner));
        }
    }
    for (i, (name, all)) in nets.iter().zip(&by_net).enumerate() {
        let _ = writeln!(out, "#NET {i}\nNET {name}");
        for (text, owner) in all {
            let _ = writeln!(out, "SNT {text}");
            for (layer, n, kind) in members.get(owner).into_iter().flatten() {
                let _ = writeln!(out, "FID {kind} {layer} {n}");
            }
        }
    }
    for (i, k) in j.packages.iter().enumerate() {
        let f = k.footprint;
        let (lo, hi) = body(f);
        let (a, b) = (Pt { x: lo.x, y: hi.y }, Pt { x: hi.x, y: lo.y });
        // The smallest distance between two pins; a package with one pin has none.
        let mut pitch = f64::MAX;
        // shortcut: only neighbours in the pad list are compared, enough for numbered pins
        for w in f.pads.windows(2) {
            let d = cc_geom::dist(w[0].at, w[1].at);
            pitch = if d > 0.0 { pitch.min(d) } else { pitch };
        }
        let pitch = if pitch < f64::MAX { pitch as i64 } else { 0 };
        let _ = writeln!(
            out,
            "# PKG {i}\nPKG {} {} {} {}\nRC {} {} {}",
            k.name,
            mm(Nm(pitch)),
            at(a),
            at(b),
            at(a),
            mm(hi.x - lo.x),
            mm(hi.y - lo.y)
        );
        for (pad, pin) in f.pads.iter().zip(&k.pins) {
            let (kind, mount) = match &pad.drill {
                Some(_) => ('T', 'T'),
                None => ('S', 'S'),
            };
            let electric = match &pad.drill {
                Some(d) if !d.plated => 'M',
                _ => 'E',
            };
            let _ = writeln!(out, "PIN {pin} {kind} {} 0 {electric} {mount}", at(pad.at));
            match symbol(pad, false) {
                Some(Symbol::Round(d)) => {
                    let _ = writeln!(out, "CR {} {}", at(pad.at), mm(Nm(d.0 / 2)));
                }
                Some(_) => {
                    let turn = |q| cc_geom::place(q, pad.at, pad.rot, false);
                    let ring: Vec<Pt> = common::outline(pad).into_iter().map(turn).collect();
                    out.push_str("CT\n");
                    polygon(&mut out, &ring, true);
                    out.push_str("CE\n");
                }
                // Every pin has an outline.
                None => {
                    let _ = writeln!(out, "CR {} 0", at(pad.at));
                }
            }
        }
    }
    (out, toes)
}
fn components(all: &[Component], j: &Job, back: bool, toes: &Toes) -> String {
    let mut out = String::from("UNITS=MM\n#\n@0 .comp_mount_type\n@1 .no_pop\n#\n");
    let side = if back { 'M' } else { 'N' };
    let all = all.iter().filter(|c| c.placed.back == back);
    for (i, c) in all.enumerate() {
        let (f, k, item) = (c.placed, &j.packages[c.package], &j.items[c.item]);
        let _ = writeln!(
            out,
            "# CMP {i}\nCMP {} {} {} {side} {} {} ;0={}{}",
            c.package,
            at(f.at),
            clockwise(f.rot),
            c.name,
            item.name,
            if k.through { 2 } else { 1 },
            if c.fitted { "" } else { ",1" }
        );
        for (key, value) in &item.cells {
            let key: String = key
                .chars()
                .map(|c| if c.is_ascii_graphic() { c } else { '_' })
                .collect();
            let _ = writeln!(out, "PRP {key} '{}'", quoted(value));
        }
        for (n, (pad, pin)) in f.footprint.pads.iter().zip(&k.pins).enumerate() {
            let (net, toe) = toes.get(&(c.id, n)).copied().unwrap_or_default();
            let _ = writeln!(
                out,
                "TOP {n} {} {} {side} {net} {toe} {pin}",
                at(on_board(f, pad, Pt::default())),
                clockwise(pad_angle(f, pad)),
            );
        }
        out.push_str("#\n");
    }
    out
}
fn netlist(j: &Job, nets: &[String]) -> String {
    let mut out = String::from("UNITS=MM\nH optimize n staggered n\n");
    for (i, n) in nets.iter().enumerate() {
        let _ = writeln!(out, "${i} {n}");
    }
    out.push_str("#\n# Netlist points\n#\n");
    let index: BTreeMap<&str, usize> = j.nets.iter().copied().zip(1..).collect();
    let net = |n: Option<&str>| n.and_then(|n| index.get(n)).copied().unwrap_or(0);
    let copper = &j.art.copper;
    let (first, last) = (copper.first(), copper.last());
    let half = |d: Nm| mm(Nm(d.0 / 2));
    for f in j.art.b.footprints.values() {
        for pad in &f.footprint.pads {
            let on = |l| crate::opens(pad, f, l, copper);
            let (top, bottom) = (first.is_some_and(|l| on(*l)), last.is_some_and(|l| on(*l)));
            let side = match (top, bottom) {
                (true, true) => 'B',
                (true, false) => 'T',
                (false, true) => 'D',
                _ => continue,
            };
            // Exposed, or covered by the mask on the primary or the secondary side.
            let open = match (on(F_MASK), on(B_MASK)) {
                _ if !top && on(B_MASK) || !bottom && on(F_MASK) => 'e',
                (true, true) => 'e',
                (false, false) => 'c',
                (false, true) => 'p',
                (true, false) => 's',
            };
            let size = crate::features::pad_size(pad);
            let turned = matches!(pad_angle(f, pad).0 % 180_000, 45_001..=134_999);
            let (w, h) = if turned {
                (size.y, size.x)
            } else {
                (size.x, size.y)
            };
            let _ = write!(
                out,
                "{} {} {} {side}",
                net(pad_net(f, pad)),
                pad.drill
                    .as_ref()
                    .map_or("0".into(), |d| half(d.size.x.min(d.size.y))),
                at(on_board(f, pad, Pt::default()))
            );
            let _ = match &pad.drill {
                Some(_) => writeln!(out, " e {open} staggered 0 0 0"),
                None => writeln!(out, " {} {} e {open}", mm(w), mm(h)),
            };
        }
    }
    for h in j.holes.iter().filter(|h| matches!(h.owner, Owner::Via(_))) {
        let side = match (h.from == 0, h.to + 1 == copper.len()) {
            (true, true) => 'B',
            (true, false) => 'T',
            (false, true) => 'D',
            // Nobody can touch a buried via.
            _ => continue,
        };
        let open = match h.owner {
            Owner::Via(id) => j.art.b.vias.get(&id).map(|v| j.art.b.via(v).open),
            _ => None,
        };
        // As for the pads: exposed, or covered on the primary or the secondary side.
        let open = match (side, open.unwrap_or_default()) {
            ('T', [true, _]) | ('D', [_, true]) | (_, [true, true]) => 'e',
            ('B', [false, true]) => 'p',
            ('B', [true, false]) => 's',
            _ => 'c',
        };
        let _ = writeln!(
            out,
            "{} {} {} {side} m {open} staggered 0 0 0 v",
            net(h.net),
            half(h.tool),
            at(h.a)
        );
    }
    out
}

/// What the maker is told, under the names the format has for it.
fn metadata(p: &Project, j: &Job, thick: &str, steps: &[&str]) -> String {
    let mut out = String::from("<metadata>\n");
    let node = |out: &mut String, display: &str, name: &str, value: &str| {
        let units = if name.ends_with("thickness") {
            " units=\"MM\""
        } else {
            ""
        };
        if !value.is_empty() {
            let value = crate::bom::html(&quoted(value));
            let _ = writeln!(
                out,
                "<node display=\"{display}\"{units} value=\"{value}\" name=\"{name}\"/>"
            );
        }
    };
    let copper = j.layers.iter().filter(|l| l.kind == LayerKind::Copper);
    out.push_str("<Header description=\"General Information\">\n");
    node(&mut out, "Company Name", "company_name", info(p, "company"));
    node(
        &mut out,
        "Designer Name",
        "designer_name",
        info(p, "author"),
    );
    let count = copper.count().to_string();
    node(&mut out, "Layer Count", "layer_count", &count);
    node(&mut out, "Revision", "revision", info(p, "revision"));
    out.push_str("</Header>\n<Requirements description=\"Board Requirements\">\n");
    let words = fabrication(p).into_iter();
    let words: Vec<String> = words.map(|(k, v)| format!("{k}: {v}")).collect();
    let mask = mask_color(j.art.b).to_lowercase();
    let silk = silk_color(p).unwrap_or("").to_lowercase();
    let class = p.fabrication.class;
    let class = class.map_or(String::new(), |c| format!("IPC-6012 class {c}"));
    for (display, name, value) in [
        (
            "Additional Requirements",
            "additional_requirements",
            words.join("; ").as_str(),
        ),
        ("Board Thickness", "board_thickness", thick),
        ("Bottom Legend Color", "bottom_legend_color", &silk),
        ("Bottom Soldermask Color", "bottom_soldermask_color", &mask),
        (
            "Qualification and Performance Standard",
            "qualification_performance_std",
            &class,
        ),
        ("Top Legend Color", "top_legend_color", &silk),
        ("Top Soldermask Color", "top_soldermask_color", &mask),
    ] {
        node(&mut out, display, name, value);
    }
    out.push_str("</Requirements>\n<Steps description=\"Steps\">\n");
    let surface = p.fabrication.surface.map_or("", |s| match s {
        Surface::Hasl => "HASL",
        Surface::LeadFreeHasl => "Lead-Free HASL",
        Surface::Enig => "ENIG",
        Surface::HardGold => "Deep Gold",
        Surface::Osp => "OSP (Entek)",
        Surface::ImmersionSilver => "Immersion Silver",
        Surface::ImmersionTin => "White Tin",
    });
    for s in steps {
        let _ = writeln!(
            out,
            "<Step name=\"{s}\">\n<Manufacturing description=\"Manufacturing Process\">"
        );
        node(
            &mut out,
            "Surface Finish Pads",
            "surface_finish_pads",
            surface,
        );
        out.push_str("</Manufacturing>\n</Step>\n");
    }
    out + "</Steps>\n</metadata>\n"
}
/// The edge as one surface.
fn profile(edge: &[Vec<Seg>]) -> Vec<u8> {
    let mut out = String::from("UNITS=MM\nF 1\n#\n# Features\n#\nS P 0\n");
    for (i, ring) in edge.iter().enumerate() {
        if i == 0 {
            // The edge runs counterclockwise, an island has to run the other way.
            let back = |s: &Seg| match s {
                Seg::Line { a, b } => Seg::Line { a: *b, b: *a },
                Seg::Arc { a, mid, b } => Seg::Arc {
                    a: *b,
                    mid: *mid,
                    b: *a,
                },
            };
            let ring: Vec<Seg> = ring.iter().rev().map(back).collect();
            contour(&mut out, &ring, true);
        } else {
            contour(&mut out, ring, false);
        }
    }
    out.push_str("SE\n");
    out.into_bytes()
}
fn header(copies: &[(Pt, Angle)]) -> String {
    let mut out = String::from("UNITS=MM\nX_DATUM=0\nY_DATUM=0\nX_ORIGIN=0\nY_ORIGIN=0\n\n");
    for (by, angle) in copies {
        let ((x, y), angle) = (up(*by), clockwise(*angle));
        let _ = write!(
            out,
            "STEP-REPEAT {{\n    NAME=PCB\n    X={x}\n    Y={y}\n    DX=0\n    DY=0\n    NX=1\n    NY=1\n    ANGLE={angle}\n    FLIP=NO\n    MIRROR=NO\n}}\n\n"
        );
    }
    out + "TOP_ACTIVE=0\nBOTTOM_ACTIVE=0\nRIGHT_ACTIVE=0\nLEFT_ACTIVE=0\nAFFECTING_BOM=\nAFFECTING_BOM_CHANGED=0\n"
}
/// Every file of the job, with its path inside the job's folder.
pub fn odb(p: &Project) -> Result<Files, String> {
    write(p, art(p)?, None)
}
/// The same with a second step that repeats the board on a panel.
fn write(p: &Project, art: Art, frame: Option<&Frame>) -> Result<Files, String> {
    let j = job_of(p, art, frame)?;
    check_fills(j.art.b)?;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut add = |name: String, bytes: Vec<u8>| {
        files.insert(name, bytes);
    };
    let names: Vec<String> = j.layers.iter().map(|l| l.name.to_lowercase()).collect();
    let drills: Vec<String> = j.drills.iter().map(|d| d.0.to_lowercase()).collect();
    // Copper first, then the holes.
    let copper = j.layers.iter().zip(&names);
    let copper = copper.filter(|(l, _)| l.kind == LayerKind::Copper);
    let listed: Vec<String> = copper
        .map(|(_, n)| n.clone())
        .chain(drills.clone())
        .collect();
    let mut taken = Names::default();
    let net = |c: char| c.is_ascii_graphic() && c != ';';
    let mut nets = vec![taken.add("$NONE$", 64, net)];
    nets.extend(j.nets.iter().map(|n| taken.add(n, 200, net)));

    let (mut special, mut members) = (Special::default(), Members::new());
    let step = "steps/pcb";
    for (l, name) in j.layers.iter().zip(&names) {
        let mut drawn = Drawn::default();
        if l.id == Some(EDGE) {
            // On a panel the tabs cross the edge of the board; only the panel says what is cut.
            for s in j.edge.iter().flatten().filter(|_| frame.is_none()) {
                drawn.add(&mut special, &segment(s, Nm(0)), true, "");
            }
        } else if let Some(id) = l.id {
            let index = listed.iter().position(|n| n == name);
            for f in features(&j.art, &j.absent, id)? {
                let text = usage(&f, l.kind);
                for q in f.primitives() {
                    let n = drawn.add(&mut special, &q, f.dark, text);
                    if let (Some(i), true) = (index, f.owner != Owner::Drawing) {
                        members.entry(f.owner).or_default().push((i, n, 'C'));
                    }
                }
            }
        }
        let folder = format!("{step}/layers/{name}");
        add(
            format!("{folder}/features"),
            drawn.finish(&[".pad_usage", ".smd"]),
        );
        add(format!("{folder}/attrlist"), attributes(l).into_bytes());
    }
    for (i, ((_, plated, a, b), name)) in j.drills.iter().zip(&drills).enumerate() {
        let layer = listed.len() - drills.len() + i;
        let (features, tools) = drill_layer(
            j.art.b,
            &j.holes,
            (*plated, *a, *b),
            layer,
            &mut special,
            &mut members,
        );
        let folder = format!("{step}/layers/{name}");
        add(format!("{folder}/features"), features);
        add(format!("{folder}/tools"), tools.into_bytes());
        add(format!("{folder}/attrlist"), b"UNITS=MM\n".to_vec());
    }
    if let Some(f) = frame {
        let (absent, none) = (&j.absent, &mut Members::new());
        for (l, name) in j.layers.iter().zip(&names) {
            let mut drawn = Drawn::default();
            if l.id == Some(EDGE) {
                for s in f.edge.iter().flatten() {
                    drawn.add(&mut special, &segment(s, Nm(0)), true, "");
                }
            } else if let Some(id) = l.id {
                for g in features(&f.art, absent, id)? {
                    for q in g.primitives() {
                        // The pads of the panel's own copper are its fiducials.
                        let mark = matches!(q, Primitive::Flash(..)) && l.kind == LayerKind::Copper;
                        drawn.add(&mut special, &q, g.dark, if mark { ";0=2" } else { "" });
                    }
                }
            }
            let folder = format!("steps/panel/layers/{name}");
            add(format!("{folder}/features"), drawn.finish(&[".pad_usage"]));
            add(format!("{folder}/attrlist"), attributes(l).into_bytes());
        }
        let holes = crate::features::holes(f.art.b, &j.art.copper)?;
        for ((_, plated, a, b), name) in j.drills.iter().zip(&drills) {
            let (drawn, tools) =
                drill_layer(f.art.b, &holes, (*plated, *a, *b), 0, &mut special, none);
            let folder = format!("steps/panel/layers/{name}");
            add(format!("{folder}/features"), drawn);
            add(format!("{folder}/tools"), tools.into_bytes());
            add(format!("{folder}/attrlist"), b"UNITS=MM\n".to_vec());
        }
        if let Some(name) = &j.score {
            let mut drawn = Drawn::default();
            for (a, b) in f.score {
                let q = Primitive::Line(*a, *b, crate::HAIRLINE);
                drawn.add(&mut special, &q, true, ";0");
            }
            for (step, drawn) in [("panel", drawn), ("pcb", Drawn::default())] {
                let folder = format!("steps/{step}/layers/{}", name.to_lowercase());
                add(format!("{folder}/features"), drawn.finish(&[".vcut"]));
                add(format!("{folder}/attrlist"), b"UNITS=MM\n".to_vec());
            }
        }
        for name in ["comp_+_top", "comp_+_bot"] {
            let folder = format!("steps/panel/layers/{name}");
            let text = components(&[], &j, name.ends_with("bot"), &Toes::new());
            add(format!("{folder}/components"), text.into_bytes());
            add(format!("{folder}/attrlist"), b"UNITS=MM\n".to_vec());
            add(format!("{folder}/features"), Drawn::default().finish(&[]));
        }
        add("steps/panel/profile".into(), profile(&f.edge));
        add("steps/panel/stephdr".into(), header(&f.copies).into_bytes());
        add("steps/panel/attrlist".into(), b"UNITS=MM\n".to_vec());
    }
    for (ring, name) in special.0 {
        let mut text = String::from("UNITS=MM\nF 1\n#\n# Features\n#\nS P 0\n");
        polygon(&mut text, &ring, true);
        text.push_str("SE\n");
        add(format!("symbols/{name}/features"), text.into_bytes());
    }
    let (data, toes) = eda(&j, &listed, &nets, &members);
    add(format!("{step}/eda/data"), data.into_bytes());
    for (name, back) in [("comp_+_top", false), ("comp_+_bot", true)] {
        let folder = format!("{step}/layers/{name}");
        let text = components(&j.components, &j, back, &toes);
        add(format!("{folder}/components"), text.into_bytes());
        add(format!("{folder}/attrlist"), b"UNITS=MM\n".to_vec());
        let empty = Drawn::default().finish(&[]);
        add(format!("{folder}/features"), empty);
    }
    add(
        format!("{step}/netlists/cadnet/netlist"),
        netlist(&j, &nets).into_bytes(),
    );
    add(format!("{step}/profile"), profile(&j.edge));
    add(format!("{step}/stephdr"), header(&[]).into_bytes());
    let body = |l: &&Level| {
        matches!(
            l.kind,
            LayerKind::Copper | LayerKind::Dielectric | LayerKind::Mask
        )
    };
    let thick = j.layers.iter().filter(body);
    let thick = mm(thick.fold(Nm(0), |n, l| n + l.thickness));
    add(
        format!("{step}/attrlist"),
        format!("UNITS=MM\n.board_thickness={thick}\n").into_bytes(),
    );
    let steps = ["pcb", "panel"];
    let steps = &steps[..if frame.is_some() { 2 } else { 1 }];
    add(
        "matrix/matrix".into(),
        matrix(&j, &names, steps).into_bytes(),
    );
    let [year, month, day, h, m, s] = now();
    let date = format!("{year:04}{month:02}{day:02}.{h:02}{m:02}{s:02}");
    let version = env!("CARGO_PKG_VERSION");
    add(
        "misc/info".into(),
        format!(
            "UNITS=MM\nPRODUCT_MODEL_NAME={0}\nJOB_NAME={0}\nODB_VERSION_MAJOR=8\nODB_VERSION_MINOR=1\nODB_SOURCE=CircuitCraft\nCREATION_DATE={date}\nSAVE_DATE={date}\nSAVE_APP=CircuitCraft {version}\nSAVE_USER=\n",
            job_name(p)
        )
        .into_bytes(),
    );
    let class = p.fabrication.class;
    let class = class.map_or(String::new(), |c| format!(".ipc_class=class{c}\n"));
    let revision = quoted(info(p, "revision"));
    let more = match revision.as_str() {
        "" => String::new(),
        r => format!(".comment=Revision {r}\n"),
    };
    add(
        "misc/attrlist".into(),
        format!("UNITS=MM\n.board_thickness={thick}\n{more}{class}").into_bytes(),
    );
    add(
        "misc/metadata.xml".into(),
        metadata(p, &j, &thick, steps).into_bytes(),
    );
    add("fonts/standard".into(), font().into_bytes());
    Ok(files.into_iter().collect())
}
fn usage(f: &Feature, kind: LayerKind) -> &'static str {
    match (&f.shape, kind) {
        (crate::features::Shape::Via(_), LayerKind::Copper) => ";0=1",
        (crate::features::Shape::Pad(_, pad), LayerKind::Copper) if pad.drill.is_some() => ";0=0",
        (crate::features::Shape::Pad(..), LayerKind::Copper) => ";0=0,1",
        _ => "",
    }
}
fn job_name(p: &Project) -> String {
    Names::default().entity(title(p), 28).to_lowercase()
}
/// The same as one .tgz file, the way a job is usually sent.
pub fn odb_tgz(p: &Project) -> Result<Vec<u8>, String> {
    archive(p, art(p)?, None)
}
pub(crate) fn archive(p: &Project, art: Art, frame: Option<&Frame>) -> Result<Vec<u8>, String> {
    let root = job_name(p);
    let files = write(p, art, frame)?.into_iter();
    let files: Files = files.map(|(n, b)| (format!("{root}/{n}"), b)).collect();
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    crate::tar::tgz(&files, since.map_or(0, |d| d.as_secs()))
}
