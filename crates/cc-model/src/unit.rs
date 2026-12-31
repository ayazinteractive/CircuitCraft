//! Parts drawn in several pieces, such as the two amplifiers of an LM358 and its supply pins.
use crate::*;

/// One separately placed piece of a part. Its pins carry its number, which is its place in `Part::units` from 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PartUnit {
    /// Empty for just the letter.
    #[serde(default)]
    pub name: String,
    /// Where the unit's origin is when the whole part is one symbol.
    pub at: Pt,
    pub drawings: Vec<Drawing>,
}

/// Units stand on this grid in the whole symbol, so their pins stay on the pin grid.
const STEP: i64 = 2_540_000;

/// 1 is "A", 27 is "AA"; the whole part has no letter.
pub fn unit_letter(unit: u8) -> String {
    let c = |n: u8| char::from(b'A' + n % 26);
    match unit.checked_sub(1) {
        None => String::new(),
        Some(i) if i < 26 => c(i).into(),
        Some(i) => [c(i / 26 - 1), c(i)].iter().collect(),
    }
}
impl DrawingKind {
    /// The points that define it; of a circle its corners.
    pub fn each_point(&mut self, mut f: impl FnMut(&mut Pt)) {
        match self {
            DrawingKind::Seg(Seg::Line { a, b }) => [a, b].into_iter().for_each(f),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => [a, mid, b].into_iter().for_each(f),
            DrawingKind::Circle { c, .. } => f(c),
            DrawingKind::Poly(p) => p
                .outer
                .iter_mut()
                .chain(p.holes.iter_mut().flatten())
                .for_each(f),
            DrawingKind::Text { at, .. } => f(at),
        }
    }
}
fn moved(d: &Drawing, by: Pt) -> Drawing {
    let mut d = d.clone();
    d.kind.each_point(|p| *p = *p + by);
    d
}
impl Part {
    pub fn unit_count(&self) -> u8 {
        self.units.len().min(255) as u8
    }
    /// "A", or "C (Power)" for a unit that has a name or only supply pins.
    pub fn unit_title(&self, unit: u8) -> String {
        let letter = unit_letter(unit);
        let own = |u: &&PartUnit| !u.name.is_empty() && u.name != letter;
        let u = self
            .units
            .get(usize::from(unit).wrapping_sub(1))
            .filter(own);
        match u {
            Some(u) => format!("{letter} ({})", u.name),
            None if self.is_power_unit(unit) => format!("{letter} (power)"),
            None => letter,
        }
    }
    pub fn is_power_unit(&self, unit: u8) -> bool {
        let mut own = self.pins.iter().filter(|p| p.unit == unit).peekable();
        unit > 0
            && own.peek().is_some()
            && own.all(|p| matches!(p.kind, PinKind::PowerIn | PinKind::PowerOut))
    }
    /// "2 units + power", or nothing for a part in one piece.
    pub fn units_text(&self) -> Option<String> {
        let all = self.unit_count();
        let power = (1..=all).filter(|u| self.is_power_unit(*u)).count();
        let plain = usize::from(all) - power;
        Some(match (plain, power) {
            (0, 0) => return None,
            (0, n) | (n, 0) => format!("{n} units"),
            (1, _) => "1 unit + power".into(),
            (n, _) => format!("{n} units + power"),
        })
    }
    /// The part as one symbol shows it: with the pins and drawings of a unit, or for 0 with all units side by side.
    pub fn shown(&self, unit: u8) -> Cow<'_, Part> {
        if self.units.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut out = self.clone();
        let units = std::mem::take(&mut out.units);
        if unit > 0 {
            out.pins.retain(|p| p.unit == 0 || p.unit == unit);
            let own = units.into_iter().nth(usize::from(unit) - 1);
            out.drawings
                .extend(own.into_iter().flat_map(|u| u.drawings));
            return Cow::Owned(out);
        }
        let at = |n: u8| {
            units
                .get(usize::from(n.max(1)) - 1)
                .map_or(Pt::default(), |u| u.at)
        };
        out.pins.iter_mut().for_each(|p| p.at = p.at + at(p.unit));
        out.drawings.clear();
        for (n, u) in (1..=u8::MAX).zip(&units) {
            let all = self.drawings.iter().chain(&u.drawings);
            out.drawings.extend(all.map(|d| moved(d, u.at)));
            let name = Some(u.name.clone()).filter(|x| !x.is_empty());
            // Over the left end, out of the way of wires to pins in the middle of the top.
            let corner = self.unit_box(n).0 + Pt::new(STEP / 2, -STEP / 2);
            out.drawings.push(Drawing {
                layer: LayerId::default(),
                width: Nm(152_400),
                kind: DrawingKind::Text {
                    at: corner + u.at,
                    text: name.unwrap_or_else(|| unit_letter(n)),
                    height: Nm(STEP / 2),
                    rot: Angle(0),
                },
            });
        }
        Cow::Owned(out)
    }
    /// The corners of a unit's own pins and drawings with the shared ones; shared pins count for the first unit.
    fn unit_box(&self, unit: u8) -> (Pt, Pt) {
        let own = self.units.get(usize::from(unit).wrapping_sub(1));
        let mut all = Vec::new();
        for d in self
            .drawings
            .iter()
            .chain(own.iter().flat_map(|u| &u.drawings))
        {
            let mut kind = d.kind.clone();
            let r = match kind {
                DrawingKind::Circle { r, .. } => Pt { x: r, y: r },
                _ => Pt::default(),
            };
            kind.each_point(|p| all.extend([*p - r, *p + r]));
        }
        let mine = |p: &&Pin| p.unit == unit || (p.unit == 0 && unit == 1);
        all.extend(self.pins.iter().filter(mine).map(|p| p.at));
        let corner = |a: Pt, b: Pt| {
            let (lo, hi) = ((a.x.min(b.x), a.y.min(b.y)), (a.x.max(b.x), a.y.max(b.y)));
            [Pt { x: lo.0, y: lo.1 }, Pt { x: hi.0, y: hi.1 }]
        };
        let Some(&first) = all.first() else {
            return Default::default();
        };
        all.iter().fold((first, first), |(a, b), p| {
            (corner(a, *p)[0], corner(b, *p)[1])
        })
    }
    /// Gives every unit its place in the whole symbol: columns, in a block about as wide as it is high.
    pub fn arrange_units(&mut self) {
        const GAP: i64 = 2 * STEP;
        let up = |v: i64| (v + STEP - 1).div_euclid(STEP) * STEP;
        let boxes: Vec<(Pt, Pt)> = (1..=self.unit_count()).map(|n| self.unit_box(n)).collect();
        let height = |b: &(Pt, Pt)| b.1.y.0 - b.0.y.0 + STEP + GAP;
        let width = |b: &(Pt, Pt)| b.1.x.0 - b.0.x.0 + 2 * GAP;
        let area = |b| height(b) as f64 * width(b) as f64;
        let tallest = boxes.iter().map(height).max().unwrap_or(0);
        let limit = tallest.max(boxes.iter().map(area).sum::<f64>().sqrt() as i64);
        let Some(&(origin, _)) = boxes.first() else {
            return;
        };
        let (mut x, mut y, mut wide) = (origin.x.0, origin.y.0, 0);
        for (u, b) in self.units.iter_mut().zip(boxes) {
            if y > origin.y.0 && y + height(&b) - origin.y.0 > limit {
                (x, y, wide) = (x + wide, origin.y.0, 0);
            }
            u.at = Pt::new(up(x - b.0.x.0), up(y - b.0.y.0));
            y = b.1.y.0 + u.at.y.0 + STEP + GAP;
            wide = wide.max(width(&b) + STEP);
        }
    }
}
impl Symbol {
    /// "U1A" for the first unit of U1.
    pub fn label(&self) -> String {
        format!("{}{}", self.designator, unit_letter(self.unit))
    }
    /// Symbols that share this are one component; `None` for one that stands alone.
    pub fn group(&self) -> Option<(PartId, &str)> {
        let d = self.designator.trim();
        // "U?" is a number still to come, not a name two units share.
        (self.unit > 0 && !d.is_empty() && !d.ends_with('?')).then_some((self.part, d))
    }
}
impl Project {
    pub fn symbols(&self) -> impl Iterator<Item = (SymbolId, &Symbol)> {
        let all = self.sheets.values().flat_map(|s| &s.symbols);
        all.map(|(id, s)| (*id, s))
    }
    /// What the symbol draws and connects.
    pub fn shown_part(&self, s: &Symbol) -> Option<Cow<'_, Part>> {
        Some(self.parts.get(&s.part)?.shown(s.unit))
    }
    /// All symbols of the component this one belongs to, by unit; just the symbol for a part in one piece.
    pub fn component(&self, id: SymbolId) -> Vec<SymbolId> {
        let group = self.symbols().find(|x| x.0 == id).and_then(|x| x.1.group());
        let Some(group) = group else { return vec![id] };
        let own = self.symbols().filter(|x| x.1.group() == Some(group));
        let mut own: Vec<_> = own.map(|(id, s)| (s.unit, id)).collect();
        own.sort_unstable();
        own.into_iter().map(|x| x.1).collect()
    }
    /// For every symbol the one that stands for its component: the one with the first unit.
    pub fn leads(&self) -> BTreeMap<SymbolId, SymbolId> {
        let mut first: BTreeMap<(PartId, &str), (u8, SymbolId)> = BTreeMap::new();
        for (id, s) in self.symbols() {
            if let Some(g) = s.group() {
                let e = first.entry(g).or_insert((s.unit, id));
                *e = (*e).min((s.unit, id));
            }
        }
        let lead = |id, s: &Symbol| s.group().and_then(|g| first.get(&g)).map_or(id, |x| x.1);
        self.symbols().map(|(id, s)| (id, lead(id, s))).collect()
    }
    /// The board's footprint of the symbol's component.
    pub fn footprint_of(&self, id: SymbolId) -> Option<FootprintId> {
        let own = self.component(id);
        let mut all = self.board.iter().flat_map(|b| &b.footprints);
        all.find(|(_, f)| f.symbol.is_some_and(|s| own.contains(&s)))
            .map(|x| *x.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_groups() {
        let all = [0, 1, 26, 27, 52, 53, 255].map(unit_letter);
        assert_eq!(all, ["", "A", "Z", "AA", "AZ", "BA", "IU"]);
        let mut p = samples::divider();
        let ids: Vec<SymbolId> = p.symbols().map(|x| x.0).collect();
        let part = p.symbols().next().unwrap().1.part;
        let sheet = p.sheets.values_mut().next().unwrap();
        for (n, id) in ids.iter().take(2).enumerate() {
            let s = sheet.symbols.get_mut(id).unwrap();
            (s.part, s.unit, s.designator) = (part, 2 - n as u8, "U7".into());
        }
        assert_eq!(
            p.component(ids[0]),
            [ids[1], ids[0]],
            "in the order of the units"
        );
        assert_eq!(p.leads()[&ids[0]], ids[1]);
        for s in p.sheets.values_mut().flat_map(|s| s.symbols.values_mut()) {
            s.designator = "U?".into();
        }
        assert_eq!(p.component(ids[0]), [ids[0]], "not numbered yet");
    }
}
