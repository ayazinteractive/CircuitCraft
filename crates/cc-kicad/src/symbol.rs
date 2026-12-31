//! Symbol libraries (`.kicad_sym`).
use super::{bounds, graphic, lines, map_pts, text};
use crate::sexp::{self, S};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};

/// KiCad's pen for symbol lines without a width of their own (6 mil).
const PEN: Nm = Nm(152_400);
/// Pins stay on this grid when units are moved.
const STEP: i64 = 2_540_000;

/// What a library search needs to know about a symbol.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SymbolHeader {
    pub name: String,
    pub prefix: String,
    pub description: String,
    pub keywords: String,
    pub datasheet: String,
    pub footprint: String,
    pub filters: Vec<String>,
    /// Pins with different numbers.
    pub pins: u32,
}
struct Library<'a, 't>(BTreeMap<&'a str, &'a S<'t>>);
impl<'a, 't> Library<'a, 't> {
    fn new(root: &'a S<'t>) -> Result<Self, String> {
        if root.head() != "kicad_symbol_lib" {
            return Err("not a KiCad symbol library".into());
        }
        Ok(Self(root.all("symbol").map(|s| (s.arg(1), s)).collect()))
    }
    /// The symbol, then what it extends; the last one has the pins and the drawings.
    fn chain(&self, sym: &'a S<'t>) -> Result<Vec<&'a S<'t>>, String> {
        let mut chain = vec![sym];
        let mut base = sym;
        while let Some(e) = base.get("extends") {
            base = self
                .0
                .get(e.arg(1))
                .ok_or_else(|| format!("base symbol is missing: {}", e.arg(1)))?;
            if chain.len() > 16 {
                return Err(format!("extends cycle: {}", sym.arg(1)));
            }
            chain.push(base);
        }
        Ok(chain)
    }
}
pub(crate) fn properties<'a>(chain: &[&'a S]) -> BTreeMap<&'a str, &'a str> {
    let all = chain.iter().rev().flat_map(|s| s.all("property"));
    all.map(|p| (p.arg(1), p.arg(2)))
        .map(|(k, v)| (k, if v == "~" { "" } else { v }))
        .collect()
}
/// The bodies of one view with their unit; the styles are alternative drawings of the same pins, 1 is the normal one.
pub(crate) fn bodies<'a, 't>(sym: &'a S<'t>, view: u32) -> impl Iterator<Item = (u32, &'a S<'t>)> {
    sym.all("symbol").filter_map(move |body| {
        // Name: <symbol>_<unit>_<style>
        let mut tail = body.arg(1).rsplit('_');
        let style = tail.next().unwrap_or("");
        let unit = tail.next().and_then(|u| u.parse().ok()).unwrap_or(0);
        (style == "0" || style.parse() == Ok(view)).then_some((unit, body))
    })
}
/// "[1,3-5]" stands for the stacked pins 1, 3, 4 and 5. A pin without a number goes by its name.
fn numbers(pin: &S) -> Vec<String> {
    let word = |key| pin.get(key).map_or("", |n| n.arg(1)).trim();
    let s = Some(word("number")).filter(|n| !n.is_empty());
    let s = s.unwrap_or(word("name"));
    let Some(list) = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return vec![s.into()];
    };
    let mut out = Vec::new();
    for item in list.split(',').map(str::trim) {
        let split = |s: &str| {
            let digits = s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            let n: Option<u32> = s.get(digits..).and_then(|n| n.parse().ok());
            Some((s.get(..digits)?.to_string(), n?))
        };
        let range = item
            .split_once('-')
            .and_then(|(a, b)| Some((split(a.trim())?, split(b.trim())?)));
        match range {
            Some(((a, from), (b, to))) if a == b && from <= to && to - from < 1000 => {
                out.extend((from..=to).map(|n| format!("{a}{n}")));
            }
            _ => out.push(item.into()),
        }
    }
    out
}

/// Every symbol of a library, and the ones that cannot be used with the reason.
pub fn symbol_headers(s: &str) -> Result<(Vec<SymbolHeader>, Vec<String>), String> {
    let root = sexp::parse(s)?;
    let library = Library::new(&root)?;
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    for sym in root.all("symbol") {
        let chain = match library.chain(sym) {
            Ok(c) => c,
            Err(e) => {
                problems.push(format!("{}: {e}", sym.arg(1)));
                continue;
            }
        };
        let fields = properties(&chain);
        let get = |k: &str| fields.get(k).copied().unwrap_or_default().to_string();
        let pins: BTreeSet<String> = chain
            .last()
            .into_iter()
            .flat_map(|b| bodies(b, 1))
            .flat_map(|(_, b)| b.all("pin"))
            .flat_map(numbers)
            .collect();
        out.push(SymbolHeader {
            name: sym.arg(1).into(),
            prefix: get("Reference"),
            description: get("Description"),
            keywords: get("ki_keywords"),
            datasheet: get("Datasheet"),
            footprint: get("Footprint"),
            filters: get("ki_fp_filters")
                .split_whitespace()
                .map(Into::into)
                .collect(),
            pins: pins.len() as u32,
        });
    }
    Ok((out, problems))
}
pub fn parse_symbols(s: &str) -> Result<Vec<Part>, String> {
    let root = sexp::parse(s)?;
    let library = Library::new(&root)?;
    let part = |sym| part(&library, sym);
    root.all("symbol").map(part).collect()
}
/// One symbol of a library.
pub fn parse_symbol(s: &str, name: &str) -> Result<Part, String> {
    let root = sexp::parse(s)?;
    let library = Library::new(&root)?;
    let sym = library.0.get(name);
    part(&library, sym.ok_or_else(|| format!("no symbol {name}"))?)
}
fn part<'a, 't>(library: &Library<'a, 't>, sym: &'a S<'t>) -> Result<Part, String> {
    let chain = library.chain(sym)?;
    let fields = properties(&chain);
    let get = |k: &str| fields.get(k).copied().unwrap_or_default();
    let mut part = Part {
        name: sym.arg(1).into(),
        prefix: get("Reference").into(),
        ..Part::default()
    };
    part.fields = own_fields(&fields, false);
    let base = chain.last().copied().unwrap_or(sym);
    body(base, &mut part).map_err(|e| format!("{}: {e}", part.name))?;
    usable(&mut part, base.get("power").is_some(), &get);
    Ok(part)
}
/// Fields under our names; empty ones and search data are left out, and so are the settings of KiCad's own
/// simulator unless `sim` is set.
pub(crate) fn own_fields(fields: &BTreeMap<&str, &str>, sim: bool) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in fields {
        let key = match *k {
            "Value" => "value",
            "Description" => "description",
            "Datasheet" => "datasheet",
            "Footprint" => "footprint",
            "Reference" => continue,
            k if k.starts_with("ki_") || (!sim && k.starts_with("Sim.")) => continue,
            k => k,
        };
        if !v.is_empty() {
            out.insert(key.into(), (*v).into());
        }
    }
    out
}
/// Gives generic parts what the simulator and the netlist need from them.
pub(crate) fn usable<'a>(part: &mut Part, power: bool, sim: &dyn Fn(&str) -> &'a str) {
    let model = |element, nodes: [&str; 2], card: Option<&str>| {
        Some(SpiceModel {
            element,
            nodes: nodes.map(String::from).to_vec(),
            card: card.map(Into::into),
        })
    };
    if power {
        // KiCad names the net after the value, `cc_net` after the part.
        if let ([pin], Some(v)) = (part.pins.as_slice(), part.fields.get("value"))
            && pin.kind == PinKind::PowerIn
        {
            part.name.clone_from(v);
            part.prefix = "#PWR".into();
            if matches!(v.as_str(), "GND" | "0") {
                part.spice = Some(SpiceModel {
                    element: '#',
                    nodes: vec!["0".into()],
                    card: None,
                });
            }
        }
        return;
    }
    let [a, b] = part.pins.as_slice() else { return };
    if sim("Sim.Enable") == "0" {
        return;
    }
    // "1=K 2=A"
    let role = |name: &str| {
        let mut pairs = sim("Sim.Pins").split_whitespace();
        pairs.find_map(|p| p.split_once('=').filter(|p| p.1 == name).map(|p| p.0))
    };
    let two = |x, y| Some([role(x)?, role(y)?]);
    let mut plain = [a.number.as_str(), b.number.as_str()];
    plain.sort_unstable();
    let element = match (sim("Sim.Device"), part.prefix.as_str()) {
        (d @ ("R" | "C" | "L" | "D" | "V" | "I"), _) | ("", d @ ("R" | "C" | "L")) => d,
        _ => return,
    };
    let generic = part.fields.get("value") == Some(&part.name);
    let mut open_value = generic;
    part.spice = match element {
        // Only the symbol without a type of its own is an ideal diode; for a 1N4007 that would be a wrong answer.
        "D" if part.name == "D" => {
            open_value = false;
            let card = ".model D_GENERIC D";
            two("A", "K").and_then(|n| model('D', n, Some(card)))
        }
        "D" => return,
        "V" | "I" => {
            // Pulse, sine and other sources need their numbers as the value.
            open_value = !matches!(sim("Sim.Type"), "" | "DC");
            let c = if element == "V" { 'V' } else { 'I' };
            two("+", "-").and_then(|n| model(c, n, None))
        }
        e => model(e.chars().next().unwrap_or('R'), plain, None),
    };
    // "R" is not a resistance: the check then asks for a value.
    if open_value {
        part.fields.remove("value");
    }
}

#[derive(Default)]
pub(crate) struct Unit {
    pub name: String,
    pub pins: Vec<Pin>,
    pub drawings: Vec<Drawing>,
}
/// Upright units by number; 0 holds what all of them share. `placed`: a pin number that stands in several places
/// keeps all of them, because wires may end on each.
pub(crate) fn units(sym: &S, view: u32, placed: bool) -> Result<BTreeMap<u32, Unit>, String> {
    let mut units: BTreeMap<u32, Unit> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (unit, body) in bodies(sym, view) {
        let u = units.entry(unit).or_default();
        if let Some(n) = body.get("unit_name") {
            u.name = n.arg(1).into();
        }
        for item in body.items() {
            let mut kinds = graphic(item)?;
            match item.head() {
                "pin" => {
                    let (new, shape) = pins(item)?;
                    let before = u.pins.len();
                    // The same number in several units is one pin of the part; it is drawn once.
                    u.pins.extend(new.into_iter().filter(|p| {
                        let spot = placed.then_some((unit, p.at));
                        seen.insert((p.number.clone(), spot))
                    }));
                    if u.pins.len() > before {
                        kinds = shape;
                    }
                }
                "text" => {
                    let tenths = item.need("at")?.arg(3).parse::<f64>().unwrap_or(0.0);
                    let rot = Angle((tenths * 100.0) as i32 % 360_000);
                    kinds.extend(text(item, item.arg(1), rot, -1)?);
                }
                "text_box" => {
                    let half = item.pt_of("size")?;
                    let words = text(item, item.arg(1), Angle(0), -1)?;
                    kinds.extend(words.map(|mut k| {
                        if let DrawingKind::Text { at, .. } = &mut k {
                            let corner = item.pt_of("at").unwrap_or(*at);
                            *at = corner + Pt::new(half.x.0 / 2, half.y.0 / 2);
                        }
                        k
                    }));
                }
                _ => {}
            }
            let width = Some(item.width()?).filter(|w| w.0 > 0).unwrap_or(PEN);
            u.drawings.extend(kinds.into_iter().map(|kind| Drawing {
                layer: LayerId::default(),
                width,
                kind,
            }));
        }
    }
    // Upright: in the file y points up.
    for u in units.values_mut() {
        for d in &mut u.drawings {
            map_pts(&mut d.kind, |p| Pt::new(p.x.0, -p.y.0));
        }
        for p in &mut u.pins {
            p.at.y = Nm(-p.at.y.0);
        }
    }
    Ok(units)
}
fn body(sym: &S, part: &mut Part) -> Result<(), String> {
    let mut units = units(sym, 1, false)?;
    let common = units.remove(&0).unwrap_or_default();
    let count = units.len();
    let mut shared = Some(common.pins);
    for (i, u) in units.values_mut().enumerate() {
        u.drawings.splice(0..0, common.drawings.iter().cloned());
        u.pins.splice(0..0, shared.take().unwrap_or_default());
        if u.name.is_empty() {
            u.name = unit_letter(i);
        }
    }
    if count < 2 {
        let u = units.into_values().next().unwrap_or(Unit {
            pins: shared.unwrap_or_default(),
            drawings: common.drawings,
            ..Unit::default()
        });
        (part.pins, part.drawings) = (u.pins, u.drawings);
        return Ok(());
    }
    side_by_side(units.into_values().collect(), part);
    Ok(())
}
pub(crate) fn unit_letter(i: usize) -> String {
    let c = |n: usize| char::from(b'A' + (n % 26) as u8);
    match i / 26 {
        0 => c(i).into(),
        n => [c(n - 1), c(i)].iter().collect(),
    }
}
/// The model has no units: they stand in columns, each under its name, in a block about as wide as it is high.
fn side_by_side(units: Vec<Unit>, part: &mut Part) {
    const GAP: i64 = 2 * STEP;
    let up = |v: i64| (v + STEP - 1).div_euclid(STEP) * STEP;
    let boxes: Vec<(Pt, Pt)> = units
        .iter()
        .map(|u| {
            let drawn = u.drawings.iter().filter_map(|d| bounds(&d.kind));
            let pins = u.pins.iter().map(|p| (p.at, p.at));
            drawn
                .chain(pins)
                .reduce(|(a, b), (c, d)| {
                    (
                        Pt::new(a.x.0.min(c.x.0), a.y.0.min(c.y.0)),
                        Pt::new(b.x.0.max(d.x.0), b.y.0.max(d.y.0)),
                    )
                })
                .unwrap_or_default()
        })
        .collect();
    let height = |b: &(Pt, Pt)| b.1.y.0 - b.0.y.0 + STEP + GAP;
    let width = |b: &(Pt, Pt)| b.1.x.0 - b.0.x.0 + 2 * GAP;
    let area: f64 = boxes
        .iter()
        .map(|b| height(b) as f64 * width(b) as f64)
        .sum();
    let tallest = boxes.iter().map(height).max().unwrap_or(0);
    let limit = tallest.max(area.sqrt() as i64);
    let Some(&(origin, _)) = boxes.first() else {
        return;
    };
    let (mut x, mut y, mut wide) = (origin.x.0, origin.y.0, 0);
    for (mut u, b) in units.into_iter().zip(boxes) {
        if y > origin.y.0 && y + height(&b) - origin.y.0 > limit {
            (x, y, wide) = (x + wide, origin.y.0, 0);
        }
        let by = Pt::new(up(x - b.0.x.0), up(y - b.0.y.0));
        for d in &mut u.drawings {
            map_pts(&mut d.kind, |p| p + by);
        }
        u.pins.iter_mut().for_each(|p| p.at = p.at + by);
        part.pins.extend(u.pins);
        part.drawings.extend(u.drawings);
        // Over the left end, out of the way of wires to pins in the middle of the top.
        let corner = Pt::new(b.0.x.0 + STEP / 2, b.0.y.0 - STEP / 2);
        part.drawings.push(Drawing {
            layer: LayerId::default(),
            width: PEN,
            kind: DrawingKind::Text {
                at: corner + by,
                text: u.name,
                height: Nm(STEP / 2),
                rot: Angle(0),
            },
        });
        y = b.1.y.0 + by.y.0 + STEP + GAP;
        wide = wide.max(width(&b) + STEP);
    }
}
/// The pins of one entry and its drawing. A hidden pin keeps its place and its connection but is not drawn.
fn pins(item: &S) -> Result<(Vec<Pin>, Vec<DrawingKind>), String> {
    let at = item.need("at")?;
    let tip = at.pt()?;
    let turn = super::angle(at)?.0.rem_euclid(360_000);
    let kind = match item.arg(1) {
        "input" => PinKind::Input,
        "output" => PinKind::Output,
        // Several three-state outputs may share a net.
        "bidirectional" | "tri_state" => PinKind::Bidirectional,
        "power_in" => PinKind::PowerIn,
        "power_out" => PinKind::PowerOut,
        "open_collector" | "open_emitter" => PinKind::OpenCollector,
        "no_connect" => PinKind::NoConnect,
        _ => PinKind::Passive,
    };
    let pin = |number| {
        Ok::<_, String>(Pin {
            number,
            name: item.need("name")?.arg(1).into(),
            at: tip,
            // In KiCad the angle points to the body, in the model away from it.
            dir: Angle((turn + 180_000) % 360_000),
            kind,
        })
    };
    let list = numbers(item);
    let list: Vec<Pin> = list.into_iter().map(pin).collect::<Result<_, _>>()?;
    let len = Nm::mm(item.get("length").map_or(Ok(0.0), |l| l.num(1))?).0;
    if super::hidden(item) {
        return Ok((list, vec![]));
    }
    // (along the pin towards the body, to its side)
    let to = |along: i64, side: i64| {
        let d = cc_geom::place(Pt::new(along, side), Pt::default(), Angle(turn), false);
        tip + Pt::new(d.x.0, -d.y.0)
    };
    const R: i64 = 635_000;
    let path = |p: &[(i64, i64)]| lines(&p.iter().map(|&(a, s)| to(a, s)).collect::<Vec<_>>());
    let shape = item.arg(2);
    let bubble = matches!(shape, "inverted" | "inverted_clock") && len >= 2 * R;
    let mut out = Vec::new();
    let end = if bubble { len - 2 * R } else { len };
    if end > 0 {
        out.extend(path(&[(0, 0), (end, 0)]));
    }
    if bubble {
        out.push(DrawingKind::Circle {
            c: to(len - R, 0),
            r: Nm(R),
        });
    }
    if matches!(
        shape,
        "clock" | "inverted_clock" | "clock_low" | "edge_clock_high"
    ) {
        out.extend(path(&[(len, -R), (len + R, 0), (len, R)]));
    }
    // The flag stands on the upper side of a horizontal pin.
    let up = if turn == 180_000 { 2 * R } else { -2 * R };
    if matches!(shape, "input_low" | "clock_low" | "edge_clock_high") {
        out.extend(path(&[(len - 2 * R, 0), (len - 2 * R, up), (len, 0)]));
    }
    match shape {
        "output_low" => out.extend(path(&[(len - 2 * R, 0), (len, up)])),
        "non_logic" => {
            out.extend(path(&[(len - R, -R), (len + R, R)]));
            out.extend(path(&[(len - R, R), (len + R, -R)]));
        }
        _ => {}
    }
    Ok((list, out))
}
