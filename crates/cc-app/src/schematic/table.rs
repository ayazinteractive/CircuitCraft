//! The parts table: every part of the project with its fields, edited like a spreadsheet. It takes the place of the
//! canvas while the tool "table" is active. With a variant active, edits change that variant, else the base design.
use super::set_tool;
use crate::state::AppState;
use cc_look::{Tokens, fonts};
use cc_model::*;
use cc_ui::shell::Tone;
use cc_ui::{dock, forms};
use egui::{
    Align2, Event, EventFilter, FontId, Id, Key, Pos2, Rect, Role, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

const HEAD: f32 = 28.0;
const MISSING: &str = "Missing";
/// Columns of the BOM in the order shown here, their width, and the names of the field as `plain` writes them. These are
/// the names `cc-fab` reads for the BOM, in its order.
const KNOWN: [(&str, f32, &[&str]); 6] = [
    ("Value", 120.0, &["value"]),
    ("Footprint", 210.0, &["footprint"]),
    (
        "Part number",
        150.0,
        &[
            "partnumber",
            "mpn",
            "partno",
            "manufacturerpartnumber",
            "mfrpartnumber",
            "mfgpartnumber",
        ],
    ),
    ("Manufacturer", 140.0, &["manufacturer", "mfr", "mfg"]),
    ("Description", 220.0, &["description", "desc"]),
    ("Datasheet", 160.0, &["datasheet"]),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Designator,
    Fitted,
    Quantity,
    Footprint,
    Field,
}
struct Column {
    title: String,
    kind: Kind,
    width: f32,
}
struct Row {
    /// Every unit of the row's parts.
    symbols: Vec<SymbolId>,
    parts: usize,
    fitted: bool,
    /// One for each of `Table::columns`.
    cells: Vec<String>,
}
#[derive(Clone, Default, PartialEq)]
struct View {
    filter: String,
    /// Equal parts share a row, as in the BOM.
    group: bool,
    hidden: BTreeSet<String>,
    /// Edits stay in the channel of their row.
    only: bool,
    /// Title and "downwards".
    sort: Option<(String, bool)>,
}
impl View {
    fn order(&self) -> (&str, bool) {
        let sort = self.sort.as_ref();
        sort.map_or(("Designator", false), |(title, back)| (title, *back))
    }
}
struct Edit {
    row: usize,
    column: usize,
    text: String,
    /// It opens in this frame; `true`: with the old text selected.
    start: Option<bool>,
}
#[derive(Default)]
struct Table {
    view: View,
    /// What `columns`, `rows` and `shown` were made from.
    made: Option<(Arc<Project>, View)>,
    columns: Vec<Column>,
    rows: Vec<Row>,
    /// Indices into `columns` and `rows`, in the order on screen.
    across: Vec<usize>,
    down: Vec<usize>,
    /// Two corners of the selection as (row, column) on screen; `at` is the active cell.
    from: (usize, usize),
    at: (usize, usize),
    edit: Option<Edit>,
    /// Bring the active cell into view.
    reveal: bool,
    offset: f32,
    /// Another text field had the keyboard in the last frame.
    typing: bool,
}
type Shared = Arc<Mutex<Table>>;
/// (row, column, text), as indices into `rows` and `columns`.
type Change = (usize, usize, String);

fn plain(key: &str) -> String {
    let letters = key.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}
/// The fields of the symbol that hold the column, the one in use first; a new one if there is none.
fn keys(y: &Symbol, title: &str) -> Vec<String> {
    let own = [plain(title)];
    let own = own.each_ref().map(String::as_str);
    let known = KNOWN.iter().find(|k| k.0 == title);
    let mut out: Vec<&String> = Vec::new();
    for name in known.map_or(&own[..], |k| k.2) {
        out.extend(y.fields.keys().filter(|k| plain(k) == *name));
    }
    out.sort_by_key(|k| y.fields.get(*k).is_none_or(|v| v.trim().is_empty()));
    if out.is_empty() {
        let new = if known.is_some() {
            title.to_lowercase()
        } else {
            title.into()
        };
        return vec![new];
    }
    out.into_iter().cloned().collect()
}
/// Digits count as a number, so R2 comes before R10; values with a unit prefix sort by size. Empty cells come last.
fn rank(text: &str) -> (u8, f64, String, u64) {
    let low = text.trim().to_lowercase();
    if low.is_empty() {
        return (2, 0.0, low, 0);
    }
    if let Some(v) = cc_ui::number::parse(text, "") {
        return (0, v, low, 0);
    }
    let head = low
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .to_owned();
    let number = low[head.len()..].parse().unwrap_or(0);
    (1, 0.0, head, number)
}
/// One row of a table as spreadsheets put it on the clipboard.
fn tsv(cells: &[&str]) -> String {
    let quote = |c: &&str| {
        if c.contains(['\t', '\n', '\r', '"']) {
            format!("\"{}\"", c.replace('"', "\"\""))
        } else {
            (*c).to_owned()
        }
    };
    cells.iter().map(quote).collect::<Vec<_>>().join("\t")
}
fn from_tsv(text: &str) -> Vec<Vec<String>> {
    let mut out = vec![vec![String::new()]];
    let mut chars = text.chars().peekable();
    let (mut quoted, mut start) = (false, true);
    while let Some(c) = chars.next() {
        let Some(row) = out.last_mut() else { break };
        let Some(cell) = row.last_mut() else { break };
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            _ if quoted => cell.push(c),
            '"' if start => quoted = true,
            '\t' => row.push(String::new()),
            '\r' if chars.peek() == Some(&'\n') => continue,
            '\n' | '\r' => out.push(vec![String::new()]),
            _ => cell.push(c),
        }
        start = !quoted && matches!(c, '\t' | '\n' | '\r');
    }
    // The line break after the last row is not a row.
    if out.len() > 1 && out.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
        out.pop();
    }
    out
}
fn yes(text: &str) -> Option<bool> {
    match text.trim().to_lowercase().as_str() {
        "yes" | "y" | "true" | "1" | "fitted" => Some(true),
        "no" | "n" | "false" | "0" | "dnp" | "not fitted" => Some(false),
        _ => None,
    }
}
fn symbol(p: &Project, id: SymbolId) -> Option<&Symbol> {
    p.sheets.values().find_map(|s| s.symbols.get(&id))
}
fn active(p: &Project) -> Option<(VariantId, &Variant)> {
    let id = p.active_variant?;
    Some((id, p.variants.get(&id)?))
}

impl Table {
    /// Asks for the rows if the project changed, and filters and sorts them if the view did.
    fn update(&mut self, s: &mut AppState) {
        let p = s.session.project().clone();
        let old = self.made.take();
        let same = old
            .as_ref()
            .is_some_and(|m| Arc::ptr_eq(&m.0, &p) && m.1.group == self.view.group);
        let still = old.as_ref().is_some_and(|m| m.1 == self.view);
        self.made = Some((p, self.view.clone()));
        if same && still {
            return;
        }
        let first = |r: &Row| r.symbols.first().copied().unwrap_or_default();
        // An edit must not move the row away under the cursor, so rows keep their places until the view changes.
        let place: HashMap<SymbolId, usize> = if still {
            let shown = self.down.iter().filter_map(|i| self.rows.get(*i));
            shown.enumerate().map(|(i, r)| (first(r), i)).collect()
        } else {
            HashMap::new()
        };
        let before: BTreeSet<SymbolId> = self.rows.iter().map(first).collect();
        if !same {
            self.read(s);
        }
        let hidden = &self.view.hidden;
        let shown = |c: &Column| c.kind == Kind::Designator || !hidden.contains(&c.title);
        self.across = (0..self.columns.len())
            .filter(|i| shown(&self.columns[*i]))
            .collect();
        let words = self.view.filter.to_lowercase();
        let hit = |r: &Row| {
            let text = |c: &usize| match r.cells[*c].as_str() {
                "" if missing(&self.columns[*c], r) => MISSING.to_lowercase(),
                t => t.to_lowercase(),
            };
            let all: Vec<String> = self.across.iter().map(text).collect();
            words
                .split_whitespace()
                .all(|w| all.iter().any(|c| c.contains(w)))
        };
        let known = |r: &Row| place.contains_key(&first(r));
        let was = |r: &Row| still && before.contains(&first(r));
        let keep =
            |i: &usize| known(&self.rows[*i]) || (!was(&self.rows[*i]) && hit(&self.rows[*i]));
        let mut down: Vec<usize> = (0..self.rows.len()).filter(keep).collect();
        if still {
            down.sort_by_key(|i| {
                place
                    .get(&first(&self.rows[*i]))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        } else if let (title, back) = self.view.order()
            && let Some(c) = self.columns.iter().position(|c| c.title == title)
        {
            let mut ranked: Vec<_> = down
                .iter()
                .map(|i| (rank(&self.rows[*i].cells[c]), *i))
                .collect();
            ranked.sort_by(|(a, _), (b, _)| {
                let order = a.0.cmp(&b.0).then(a.1.total_cmp(&b.1));
                let order = order.then_with(|| (&a.2, a.3).cmp(&(&b.2, b.3)));
                // Empty cells stay at the end both ways.
                if back && a.0 < 2 && b.0 < 2 {
                    order.reverse()
                } else {
                    order
                }
            });
            down = ranked.into_iter().map(|x| x.1).collect();
        }
        self.down = down;
        let last = (
            self.down.len().saturating_sub(1),
            self.across.len().saturating_sub(1),
        );
        for q in [&mut self.from, &mut self.at] {
            *q = (q.0.min(last.0), q.1.min(last.1));
        }
    }
    fn read(&mut self, s: &mut AppState) {
        let v = s
            .run("schematic.parts", json!({"group": self.view.group}))
            .unwrap_or_default();
        let texts = |v: &Value| -> Vec<String> {
            let all = v.as_array().into_iter().flatten();
            all.map(|t| t.as_str().unwrap_or_default().to_owned())
                .collect()
        };
        let titles = texts(&v["columns"]);
        let empty = Vec::new();
        let lines = v["rows"].as_array().unwrap_or(&empty);
        let cells: Vec<Vec<String>> = lines.iter().map(|l| texts(&l["cells"])).collect();
        let column = |title: &str, kind, width| Column {
            title: title.into(),
            kind,
            width,
        };
        let wide = if self.view.group { 200.0 } else { 110.0 };
        let mut columns = vec![(column("Designator", Kind::Designator, wide), None)];
        for (title, width, _) in KNOWN {
            let kind = if title == "Footprint" {
                Kind::Footprint
            } else {
                Kind::Field
            };
            let at = titles.iter().position(|t| t == title);
            columns.push((column(title, kind, width), at));
        }
        // Before the datasheet, which few look at.
        columns.insert(
            columns.len() - 1,
            (column("Fitted", Kind::Fitted, 70.0), None),
        );
        if self.view.group {
            columns.insert(1, (column("Quantity", Kind::Quantity, 80.0), None));
        }
        for (i, title) in titles.iter().enumerate() {
            if KNOWN.iter().all(|k| k.0 != title) {
                columns.push((column(title, Kind::Field, 140.0), Some(i)));
            }
        }
        columns.retain(|(c, at)| {
            c.title != "Datasheet" || at.is_some_and(|i| cells.iter().any(|r| !r[i].is_empty()))
        });
        self.rows = lines
            .iter()
            .zip(&cells)
            .map(|(l, own)| {
                let symbols: Vec<SymbolId> =
                    serde_json::from_value(l["symbols"].clone()).unwrap_or_default();
                let parts = l["designators"].as_array().map_or(0, Vec::len);
                let fitted = l["fitted"] == true;
                let cell = |(c, at): &(Column, Option<usize>)| match c.kind {
                    Kind::Designator => texts(&l["designators"]).join(", "),
                    Kind::Quantity => parts.to_string(),
                    Kind::Fitted => if fitted { "Yes" } else { "No" }.into(),
                    _ => at.and_then(|i| own.get(i)).cloned().unwrap_or_default(),
                };
                let cells = columns.iter().map(cell).collect();
                Row {
                    symbols,
                    parts,
                    fitted,
                    cells,
                }
            })
            .collect();
        self.columns = columns.into_iter().map(|c| c.0).collect();
    }
    /// The selection as (rows, columns) on screen.
    fn selection(&self) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let (a, b) = (self.from, self.at);
        let rows = a.0.min(b.0)..(a.0.max(b.0) + 1).min(self.down.len());
        (
            rows,
            a.1.min(b.1)..(a.1.max(b.1) + 1).min(self.across.len()),
        )
    }
    fn cell(&self, row: usize, column: usize) -> Option<(usize, usize)> {
        Some((*self.down.get(row)?, *self.across.get(column)?))
    }
    fn text(&self, row: usize, column: usize) -> &str {
        let at = self.cell(row, column);
        at.map_or("", |(r, c)| &self.rows[r].cells[c])
    }
    fn go(&mut self, down: isize, right: isize, extend: bool) {
        let step =
            |v: usize, by: isize, n: usize| v.saturating_add_signed(by).min(n.saturating_sub(1));
        self.at = (
            step(self.at.0, down, self.down.len()),
            step(self.at.1, right, self.across.len()),
        );
        if !extend {
            self.from = self.at;
        }
        self.reveal = true;
    }
    fn copy(&self) -> String {
        let (rows, columns) = self.selection();
        let line = |r| tsv(&columns.clone().map(|c| self.text(r, c)).collect::<Vec<_>>());
        rows.map(line).collect::<Vec<_>>().join("\n")
    }
    /// Pastes at the top left of the selection. A selection that is a multiple of the copied cells is filled with them.
    fn paste(&self, s: &mut AppState, text: &str) {
        let cells = from_tsv(text);
        let (rows, columns) = self.selection();
        let (h, w) = (cells.len(), cells.iter().map(Vec::len).max().unwrap_or(0));
        if rows.is_empty() || columns.is_empty() || w == 0 {
            return;
        }
        let size = |sel: usize, n: usize| if sel.is_multiple_of(n) { sel } else { n };
        let (h2, w2) = (size(rows.len(), h), size(columns.len(), w));
        let mut set = Vec::new();
        for r in 0..h2 {
            for c in 0..w2 {
                if let (Some((i, k)), Some(t)) = (
                    self.cell(rows.start + r, columns.start + c),
                    cells[r % h].get(c % w),
                ) {
                    set.push((i, k, t.clone()));
                }
            }
        }
        let out = (rows.start + h2)
            .saturating_sub(self.down.len())
            .max((columns.start + w2).saturating_sub(self.across.len()));
        if self.write(s, set) && out > 0 {
            s.notice =
                Some("Some of the pasted cells lie outside the table and were left out.".into());
        }
    }
    /// Copies the first selected row into the others; with one row selected, the row above into it.
    fn fill_down(&self, s: &mut AppState) {
        let (rows, columns) = self.selection();
        let (from, to) = if rows.len() == 1 {
            (rows.start.checked_sub(1), rows)
        } else {
            (Some(rows.start), rows.start + 1..rows.end)
        };
        let Some(from) = from else { return };
        let of = |r| {
            columns
                .clone()
                .filter_map(move |c| Some((self.cell(r, c)?, self.text(from, c).to_owned())))
        };
        let set = to.flat_map(of).map(|((r, c), t)| (r, c, t)).collect();
        self.write(s, set);
    }
    fn clear(&self, s: &mut AppState) {
        let (rows, columns) = self.selection();
        let of = |r| columns.clone().filter_map(move |c| self.cell(r, c));
        let set = rows
            .flat_map(of)
            .filter(|(_, c)| matches!(self.columns[*c].kind, Kind::Field | Kind::Footprint));
        self.write(s, set.map(|(r, c)| (r, c, String::new())).collect());
    }
    fn set_fitted(&self, s: &mut AppState, on: bool) {
        let Some(c) = self.columns.iter().position(|c| c.kind == Kind::Fitted) else {
            return;
        };
        let rows = self.selection().0.filter_map(|r| self.down.get(r));
        let text = if on { "Yes" } else { "No" };
        self.write(s, rows.map(|r| (*r, c, text.to_owned())).collect());
    }
    /// Applies the changes as one undo step. `false`: nothing was changed, and a notice says why if that is an error.
    fn write(&self, s: &mut AppState, set: Vec<Change>) -> bool {
        let project = s.session.project().clone();
        // The rows are the parts of the channels.
        let p = project.expanded();
        let variant = active(&p).map(|v| v.0);
        // Symbols that change alike share a command.
        let mut fields: BTreeMap<SymbolId, BTreeMap<String, String>> = BTreeMap::new();
        let mut fitted: BTreeMap<SymbolId, bool> = BTreeMap::new();
        let mut footprints: BTreeMap<String, Vec<SymbolId>> = BTreeMap::new();
        for (r, c, text) in set {
            let (row, column) = (&self.rows[r], &self.columns[c]);
            let text = text.trim();
            if row.cells[c] == text {
                continue;
            }
            let fixed = match column.kind {
                Kind::Quantity => Some("The quantity follows from the parts."),
                Kind::Designator if row.parts > 1 => {
                    Some("Show one row for each part to change designators.")
                }
                Kind::Designator | Kind::Footprint if variant.is_some() => Some(
                    "Designators and footprints are the same in every variant. Switch to the base design to change them.",
                ),
                _ => None,
            };
            if let Some(why) = fixed {
                s.notice = Some(why.into());
                return false;
            }
            match column.kind {
                Kind::Fitted => {
                    let Some(on) = yes(text) else {
                        s.notice = Some(format!(
                            "\"{text}\" is not an answer to Fitted. Use yes or no."
                        ));
                        return false;
                    };
                    fitted.extend(row.symbols.iter().map(|id| (*id, on)));
                }
                Kind::Footprint => footprints
                    .entry(text.into())
                    .or_default()
                    .extend(&row.symbols),
                Kind::Designator => {
                    for id in &row.symbols {
                        fields
                            .entry(*id)
                            .or_default()
                            .insert("designator".into(), text.into());
                    }
                }
                _ => {
                    for id in &row.symbols {
                        let Some(y) = symbol(&p, *id) else { continue };
                        let own = fields.entry(*id).or_default();
                        for (i, k) in keys(y, &column.title).into_iter().enumerate() {
                            own.insert(k, if i == 0 { text.into() } else { String::new() });
                        }
                    }
                }
            }
        }
        let mut cmds: Vec<(String, Value)> = Vec::new();
        if let Some(id) = variant {
            let mut same: BTreeMap<_, Vec<SymbolId>> = BTreeMap::new();
            let all: BTreeSet<SymbolId> = fields.keys().chain(fitted.keys()).copied().collect();
            for y in all {
                let what = (fields.remove(&y).unwrap_or_default(), fitted.get(&y));
                same.entry(what).or_default().push(y);
            }
            for ((fields, fitted), symbols) in same {
                let q = json!({"id": id, "symbols": symbols, "fields": fields, "fitted": fitted});
                cmds.push(("variant.assign".into(), q));
            }
        } else {
            for (y, on) in fitted {
                let dnp = if on { "" } else { "yes" };
                fields
                    .entry(y)
                    .or_default()
                    .insert("dnp".into(), dnp.into());
            }
            if self.view.only && project.has_channels() {
                // "R1_CH2" is on a sheet with several uses, "R1" is not.
                let many: BTreeSet<SheetId> = (project.uses().iter())
                    .filter(|u| !u.suffix.is_empty())
                    .map(|u| u.id)
                    .collect();
                let own = |y: &SymbolId| {
                    let mut all = p.sheets.iter();
                    all.any(|(k, s)| many.contains(k) && s.symbols.contains_key(y))
                };
                let mine: Vec<SymbolId> = fields.keys().copied().filter(own).collect();
                if footprints.values().flatten().any(own)
                    || mine.iter().any(|y| fields[y].contains_key("designator"))
                {
                    s.notice = Some("Designators and footprints are the same in every channel. Let edits change every channel for that.".into());
                    return false;
                }
                let mut same: BTreeMap<_, Vec<SymbolId>> = BTreeMap::new();
                for y in mine {
                    same.entry(fields.remove(&y).unwrap_or_default())
                        .or_default()
                        .push(y);
                }
                for (mut fields, symbols) in same {
                    let fitted = fields.remove("dnp").map(|x| x.is_empty());
                    let q = json!({"symbols": symbols, "fields": fields, "fitted": fitted});
                    cmds.push(("channel.assign".into(), q));
                }
            }
            // The base design has one drawing for all channels.
            let mut drawn: BTreeMap<SymbolId, BTreeMap<String, String>> = BTreeMap::new();
            for (y, mut f) in fields {
                let there = project.has_channels().then(|| project.drawn(y)).flatten();
                if let Some((u, _)) = &there
                    && let Some(d) = f.get_mut("designator")
                    && let Some(own) = d.strip_suffix(u.suffix.as_str())
                {
                    *d = own.into();
                }
                drawn.entry(there.map_or(y, |x| x.1)).or_default().extend(f);
            }
            for ids in footprints.values_mut().filter(|_| project.has_channels()) {
                let own = ids.iter().filter_map(|y| project.drawn(*y));
                *ids = own
                    .map(|x| x.1)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
            }
            let mut same: BTreeMap<_, Vec<SymbolId>> = BTreeMap::new();
            for (y, f) in drawn {
                same.entry(f).or_default().push(y);
            }
            for (fields, ids) in same {
                cmds.push((
                    "schematic.set_fields".into(),
                    json!({"ids": ids, "fields": fields}),
                ));
            }
            for (footprint, ids) in footprints {
                cmds.push((
                    "schematic.set_footprint".into(),
                    json!({"ids": ids, "footprint": footprint}),
                ));
            }
        }
        !cmds.is_empty() && s.batch(&cmds).is_some()
    }
    /// Takes the variant's changes of the selected cells back.
    fn use_base(&self, s: &mut AppState) {
        let project = s.session.project().clone();
        let p = project.expanded();
        let Some((id, v)) = active(&p) else { return };
        let (rows, columns) = self.selection();
        let mut cmds = Vec::new();
        for (r, c) in rows.flat_map(|r| columns.clone().filter_map(move |c| self.cell(r, c))) {
            for y in &self.rows[r].symbols {
                let q = match self.columns[c].kind {
                    _ if !changed(v, y, &self.columns[c]) => continue,
                    Kind::Fitted => {
                        let on = symbol(&p, *y).is_some_and(super::props::fitted);
                        json!({"id": id, "symbols": [y], "fitted": on})
                    }
                    _ => {
                        let mine = overrides(v, y, &self.columns[c].title);
                        let none: BTreeMap<&String, Option<()>> = mine.map(|k| (k, None)).collect();
                        json!({"id": id, "symbols": [y], "fields": none})
                    }
                };
                cmds.push(("variant.assign".to_string(), q));
            }
        }
        if !cmds.is_empty() {
            s.batch(&cmds);
        }
    }
}
/// The fields of the column that the variant changes on the symbol.
fn overrides<'a>(v: &'a Variant, y: &SymbolId, title: &str) -> impl Iterator<Item = &'a String> {
    let own = plain(title);
    let names = KNOWN.iter().find(|k| k.0 == title).map(|k| k.2);
    let fields = v.fields.get(y).into_iter().flat_map(BTreeMap::keys);
    fields.filter(move |k| names.map_or(plain(k) == own, |n| n.contains(&plain(k).as_str())))
}
fn changed(v: &Variant, y: &SymbolId, c: &Column) -> bool {
    match c.kind {
        Kind::Fitted => {
            v.not_fitted.contains(y) || v.fields.get(y).is_some_and(|f| f.contains_key("dnp"))
        }
        Kind::Field => overrides(v, y, &c.title).next().is_some(),
        _ => false,
    }
}
/// Is an empty cell a gap to fill? A part that is not fitted needs no part number.
fn missing(c: &Column, r: &Row) -> bool {
    c.kind == Kind::Footprint || (c.title == "Part number" && r.fitted)
}

pub(super) fn show(ui: &mut Ui, s: &mut AppState) {
    let key = Id::unique("schematic.table");
    let shared = ui.data_mut(|d| d.get_temp_mut_or_default::<Shared>(key).clone());
    let mut guard = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let t = &mut *guard;
    let tk = Tokens::get(ui.ctx());
    let grid = key.with("grid");
    let revision = s.session.revision();
    t.update(s);
    let menu = egui::Popup::is_any_open(ui.ctx());
    if ui.memory(|m| m.has_focus(grid)) {
        keys_of_grid(ui, t, s);
        t.update(s);
    } else if t.edit.is_none() && !menu && !t.typing && ui.input(|i| i.key_pressed(Key::Escape)) {
        set_tool(s, "select");
    }
    ui.painter().rect_filled(ui.max_rect(), 0.0, tk.panel);
    ui.spacing_mut().item_spacing.y = 0.0;
    bar(ui, t, s);
    t.update(s);
    notes(ui, t, s);
    if t.rows.is_empty() {
        dock::empty(
            ui,
            "The schematic has no parts yet. Close the table and place some.",
            None,
        );
    } else if t.down.is_empty() {
        dock::empty(ui, "No part matches the filter.", None);
    } else {
        let mut area = ui.available_rect_before_wrap();
        area.max.y -= Tokens::ROW;
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| cells(ui, t, s, grid));
        footer(ui, t, area);
    }
    // The cells take the keyboard when nothing else wants it.
    let focused = ui.memory(|m| m.focused());
    if focused.is_none() && t.edit.is_none() && s.schematic.tool == "table" {
        ui.memory_mut(|m| m.request_focus(grid));
    }
    t.typing = focused.is_some_and(|id| id != grid) && ui.ctx().text_edit_focused();
    if s.session.revision() != revision {
        ui.ctx().request_repaint();
    }
}
/// Title, filter, choice of rows and columns, variants. Without room for one line the variants get a second one.
fn bar(ui: &mut Ui, t: &mut Table, s: &mut AppState) {
    let tk = Tokens::get(ui.ctx());
    let narrow = ui.available_width() < 900.0;
    let height = Tokens::HEADER * if narrow { 2.0 } else { 1.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, tk.border));
    let (first, last) = rect.split_top_bottom_at_y(rect.top() + Tokens::HEADER);
    let second = narrow.then_some(last.shrink2(vec2(Tokens::PAD, 6.0)));
    let inner = first.shrink2(vec2(Tokens::PAD, 6.0));
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut left = ui.new_child(UiBuilder::new().max_rect(inner).layout(layout));
    let ui = &mut left;
    ui.spacing_mut().item_spacing.x = Tokens::GAP;
    let title = egui::RichText::new("Parts").font(fonts::semibold(ui.ctx(), Tokens::HEADING));
    ui.label(title.color(tk.text));
    sized(ui, 220.0, |ui| {
        forms::search_field(ui, "Filter parts", &mut t.view.filter);
    });
    let rows = if t.view.group {
        "One row for each part"
    } else {
        "Group equal parts"
    };
    if forms::push_button(ui, rows, false) {
        t.view.group = !t.view.group;
    }
    let mut hit = false;
    let r = ui
        .scope(|ui| hit = forms::push_button(ui, "Columns", false))
        .response;
    let command = hit.then_some(egui::SetOpenCommand::Toggle);
    egui::Popup::from_response(&r)
        .id(ui.scope_id().with("columns"))
        .open_memory(command)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(200.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for c in t.columns.iter().filter(|c| c.kind != Kind::Designator) {
                    let mut on = !t.view.hidden.contains(&c.title);
                    if forms::check_row(ui, &c.title, &mut on) && !t.view.hidden.remove(&c.title) {
                        t.view.hidden.insert(c.title.clone());
                    }
                }
            });
        });
    if forms::push_button(ui, "Fill down", false) {
        t.fill_down(s);
    }
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(layout, |ui| {
        if forms::icon_push(ui, "close", "Close the table (Esc)") {
            set_tool(s, "select");
        }
        if !narrow {
            variants(ui, s);
        }
    });
    if let Some(at) = second {
        ui.scope_builder(UiBuilder::new().max_rect(at).layout(layout), |ui| {
            ui.spacing_mut().item_spacing.x = Tokens::GAP;
            variants(ui, s);
        });
    }
}
fn sized(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(width, Tokens::CONTROL), layout, |ui| {
        ui.set_min_width(width);
        add(ui);
    });
}
/// From right to left.
fn variants(ui: &mut Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    let now = active(&p);
    if forms::icon_push(ui, "plus", "New variant") {
        let name = (p.variants.len() + 1..)
            .map(|n| format!("Variant {n}"))
            .find(|n| p.variants.values().all(|v| !v.name.eq_ignore_ascii_case(n)));
        let depth = s.session.undo_depth();
        if let Some(v) = s.run("variant.set", json!({"name": name})) {
            s.run("variant.activate", json!({"id": v["id"]}));
            s.session.squash(depth);
        }
        return;
    }
    let ids: Vec<VariantId> = p.variants.keys().copied().collect();
    let mut names = vec!["Base design"];
    names.extend(p.variants.values().map(|v| v.name.as_str()));
    let at = ids.iter().position(|id| Some(*id) == now.map(|n| n.0));
    let mut i = at.map_or(0, |i| i + 1);
    sized(ui, 260.0, |ui| {
        if forms::choice_row(ui, "Variant", &names, &mut i) {
            let id = i.checked_sub(1).and_then(|i| ids.get(i));
            s.run("variant.activate", json!({"id": id}));
        }
    });
}
/// Which design the edits change, and what is missing.
fn notes(ui: &mut Ui, t: &mut Table, s: &mut AppState) {
    let p = s.session.project().clone();
    if p.has_channels() && active(&p).is_none() {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(Tokens::PAD);
            sized(ui, 420.0, |ui| {
                let mut now = usize::from(t.view.only);
                let ways = ["Every channel", "The channel of the row"];
                forms::segmented_row(ui, "Edits change", &ways, &mut now);
                t.view.only = now == 1;
            });
        });
        if t.view.only || !p.channels.is_empty() {
            let text = "A dot marks what one channel has of its own. The value of the drawing takes that back.";
            dock::note(ui, Tone::Plain, text);
        }
    }
    if let Some((id, v)) = active(&p) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = Tokens::GAP;
            ui.add_space(Tokens::PAD);
            sized(ui, 300.0, |ui| {
                let mut name = v.name.clone();
                ui.push_id(id.0, |ui| {
                    if forms::text_row(ui, "Variant name", &mut name) && name != v.name {
                        s.run("variant.set", json!({"id": id, "name": name}));
                    }
                });
            });
            if forms::push_button(ui, "Use base values", false) {
                t.use_base(s);
            }
            if forms::push_button(ui, "Delete variant", false) {
                s.run("variant.delete", json!({"id": id}));
            }
        });
        let text = format!(
            "Edits here change only the variant {}; a dot marks what differs. Designators, footprints and everything outside this table belong to the base design.",
            v.name
        );
        dock::note(ui, Tone::Plain, &text);
    }
    let gaps = |title: &str| {
        let c = t.columns.iter().position(|c| c.title == title);
        let open = |r: &&Row| c.is_some_and(|c| r.cells[c].is_empty() && missing(&t.columns[c], r));
        t.rows.iter().filter(open).map(|r| r.parts).sum::<usize>()
    };
    let (footprint, number) = (gaps("Footprint"), gaps("Part number"));
    if footprint + number > 0 {
        let count = |n: usize, what: &str| match n {
            0 => None,
            1 => Some(format!("1 part has no {what}")),
            n => Some(format!("{n} parts have no {what}")),
        };
        let open = [count(footprint, "footprint"), count(number, "part number")];
        let open: Vec<_> = open.into_iter().flatten().collect();
        let text = format!(
            "{}. Type \"missing\" in the filter to see them.",
            open.join(", ")
        );
        dock::note(ui, Tone::Warning, &text);
    }
}
fn footer(ui: &mut Ui, t: &Table, area: Rect) {
    let tk = Tokens::get(ui.ctx());
    let y = area.bottom() + Tokens::ROW / 2.0;
    ui.painter()
        .hline(area.x_range(), area.bottom(), Stroke::new(1.0, tk.border));
    let font = FontId::proportional(Tokens::SMALL);
    let (rows, columns) = t.selection();
    let parts: usize = t.down.iter().map(|r| t.rows[*r].parts).sum();
    let left = format!(
        "{}, {}. Selected: {} × {}",
        cc_look::text::count(t.down.len(), "row"),
        cc_look::text::count(parts, "part"),
        rows.len(),
        columns.len()
    );
    let p = ui.painter();
    p.text(
        pos2(area.left() + Tokens::PAD, y),
        Align2::LEFT_CENTER,
        left,
        font.clone(),
        tk.text_dim,
    );
    let key = cc_ui::shell::keycap;
    let keys = format!(
        "Enter or type to edit   {} copy   {} paste   {} fill down   Space fitted",
        key("Cmd+C"),
        key("Cmd+V"),
        key("Cmd+D")
    );
    p.text(
        pos2(area.right() - Tokens::PAD, y),
        Align2::RIGHT_CENTER,
        keys,
        font,
        tk.text_dim,
    );
}
/// Keys while the cells have the keyboard and none is being edited.
fn keys_of_grid(ui: &mut Ui, t: &mut Table, s: &mut AppState) {
    for id in ["edit.undo", "edit.redo"] {
        if s.prefs.take(ui.ctx(), id) {
            s.run(id, json!({}));
            return;
        }
    }
    let page = (ui.available_height() / Tokens::ROW) as isize - 4;
    let events = ui.input_mut(|i| {
        let ours = |e: &Event| {
            matches!(
                e,
                Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Key { .. }
            )
        };
        let (ours, rest) = std::mem::take(&mut i.events)
            .into_iter()
            .partition::<Vec<_>, _>(ours);
        i.events = rest;
        ours
    });
    let whole = isize::MAX;
    for e in events {
        let fitted = t
            .across
            .get(t.at.1)
            .is_some_and(|c| t.columns[*c].kind == Kind::Fitted);
        match e {
            Event::Copy => ui.ctx().copy_text(t.copy()),
            Event::Cut => {
                ui.ctx().copy_text(t.copy());
                t.clear(s);
            }
            Event::Paste(text) => t.paste(s, &text),
            Event::Text(text) if text == " " => {
                let now = t
                    .cell(t.at.0, t.at.1)
                    .is_some_and(|(r, _)| t.rows[r].fitted);
                t.set_fitted(s, !now);
            }
            Event::Text(text) if !fitted && !text.chars().any(char::is_control) => {
                match &mut t.edit {
                    Some(e) => e.text += &text,
                    None => {
                        t.edit = Some(Edit {
                            row: t.at.0,
                            column: t.at.1,
                            text,
                            start: Some(false),
                        })
                    }
                }
            }
            Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } => match key {
                Key::ArrowDown => t.go(if m.command { whole } else { 1 }, 0, m.shift),
                Key::ArrowUp => t.go(if m.command { -whole } else { -1 }, 0, m.shift),
                Key::ArrowRight => t.go(0, if m.command { whole } else { 1 }, m.shift),
                Key::ArrowLeft => t.go(0, if m.command { -whole } else { -1 }, m.shift),
                Key::PageDown => t.go(page, 0, m.shift),
                Key::PageUp => t.go(-page, 0, m.shift),
                Key::Home => t.go(0, -whole, m.shift),
                Key::End => t.go(0, whole, m.shift),
                Key::A if m.command => {
                    t.at = (0, 0);
                    t.from = (
                        t.down.len().saturating_sub(1),
                        t.across.len().saturating_sub(1),
                    );
                }
                Key::D if m.command => t.fill_down(s),
                Key::Delete | Key::Backspace => t.clear(s),
                Key::Enter | Key::F2 if !fitted => begin(t),
                Key::Escape => set_tool(s, "select"),
                _ => {}
            },
            _ => {}
        }
        // What was typed after a change belongs to the new rows.
        t.update(s);
    }
}
fn begin(t: &mut Table) {
    let text = t.text(t.at.0, t.at.1).to_owned();
    t.edit = Some(Edit {
        row: t.at.0,
        column: t.at.1,
        text,
        start: Some(true),
    });
}
/// Header and rows.
fn cells(ui: &mut Ui, t: &mut Table, s: &mut AppState, grid: Id) {
    let tk = Tokens::get(ui.ctx());
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::hover());
    let need: f32 = t.across.iter().map(|c| t.columns[*c].width).sum();
    // Wide windows give every column its share of the rest.
    let grow = ((head.width() - 12.0) / need.max(1.0)).max(1.0);
    let mut x = vec![0.0];
    for c in &t.across {
        x.push(x[x.len() - 1] + t.columns[*c].width * grow);
    }
    let size = vec2(x[x.len() - 1], t.down.len() as f32 * Tokens::ROW);
    let rect_of = |origin: Pos2, row: usize, c: usize| {
        let y = origin.y + row as f32 * Tokens::ROW;
        Rect::from_min_max(
            pos2(origin.x + x[c], y),
            pos2(origin.x + x[c + 1], y + Tokens::ROW),
        )
    };
    let project = s.session.project().clone();
    // Without a variant the dots show what single channels have of their own.
    let own = Variant {
        fields: project.channels.clone(),
        ..Default::default()
    };
    let variant = active(&project).map(|v| v.1).or(Some(&own));
    let area = ScrollArea::both()
        .id_salt("parts")
        .auto_shrink([false, false]);
    let out = area.show_viewport(ui, |ui, view| {
        let origin = ui.max_rect().min;
        ui.set_min_size(size);
        let whole = Rect::from_min_size(origin, size);
        let seen = whole.intersect(ui.clip_rect());
        let r = ui.interact(seen, grid, Sense::click_and_drag());
        let hit = |q: Pos2| {
            let row = ((q.y - origin.y) / Tokens::ROW).max(0.0) as usize;
            let c = x.iter().skip(1).filter(|e| origin.x + **e <= q.x).count();
            (row.min(t.down.len() - 1), c.min(t.across.len() - 1))
        };
        let pointer = r.interact_pointer_pos().map(|q| (q, hit(q)));
        let pressed = r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
        if let Some((_, at)) = pointer.filter(|_| pressed) {
            t.at = at;
            if !ui.input(|i| i.modifiers.shift) {
                t.from = at;
            }
            ui.memory_mut(|m| m.request_focus(grid));
        } else if let Some((_, at)) = pointer.filter(|_| r.dragged_by(egui::PointerButton::Primary))
        {
            t.reveal |= t.at != at;
            t.at = at;
        }
        let mut toggle = false;
        if let Some((q, at)) = pointer.filter(|_| r.clicked()) {
            let c = &t.columns[t.across[at.1]];
            toggle = c.kind == Kind::Fitted && q.x < rect_of(origin, at.0, at.1).left() + 28.0;
        }
        if r.double_clicked() && !toggle && t.columns[t.across[t.at.1]].kind != Kind::Fitted {
            begin(t);
        }
        if toggle {
            let now = t.rows[t.down[t.at.0]].fitted;
            t.set_fitted(s, !now);
        }
        r.widget_info(|| {
            let what = &t.columns[t.across[t.at.1]].title;
            let text = format!("{what} of {}", t.rows[t.down[t.at.0]].cells[0]);
            let mut info = WidgetInfo::labeled(Role::Grid, true, text);
            info.current_text_value = Some(t.text(t.at.0, t.at.1).to_owned());
            info
        });
        let focus = r.has_focus();
        if focus {
            // Letters start an edit, so the shortcuts of the app must see a text field here.
            if !ui.ctx().text_edit_focused() {
                egui::text_edit::TextEditState::default().store(ui.ctx(), grid);
            }
            let ours = EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(grid, ours));
        }
        if std::mem::take(&mut t.reveal) {
            ui.scroll_to_rect(rect_of(origin, t.at.0, t.at.1), None);
        }
        let (rows, columns) = t.selection();
        let first = (view.top() / Tokens::ROW).max(0.0) as usize;
        let last = ((view.bottom() / Tokens::ROW).ceil() as usize).min(t.down.len());
        for (i, down) in t.down.iter().enumerate().take(last).skip(first) {
            let row = &t.rows[*down];
            for (n, c) in t.across.iter().enumerate() {
                let rect = rect_of(origin, i, n);
                if !seen.intersects(rect) {
                    continue;
                }
                let on = rows.contains(&i) && columns.contains(&n);
                if on {
                    ui.painter().rect_filled(rect, 0.0, tk.accent_soft);
                }
                let differs = variant
                    .is_some_and(|v| row.symbols.iter().any(|y| changed(v, y, &t.columns[*c])));
                paint(ui, rect, &t.columns[*c], row, &row.cells[*c], differs);
            }
            let y = origin.y + (i + 1) as f32 * Tokens::ROW;
            ui.painter()
                .hline(seen.x_range(), y, Stroke::new(1.0, tk.border));
        }
        if t.edit.is_none() {
            let ink = if focus { tk.accent } else { tk.control_border };
            let rect = rect_of(origin, t.at.0, t.at.1);
            ui.painter()
                .rect_stroke(rect, 2.0, Stroke::new(1.5, ink), StrokeKind::Inside);
        }
        if let Some(e) = &t.edit {
            let rect = rect_of(
                origin,
                e.row.min(t.down.len() - 1),
                e.column.min(t.across.len() - 1),
            );
            field(ui, t, s, rect, grid);
        }
    });
    t.offset = out.state.clamped_offset().x;
    header(ui, t, head, &x);
}
fn header(ui: &mut Ui, t: &mut Table, head: Rect, x: &[f32]) {
    let tk = Tokens::get(ui.ctx());
    let mut ui = ui.new_child(UiBuilder::new().max_rect(head));
    ui.set_clip_rect(head.intersect(ui.clip_rect()));
    ui.painter().rect_filled(head, 0.0, tk.panel_header);
    for (n, c) in t.across.iter().enumerate() {
        let c = &t.columns[*c];
        let left = head.left() - t.offset;
        let rect = Rect::from_x_y_ranges(left + x[n]..=left + x[n + 1], head.y_range());
        if !rect.intersects(head) {
            continue;
        }
        let r = ui.interact(rect, ui.scope_id().with(("sort", &c.title)), Sense::click());
        let now = Some(t.view.order()).filter(|o| o.0 == c.title).map(|o| o.1);
        r.widget_info(|| WidgetInfo::selected(Role::ColumnHeader, true, now.is_some(), &c.title));
        if r.clicked() {
            t.view.sort = Some((c.title.clone(), now == Some(false)));
        }
        let ink = if now.is_some() || r.hovered() {
            tk.text
        } else {
            tk.text_dim
        };
        let font = fonts::medium(ui.ctx(), Tokens::SMALL);
        let used = line(&ui, rect, 8.0, &c.title, font, ink);
        if let Some(back) = now {
            let at = pos2(rect.left() + 8.0 + used + 10.0, rect.center().y);
            let icon = if back { "chevron_down" } else { "chevron_up" };
            cc_look::icons::paint(
                &ui,
                Rect::from_center_size(at, vec2(10.0, 10.0)),
                icon,
                tk.text_dim,
            );
        }
        if r.has_focus() {
            ui.painter()
                .rect_stroke(rect, 2.0, Stroke::new(1.5, tk.accent), StrokeKind::Inside);
        }
    }
    ui.painter()
        .hline(head.x_range(), head.bottom(), Stroke::new(1.0, tk.border));
}
/// One line of text in a cell, cut with "…". Returns its width.
fn line(ui: &Ui, rect: Rect, left: f32, text: &str, font: FontId, ink: egui::Color32) -> f32 {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - left - 6.0).max(0.0));
    let galley = ui.painter().layout_job(job);
    let size = galley.size();
    let at = pos2(rect.left() + left, rect.center().y - size.y / 2.0);
    ui.painter().galley(at, galley, ink);
    size.x
}
fn paint(ui: &Ui, rect: Rect, c: &Column, row: &Row, text: &str, differs: bool) {
    let tk = Tokens::get(ui.ctx());
    if differs {
        let at = pos2(rect.right() - 7.0, rect.center().y);
        ui.painter().circle_filled(at, 2.5, tk.accent);
    }
    let ink = if row.fitted { tk.text } else { tk.text_dim };
    if c.kind == Kind::Fitted {
        let mark =
            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(14.0, 14.0));
        let (fill, edge) = if row.fitted {
            (tk.accent_fill, tk.accent_fill)
        } else {
            (tk.control_fill, tk.control_border)
        };
        ui.painter()
            .rect(mark, 3.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        if row.fitted {
            cc_look::icons::paint(ui, mark.shrink(1.5), "check", tk.on_accent);
        }
    } else if text.is_empty() && missing(c, row) {
        line(ui, rect, 8.0, MISSING, fonts::body(), tk.warning);
    } else {
        let mono = matches!(c.kind, Kind::Quantity) || c.title == "Value";
        let font = if mono { fonts::mono() } else { fonts::body() };
        line(ui, rect, 8.0, text, font, ink);
    }
}
/// The cell being edited. Enter and Tab apply and go on, Escape goes back, losing the keyboard applies.
fn field(ui: &mut Ui, t: &mut Table, s: &mut AppState, rect: Rect, grid: Id) {
    let tk = Tokens::get(ui.ctx());
    let Some(mut e) = t.edit.take() else { return };
    let id = grid.with("edit");
    ui.painter().rect_filled(rect, 0.0, tk.control_fill);
    if let Some(all) = e.start.take() {
        let end = egui::text::CCursor::new(e.text.chars().count());
        let from = if all {
            egui::text::CCursor::new(0)
        } else {
            end
        };
        let mut state = egui::text_edit::TextEditState::default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(from, end)));
        state.store(ui.ctx(), id);
        ui.memory_mut(|m| m.request_focus(id));
    }
    // egui would give the keyboard to the next widget, not to the next cell.
    let mut tab = false;
    ui.input_mut(|i| {
        let ours = |e: &Event| {
            matches!(
                e,
                Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    ..
                }
            )
        };
        tab = i.events.iter().any(ours);
        i.events.retain(|e| !ours(e));
    });
    let edit = egui::TextEdit::singleline(&mut e.text)
        .lock_focus(true)
        .id(id)
        .font(fonts::body())
        .text_color(tk.text)
        .align(Align2::LEFT_CENTER)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 0)));
    let r = ui.put(rect, edit);
    ui.painter()
        .rect_stroke(rect, 2.0, Stroke::new(1.5, tk.accent), StrokeKind::Inside);
    if r.has_focus() && !tab {
        t.edit = Some(e);
        return;
    }
    let (escape, enter, back) = ui.input(|i| {
        let hit = |k| i.key_pressed(k);
        (hit(Key::Escape), hit(Key::Enter), i.modifiers.shift)
    });
    if let Some((row, column)) = t.cell(e.row, e.column).filter(|_| !escape) {
        t.write(s, vec![(row, column, e.text)]);
    }
    if enter || tab || escape {
        let by = if back { -1 } else { 1 };
        if !escape {
            t.go(if enter { by } else { 0 }, if tab { by } else { 0 }, false);
        }
        ui.memory_mut(|m| m.request_focus(grid));
    }
}

#[cfg(test)]
mod tests;
