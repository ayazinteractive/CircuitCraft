//! Multi-channel design: one drawing used several times.
//!
//! - A sheet with `same_as` has no drawing of its own: its box is another use of that sheet. A box with `repeat` stands
//!   for that many uses at one place, numbered from 1.
//! - Every use has an id of its own that depends only on the ids of the boxes on the way to it. What is on it gets its
//!   ids from that, so a footprint keeps its symbol whatever happens to the other channels. The first use of a sheet that
//!   is not itself inside a channel keeps the ids it is drawn with: a finished board stays valid when channels are added.
//! - Uses are named after their sheet, with the number behind it when repeated (CH1, CH2). Parts on a sheet that is used
//!   more than once are called `<designator>_<channel>`, such as U1_CH2; nets `<channel>/<label>`.
//! - `Project::expanded` is the design with every use written out as a sheet. Connectivity, outputs, the board and the
//!   simulation work on that and know nothing about channels; editing commands work on the drawing.
use crate::*;

/// More uses of one box than this make no sense, and a file must not make us build millions of sheets.
pub const MAX_REPEAT: u16 = 64;
const MAX_USES: usize = 1000;
const MAX_ITEMS: usize = 500_000;
const MAX_TEXT: usize = 100_000_000;
/// In characters, for sheets and nets: every channel repeats them, in its own name and behind each designator.
pub const MAX_NAME: usize = 256;

/// One use of a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    /// The sheet it has in `Project::expanded`.
    pub id: SheetId,
    /// The sheet that holds the drawing.
    pub drawing: SheetId,
    /// Unlike the sheet's own name this one says which channel it is.
    pub name: String,
    /// Behind the designators of its parts; empty for a sheet that is used once.
    pub suffix: String,
    /// The use its box is on, and the place of the box in that sheet's `children`.
    pub parent: Option<(SheetId, usize)>,
    /// From 1 in a repeated box, else 0.
    pub number: u16,
}
/// FNV-1a: the result is written into boards, so it must never change.
fn mix(a: u128, b: u128) -> u128 {
    let bytes = a.to_be_bytes().into_iter().chain(b.to_be_bytes());
    bytes.fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d, |h, x| {
        (h ^ u128::from(x)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
    })
}
impl Use {
    fn of(&self, id: u128) -> u128 {
        if self.id == self.drawing {
            id
        } else {
            mix(self.id.0, id)
        }
    }
    /// The id that a symbol of the drawing has in this use.
    pub fn symbol(&self, id: SymbolId) -> SymbolId {
        SymbolId(self.of(id.0))
    }
    pub fn wire(&self, id: WireId) -> WireId {
        WireId(self.of(id.0))
    }
    pub fn shape(&self, id: ShapeId) -> ShapeId {
        ShapeId(self.of(id.0))
    }
    /// The sheet as it is in this use, without its boxes.
    pub fn write_out(&self, drawn: &Sheet) -> Sheet {
        let mut s = drawn.clone();
        s.name.clone_from(&self.name);
        s.children.clear();
        if !self.suffix.is_empty() {
            // "U?" is still to be numbered. With a channel behind it, it would look like a name.
            let named = |y: &&mut Symbol| !matches!(y.designator.trim(), d if d.is_empty() || d.ends_with('?'));
            for y in s.symbols.values_mut().filter(named) {
                y.designator.push_str(&self.suffix);
            }
        }
        if self.id == self.drawing {
            return s;
        }
        let symbols = std::mem::take(&mut s.symbols).into_iter();
        s.symbols = symbols.map(|(k, y)| (self.symbol(k), y)).collect();
        let wires = std::mem::take(&mut s.wires).into_iter();
        s.wires = wires.map(|(k, w)| (self.wire(k), w)).collect();
        for w in s.wires.values_mut() {
            for end in [&mut w.from, &mut w.to].into_iter().flatten() {
                end.symbol = self.symbol(end.symbol);
            }
        }
        let shapes = std::mem::take(&mut s.shapes).into_iter();
        s.shapes = shapes.map(|(k, d)| (self.shape(k), d)).collect();
        s
    }
}
/// What one more use of a sheet costs: its things with all their points, and the bytes of its texts.
fn cost(s: &Sheet) -> (usize, usize) {
    let marks = s.junctions.len() + s.no_connects.len();
    let mut n = s.symbols.len() + s.wires.len() + s.shapes.len() + s.children.len() + marks;
    let mut text = 0;
    for y in s.symbols.values() {
        n += y.fields.len();
        text += y.designator.len() + y.spice_override.as_ref().map_or(0, String::len);
        text += y
            .fields
            .iter()
            .map(|(k, v)| k.len() + v.len())
            .sum::<usize>();
    }
    for w in s.wires.values() {
        n += w.path.len();
        let ends = [&w.from, &w.to].into_iter().flatten();
        text += ends.map(|e| e.pin.len()).sum::<usize>();
        text += w.net_name.as_ref().map_or(0, String::len);
    }
    for c in &s.children {
        n += c.ports.len();
        text += c.ports.iter().map(|x| x.0.len()).sum::<usize>();
    }
    for d in s.shapes.values() {
        match &d.kind {
            DrawingKind::Poly(p) => {
                n += p.outer.len() + p.holes.iter().map(|h| h.len() + 1).sum::<usize>();
            }
            DrawingKind::Text { text: t, .. } => text += t.len(),
            DrawingKind::Seg(_) | DrawingKind::Circle { .. } => {}
        }
    }
    (n, text)
}
impl Symbol {
    /// Sets fields; an empty value removes one.
    pub fn change(&mut self, fields: &BTreeMap<String, String>) {
        for (k, x) in fields {
            if x.is_empty() {
                self.fields.remove(k);
            } else {
                self.fields.insert(k.clone(), x.clone());
            }
        }
    }
}
impl Project {
    /// The sheet that holds the drawing of this one: itself, unless it is another use of a sheet.
    pub fn drawing(&self, id: SheetId) -> SheetId {
        self.sheets.get(&id).and_then(|s| s.same_as).unwrap_or(id)
    }
    /// Is any sheet used more than once?
    pub fn has_channels(&self) -> bool {
        self.sheets
            .values()
            .any(|s| s.same_as.is_some() || s.children.iter().any(|c| c.repeat > 0))
    }
    /// Every use of every sheet, from the root down. `Err`: there is no end to them.
    fn walk(&self) -> Result<Vec<Use>, &'static str> {
        let mut count: BTreeMap<SheetId, usize> = BTreeMap::new();
        let mut placed: BTreeSet<SheetId> = BTreeSet::new();
        for c in self.sheets.values().flat_map(|s| &s.children) {
            *count.entry(self.drawing(c.sheet)).or_default() += usize::from(c.repeat.max(1));
            placed.insert(c.sheet);
        }
        let tops = self
            .sheets
            .iter()
            .filter(|(k, s)| **k != self.root && !placed.contains(k) && s.same_as.is_none())
            .map(|x| *x.0);
        let root = Some(self.root).filter(|r| self.sheets.contains_key(r));
        let mut out: Vec<Use> = root
            .into_iter()
            .chain(tops)
            .map(|id| Use {
                id,
                drawing: id,
                name: self
                    .sheets
                    .get(&id)
                    .map_or(String::new(), |s| s.name.clone()),
                suffix: String::new(),
                parent: None,
                number: 0,
            })
            .collect();
        let (mut next, mut items, mut text) = (0, 0, 0);
        let mut costs: BTreeMap<SheetId, (usize, usize)> = BTreeMap::new();
        // Of every use, the place in `out` of the one it is on.
        let mut above: Vec<Option<usize>> = vec![None; out.len()];
        // "CH 2" and the second channel of "CH" must not both make a U1_CH2.
        let mut ids: BTreeSet<SheetId> = out.iter().map(|u| u.id).collect();
        let mut taken: BTreeSet<String> = out.iter().map(|u| u.name.to_lowercase()).collect();
        let mut suffixes: BTreeSet<(SheetId, String)> = BTreeSet::new();
        while let Some(here) = out.get(next).cloned() {
            let at = next;
            next += 1;
            let Some(sheet) = self.sheets.get(&here.drawing) else {
                continue;
            };
            // Without a suffix it is the only use, which the project holds anyway.
            if !here.suffix.is_empty() {
                let one = *costs.entry(here.drawing).or_insert_with(|| cost(sheet));
                items += one.0;
                text += one.1 + here.suffix.len() * sheet.symbols.len();
            }
            if items > MAX_ITEMS {
                return Err("the channels hold more than 500000 parts, wires, points and marks");
            }
            if text > MAX_TEXT {
                return Err("the channels hold more than 100 MB of text");
            }
            let way: BTreeSet<SheetId> =
                std::iter::successors(Some(at), |i| above.get(*i).copied().flatten())
                    .filter_map(|i| out.get(i).map(|u| u.drawing))
                    .collect();
            for (i, c) in sheet.children.iter().enumerate() {
                let drawing = self.drawing(c.sheet);
                let Some(child) = self.sheets.get(&c.sheet) else {
                    continue;
                };
                if way.contains(&drawing) {
                    return Err("a sheet contains itself");
                }
                for n in 1..=c.repeat.max(1) {
                    if c.repeat > 0 && child.apart.contains(&n) {
                        continue;
                    }
                    if out.len() >= MAX_USES {
                        return Err("the channels make more than 1000 sheets");
                    }
                    let own = if n == 1 {
                        c.sheet.0
                    } else {
                        mix(c.sheet.0, n.into())
                    };
                    let mut name = child.name.trim().to_owned();
                    if c.repeat > 0 {
                        let digit = name.ends_with(|x: char| x.is_ascii_digit());
                        name = format!("{name}{}{n}", if digit { "_" } else { "" });
                    }
                    let mut suffix = here.suffix.clone();
                    if count.get(&drawing).is_some_and(|n| *n > 1) {
                        let word = name.chars();
                        let word = word.filter(|x| x.is_alphanumeric() || "_-+".contains(*x));
                        suffix = format!("{suffix}_{}", word.collect::<String>());
                    }
                    if let Some(up) = here.suffix.strip_prefix('_') {
                        name = format!("{up}.{name}");
                    }
                    let (plain, short) = (name.clone(), suffix.clone());
                    let mut again = 1;
                    while taken.contains(&name.to_lowercase())
                        || suffixes.contains(&(drawing, suffix.to_lowercase()))
                    {
                        again += 1;
                        name = format!("{plain}_{again}");
                        if !short.is_empty() {
                            suffix = format!("{short}_{again}");
                        }
                    }
                    taken.insert(name.to_lowercase());
                    suffixes.insert((drawing, suffix.to_lowercase()));
                    above.push(Some(at));
                    let id = SheetId(here.of(own));
                    if !ids.insert(id) {
                        return Err("two channels or sheets have the same id");
                    }
                    out.push(Use {
                        id,
                        drawing,
                        name,
                        suffix,
                        parent: Some((here.id, i)),
                        number: if c.repeat > 0 { n } else { 0 },
                    });
                }
            }
        }
        Ok(out)
    }
    /// Every use of every sheet: the root first, each before the ones on it.
    pub fn uses(&self) -> Vec<Use> {
        self.walk().unwrap_or_default()
    }
    /// The design with every use of a sheet written out as a sheet of its own; the project itself without channels.
    pub fn expanded(&self) -> Cow<'_, Project> {
        if !self.has_channels() {
            return Cow::Borrowed(self);
        }
        // What was read or edited has passed `check_channels`, so this has an end.
        let Ok(uses) = self.walk() else {
            return Cow::Borrowed(self);
        };
        let drawing: BTreeMap<SheetId, SheetId> = uses.iter().map(|u| (u.id, u.drawing)).collect();
        let mut sheets: BTreeMap<SheetId, Sheet> = BTreeMap::new();
        for u in &uses {
            if let Some(s) = self.sheets.get(&u.drawing) {
                let mut s = u.write_out(s);
                if !self.channels.is_empty() {
                    for (id, y) in &mut s.symbols {
                        if let Some(f) = self.channels.get(id) {
                            y.change(f);
                        }
                    }
                }
                sheets.insert(u.id, s);
            }
            let Some((parent, i)) = u.parent else {
                continue;
            };
            let up = drawing.get(&parent).and_then(|d| self.sheets.get(d));
            let c = up.and_then(|s| s.children.get(i));
            if let (Some(c), Some(s)) = (c, sheets.get_mut(&parent)) {
                s.children.push(SheetRef {
                    sheet: u.id,
                    repeat: 0,
                    channel: (u.number > 0).then_some((u.number, c.repeat)),
                    ..c.clone()
                });
            }
        }
        let mut p = self.clone();
        p.sheets = sheets;
        // They are in the sheets now.
        p.channels.clear();
        Cow::Owned(p)
    }
    /// Where a symbol of `expanded` is drawn: the use, and the symbol on its drawing.
    pub fn drawn(&self, id: SymbolId) -> Option<(Use, SymbolId)> {
        self.uses().into_iter().find_map(|u| {
            let own = self.sheets.get(&u.drawing)?;
            let k = own.symbols.keys().find(|k| u.symbol(**k) == id).copied()?;
            Some((u, k))
        })
    }
    /// A sheet that is another use has no drawing and names one that has; the channels come to an end.
    pub fn check_channels(&self) -> Result<(), String> {
        for (id, s) in &self.sheets {
            if let Some(of) = s.same_as {
                let there = self.sheets.get(&of).is_some_and(|x| x.same_as.is_none());
                if !there || *id == self.root || of == self.root {
                    return Err(format!("sheet {}: the sheet it repeats is missing", s.name));
                }
                let bare = Sheet {
                    name: s.name.clone(),
                    same_as: s.same_as,
                    apart: s.apart.clone(),
                    ..Default::default()
                };
                if *s != bare {
                    return Err(format!(
                        "sheet {}: it repeats another sheet and must be empty",
                        s.name
                    ));
                }
            }
            if s.children.iter().any(|c| c.repeat > MAX_REPEAT) {
                return Err(format!(
                    "sheet {}: a sheet box has more than {MAX_REPEAT} channels",
                    s.name
                ));
            }
            let gone = |c: &SheetRef| {
                let apart = self.sheets.get(&c.sheet).map_or(&[][..], |x| &x.apart);
                (1..=c.repeat).all(|n| apart.contains(&n))
            };
            if s.children.iter().any(|c| c.repeat > 0 && gone(c)) {
                return Err(format!("sheet {}: a sheet box has no channel left", s.name));
            }
        }
        if self.has_channels() {
            let long = |s: &&Sheet| s.name.chars().nth(MAX_NAME).is_some();
            if let Some(s) = self.sheets.values().find(long) {
                let start: String = s.name.chars().take(40).collect();
                return Err(format!(
                    "sheet {start}...: its name is longer than {MAX_NAME} characters"
                ));
            }
            self.walk()?;
        }
        Ok(())
    }
}
