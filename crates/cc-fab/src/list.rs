//! The parts list as pages of the schematic: a click on a part goes to its line, and one on its name goes back.
use crate::bom::{Bom, bom};
use crate::pdf::{Pdf, Style, width};
use crate::sheet::{DIM, INK, Label, NOT_FITTED, Page, fitted, paper};
use cc_model::*;

const ROW: f64 = 4.6;
const SIZE: f64 = 2.7;
/// Title and width of the columns, millimetres. The first is as wide as its parts are wrapped to.
const PARTS: f64 = 70.0;
const FIELDS: [(&str, f64); 4] = [
    ("Value", 44.0),
    ("Footprint", 62.0),
    ("Manufacturer", 34.0),
    ("Part number", 41.0),
];
/// The place of a part in the list, and of its symbol.
pub(crate) fn in_list(designator: &str) -> String {
    format!("part {designator}")
}
pub(crate) fn on_sheet(designator: &str) -> String {
    format!("symbol {designator}")
}
struct Entry {
    /// The parts of each line of text, with their distance from the left.
    parts: Vec<Vec<(f64, String)>>,
    cells: Vec<String>,
    count: usize,
    fitted: bool,
}
fn entries(list: &Bom) -> Vec<Entry> {
    let place = |t: &str| list.columns.iter().position(|c| c == t);
    let places = FIELDS.map(|f| place(f.0));
    let all = list.lines.iter().map(|l| {
        let (mut parts, mut left) = (vec![Vec::new()], 0.0);
        for d in &l.designators {
            let wide = width(d, false) * SIZE;
            if left + wide > PARTS - 3.0 && left > 0.0 {
                parts.push(Vec::new());
                left = 0.0;
            }
            if let Some(line) = parts.last_mut() {
                line.push((left, d.clone()));
            }
            left += wide + 1.6;
        }
        let cell = |i: &Option<usize>| i.and_then(|i| l.cells.get(i)).cloned();
        Entry {
            parts,
            cells: places.iter().map(|i| cell(i).unwrap_or_default()).collect(),
            count: l.designators.len(),
            fitted: l.fitted,
        }
    });
    all.collect()
}
pub(crate) fn pages(p: &Project) -> Result<Vec<Page<'static>>, String> {
    let (name, size) = paper("");
    // Above the title block.
    let room = ((size.1 - 10.0 - 35.0 - 26.0) / ROW) as usize;
    let mut sheets: Vec<Vec<Entry>> = Vec::new();
    let mut used = usize::MAX;
    for mut e in entries(&bom(p, &[])?) {
        // One line with more parts than a page holds goes on with the next.
        while !e.parts.is_empty() {
            if used.saturating_add(e.parts.len().min(room)) > room {
                sheets.push(Vec::new());
                used = 0;
            }
            let rest = e.parts.split_off(e.parts.len().min(room));
            used += e.parts.len();
            let next = Entry {
                parts: rest,
                cells: e.cells.clone(),
                ..e
            };
            if let Some(s) = sheets.last_mut() {
                s.push(e);
            }
            e = next;
        }
    }
    let count = sheets.len();
    let page = |(i, all): (usize, Vec<Entry>)| Page {
        size,
        label: Label {
            name: match count {
                1 => "Parts list".into(),
                _ => format!("Parts list {i}"),
            },
            scale: "none".into(),
            paper: name,
        },
        draw: Box::new(move |pdf| draw(pdf, &all)),
    };
    Ok((1..).zip(sheets).map(page).collect())
}
fn draw(pdf: &mut Pdf, all: &[Entry]) {
    let text = Style::new(SIZE, INK).anchor(-1, 0);
    let (x, mut y) = (14.0, 17.0);
    let wide = PARTS + 12.0 + FIELDS.iter().map(|f| f.1).sum::<f64>();
    let titles = [("Parts", PARTS), ("Count", 12.0)];
    let mut left = x;
    for (t, w) in titles.iter().chain(&FIELDS) {
        pdf.text((left, y), t, Style { color: DIM, ..text });
        left += w;
    }
    pdf.line(&[(x, y + ROW / 2.0), (x + wide, y + ROW / 2.0)], 0.3, DIM);
    y += ROW;
    for e in all {
        let color = if e.fitted { INK } else { NOT_FITTED };
        let text = Style { color, ..text };
        for (n, line) in e.parts.iter().enumerate() {
            let y = y + ROW * n as f64;
            for (at, d) in line {
                let (a, b) = (x + at, x + at + width(d, false) * SIZE);
                pdf.text((a, y), d, text);
                pdf.target(in_list(d), (x, y - ROW));
                pdf.link((a, y - ROW / 2.0), (b, y + ROW / 2.0), on_sheet(d));
            }
        }
        let count = match e.fitted {
            true => e.count.to_string(),
            false => "none".into(),
        };
        pdf.text((x + PARTS, y), &count, text);
        let mut left = x + PARTS + 12.0;
        for (cell, (_, w)) in e.cells.iter().zip(FIELDS) {
            fitted(pdf, (left, y), cell, w - 2.0, text);
            left += w;
        }
        y += ROW * e.parts.len() as f64;
        pdf.line(&[(x, y - ROW / 2.0), (x + wide, y - ROW / 2.0)], 0.1, DIM);
    }
}
