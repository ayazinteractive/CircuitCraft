//! What the maker is told in words: finish, colours, vias, class, impedances and notes. One list behind every output.
use crate::pdf::{P, Pdf, Style, width};
use crate::sheet::{DIM, INK, Label, Page, fitted, paper};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};

/// Ounces per square foot: 34.8 um of copper is one ounce.
pub(crate) fn ounces(thickness: Nm) -> f64 {
    thickness.to_mm() / 0.0348
}
fn clean(s: &str) -> String {
    s.replace(char::is_control, " ").trim().to_owned()
}
/// Green unless somebody chose another: that is what the canvas shows and what makers take for granted.
pub(crate) fn mask_color(b: &Board) -> &'static str {
    match b.finish.mask.unwrap_or_default() {
        MaskColor::Green => "Green",
        MaskColor::Black => "Black",
        MaskColor::White => "White",
        MaskColor::Blue => "Blue",
        MaskColor::Red => "Red",
    }
}
pub(crate) fn silk_color(p: &Project) -> Option<&'static str> {
    p.fabrication.silk.map(|c| match c {
        SilkColor::White => "White",
        SilkColor::Black => "Black",
        SilkColor::Yellow => "Yellow",
    })
}
/// Title and text of what is known; what nobody has said is not there.
pub fn fabrication(p: &Project) -> Vec<(&'static str, String)> {
    let Some(b) = &p.board else { return Vec::new() };
    let f = &p.fabrication;
    let mut out = Vec::new();
    let copper: Vec<&Layer> = b
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper && l.thickness.0 > 0)
        .collect();
    let weight = |l: &&&Layer| (l.thickness, format!("{:.1}", ounces(l.thickness)));
    for (title, outer) in [("Outer copper", true), ("Inner copper", false)] {
        let ends = [copper.first(), copper.last()].map(|l| l.map(|l| l.id));
        let here = copper
            .iter()
            .filter(|l| ends.contains(&Some(l.id)) == outer);
        let all: BTreeSet<_> = here.map(|l| weight(&l)).collect();
        let text = all.iter().map(|(t, oz)| {
            let oz = oz.trim_end_matches('0').trim_end_matches('.');
            format!("{} um ({oz} oz)", t.0 as f64 / 1000.0)
        });
        if !all.is_empty() {
            out.push((title, text.collect::<Vec<_>>().join(", ")));
        }
    }
    // The canvas shows gold or tin; a finish that looks different was chosen before that was changed.
    let same = |s: &Surface| b.finish.pads.is_none_or(|p| p == s.pads());
    let surface = match (f.surface.filter(same), b.finish.pads) {
        (Some(s), _) => Some(s.words()),
        (None, Some(PadFinish::Gold)) => Some("Gold"),
        (None, Some(PadFinish::Tin)) => Some("Tin"),
        (None, None) => None,
    };
    out.extend(surface.map(|s| ("Surface finish", s.to_owned())));
    out.push(("Solder mask", mask_color(b).to_owned()));
    out.extend(silk_color(p).map(|c| ("Silkscreen", c.to_owned())));
    let mut vias: BTreeMap<&str, usize> = BTreeMap::new();
    for v in b.vias.values() {
        *vias.entry(b.via(v).words()).or_default() += 1;
    }
    out.extend(
        vias.into_iter()
            .map(|(w, n)| ("Vias", format!("{n} x {w}"))),
    );
    out.extend(f.class.map(|c| ("Quality", format!("IPC-6012 class {c}"))));
    for i in impedances(p) {
        out.push(("Impedance", i.words()));
    }
    let notes = f.notes.lines().map(clean).filter(|l| !l.is_empty());
    out.extend(notes.map(|l| ("Note", l)));
    out
}
/// A net class whose tracks must have an impedance.
pub struct Controlled<'a> {
    pub class: &'a str,
    pub target: Impedance,
    /// Layers the class has tracks on, with their widths.
    pub on: Vec<(String, Vec<Nm>)>,
    pub gap: Option<Nm>,
}
impl Controlled<'_> {
    pub fn aim(&self) -> String {
        let kind = if self.target.pair {
            "differential"
        } else {
            "single-ended"
        };
        let (o, t) = (self.target.ohms, self.target.tolerance);
        format!("{o} Ohm +/-{t} %, {kind}")
    }
    pub fn tracks(&self) -> String {
        let on = self.on.iter().map(|(name, widths)| {
            let widths = widths.iter().map(|w| w.to_mm().to_string());
            format!("{} mm on {name}", widths.collect::<Vec<_>>().join("/"))
        });
        let on: Vec<String> = on.collect();
        let mut out = match on.is_empty() {
            true => "no tracks yet".to_owned(),
            false => format!("tracks of {}", on.join(", ")),
        };
        if let Some(g) = self.gap.filter(|_| self.target.pair) {
            out += &format!(", gap {} mm", g.to_mm());
        }
        out
    }
    fn words(&self) -> String {
        format!("{}: {}; {}", clean(self.class), self.aim(), self.tracks())
    }
}
pub fn impedances(p: &Project) -> Vec<Controlled<'_>> {
    let layers = p.board.iter().flat_map(|b| &b.layers);
    let copper: Vec<&Layer> = layers.filter(|l| l.kind == LayerKind::Copper).collect();
    let all = p.fabrication.impedance.iter();
    let all = all.filter_map(|(id, target)| {
        let class = p.classes.get(id)?;
        let nets: BTreeSet<&NetName> = class.nets.iter().collect();
        let mut widths: BTreeMap<LayerId, BTreeSet<Nm>> = BTreeMap::new();
        for t in p.board.iter().flat_map(|b| b.tracks.values()) {
            if t.net.as_ref().is_some_and(|n| nets.contains(n)) {
                widths.entry(t.layer).or_default().insert(t.width);
            }
        }
        let on = copper.iter().filter_map(|l| {
            let own = widths.get(&l.id)?;
            Some((clean(&l.name), own.iter().copied().collect()))
        });
        Some(Controlled {
            class: &class.name,
            target: *target,
            on: on.collect(),
            gap: class.limits.pair_gap,
        })
    });
    all.collect()
}
/// The layers that are the board, from the top.
pub fn stackup(p: &Project) -> Vec<&Layer> {
    let layers = p.board.iter().flat_map(|b| &b.layers);
    let solid = [LayerKind::Copper, LayerKind::Dielectric, LayerKind::Mask];
    layers.filter(|l| solid.contains(&l.kind)).collect()
}

const ROW: f64 = 5.0;
/// Rows of text under a line of titles; gives back where the next thing goes.
fn table(pdf: &mut Pdf, at: P, name: &str, columns: &[(&str, f64)], rows: &[Vec<String>]) -> f64 {
    let text = Style::new(2.8, INK).anchor(-1, 0);
    let (x, mut y) = at;
    let wide: f64 = columns.iter().map(|c| c.1).sum();
    pdf.text((x, y), name, Style { size: 3.6, ..text }.bold());
    y += ROW + 1.0;
    let line = |pdf: &mut Pdf, y: f64, w| pdf.line(&[(x, y), (x + wide, y)], w, DIM);
    let mut left = x;
    for (title, w) in columns {
        pdf.text((left + 1.0, y), title, Style { color: DIM, ..text });
        left += w;
    }
    line(pdf, y + ROW / 2.0, 0.3);
    for row in rows {
        y += ROW;
        let mut left = x;
        for (cell, (_, w)) in row.iter().zip(columns) {
            fitted(pdf, (left + 1.0, y), cell, w - 2.0, text);
            left += w;
        }
        line(pdf, y + ROW / 2.0, 0.1);
    }
    y + 2.0 * ROW
}
/// Words that do not fit a line go to the next one.
fn wrapped(s: &str, room: f64, size: f64) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in s.split_whitespace() {
        let last = out.last().cloned().unwrap_or_default();
        let longer = if last.is_empty() {
            word.to_owned()
        } else {
            format!("{last} {word}")
        };
        if last.is_empty() || width(&longer, false) * size <= room {
            out.pop();
            out.push(longer);
        } else {
            out.push(word.to_owned());
        }
    }
    out
}
/// The fabrication drawing in words: stack, finish, impedances and notes.
pub(crate) fn page(p: &Project) -> Page<'_> {
    let (name, size) = paper("");
    let draw = move |pdf: &mut Pdf| {
        let layers = stackup(p);
        // Beside the stack is the finish, below it the rest.
        let rows: Vec<Vec<String>> = layers
            .iter()
            .map(|l| {
                let kind = match l.kind {
                    LayerKind::Copper => format!("Copper, {:.1} oz", ounces(l.thickness)),
                    LayerKind::Mask => "Solder mask".into(),
                    _ => "Dielectric".into(),
                };
                let e = l.epsilon_r.map_or(String::new(), |e| e.to_string());
                vec![
                    clean(&l.name),
                    kind,
                    format!("{:.3}", l.thickness.to_mm()),
                    e,
                ]
            })
            .collect();
        let shown = rows.len().min(24);
        let total: Nm = layers.iter().fold(Nm(0), |n, l| n + l.thickness);
        let title = match rows.len() - shown {
            0 => format!("Stackup, {} mm in all", total.to_mm()),
            n => format!("Stackup, {} mm in all; {n} more layers", total.to_mm()),
        };
        let columns = [
            ("Layer", 38.0),
            ("Material", 36.0),
            ("mm", 16.0),
            ("er", 12.0),
        ];
        table(pdf, (16.0, 20.0), &title, &columns, &rows[..shown]);
        let controlled = impedances(p);
        let own = ["Impedance", "Note"];
        let facts: Vec<Vec<String>> = fabrication(p)
            .into_iter()
            .filter(|r| !own.contains(&r.0))
            .map(|(k, v)| vec![k.to_owned(), v])
            .collect();
        let columns = [("What", 30.0), ("How", 118.0)];
        let mut y = table(pdf, (126.0, 20.0), "Finish", &columns, &facts);
        if !controlled.is_empty() {
            let row = |c: &Controlled| {
                let tracks = c.tracks();
                let tracks = tracks
                    .strip_prefix("tracks of ")
                    .unwrap_or(&tracks)
                    .to_owned();
                vec![clean(c.class), c.aim(), tracks]
            };
            let rows: Vec<_> = controlled.iter().map(row).collect();
            let columns = [("Net class", 28.0), ("Target", 52.0), ("Tracks", 68.0)];
            y = table(pdf, (126.0, y), "Controlled impedance", &columns, &rows);
        }
        let text = Style::new(2.8, INK).anchor(-1, 0);
        let notes = p.fabrication.notes.lines().map(clean);
        let notes: Vec<String> = notes.filter(|l| !l.is_empty()).collect();
        if !notes.is_empty() {
            pdf.text((126.0, y), "Notes", Style { size: 3.6, ..text }.bold());
            for l in notes.iter().flat_map(|l| wrapped(l, 146.0, 2.8)) {
                y += ROW - 0.6;
                pdf.text((127.0, y), &l, text);
            }
        }
    };
    Page {
        size,
        label: Label {
            name: "Fabrication".into(),
            scale: "none".into(),
            paper: name,
        },
        draw: Box::new(draw),
    }
}
