//! Footprints from datasheet dimensions.
//!
//! Surface pads follow the published IPC-7351B method for the nominal density level. With the lead span L,
//! terminal length T and terminal width W, each as min..max, F = 0.1 mm board tolerance, P = 0.05 mm placement
//! tolerance and the solder fillets J (toe, heel, side):
//!   S     = L - 2T, its tolerance reduced to the root sum of squares of the tolerances of L and T
//!   outer = Lmin + 2 Jtoe  + sqrt(tol(L)^2 + F^2 + P^2)
//!   inner = Smax - 2 Jheel - sqrt(tol(S)^2 + F^2 + P^2)
//!   width = Wmin + 2 Jside + sqrt(tol(W)^2 + F^2 + P^2)
//! Drilled pads: hole = lead diameter + 0.2 mm, rounded up to 0.1 mm; pad = hole + 0.7 mm. The result is
//! limited so that neighbouring pads keep `GAP`.
use super::draft::{F_FAB, courtyard, pad_box};
use cc_model::*;

const F: f64 = 0.1;
const P: f64 = 0.05;
/// Smallest copper gap between the pads of one footprint, in millimetres.
const GAP: f64 = 0.15;
/// Space between silkscreen and pads.
const SILK_GAP: f64 = 0.2;
const SILK: f64 = 0.12;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Family {
    #[default]
    Chip,
    Soic,
    Qfp,
    Qfn,
    Sot,
    Header,
    Dip,
}
impl Family {
    pub const ALL: [Family; 7] = [
        Family::Chip,
        Family::Soic,
        Family::Qfp,
        Family::Qfn,
        Family::Sot,
        Family::Header,
        Family::Dip,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Family::Chip => "Chip (R, C, L)",
            Family::Soic => "SOIC, SSOP, TSSOP",
            Family::Qfp => "QFP",
            Family::Qfn => "QFN, DFN",
            Family::Sot => "SOT-23",
            Family::Header => "Pin header",
            Family::Dip => "DIP",
        }
    }
}
/// A datasheet dimension: smallest and largest value.
pub type Span = (Nm, Nm);
#[derive(Clone, Debug, PartialEq)]
pub struct Wizard {
    pub family: Family,
    pub pins: u32,
    /// QFN and QFP: pins on the left side, the same number on the right.
    pub side: u32,
    pub rows: u32,
    pub pitch: Nm,
    pub width: Nm,
    pub length: Nm,
    pub height: Nm,
    /// Tip to tip over the leads; between the rows for DIP.
    pub span: Span,
    pub lead: Span,
    pub lead_width: Span,
    /// Exposed pad, zero for none.
    pub exposed: Pt,
}
impl Default for Wizard {
    fn default() -> Self {
        Wizard::new(Family::Chip)
    }
}
impl Wizard {
    /// Typical dimensions of a common package of the family.
    pub fn new(family: Family) -> Self {
        let mm = Nm::mm;
        let s = |a, b| (mm(a), mm(b));
        let zero = s(0.0, 0.0);
        // pins, pins on the left, pitch, body width and length, height, span, lead length, lead width, exposed pad
        let (pins, side, pitch, body, height, span, lead, lead_width, pad) = match family {
            Family::Chip => (
                2,
                1,
                0.0,
                (1.6, 0.8),
                0.55,
                s(1.5, 1.7),
                s(0.15, 0.45),
                s(0.7, 0.9),
                0.0,
            ),
            Family::Soic => (
                8,
                4,
                1.27,
                (3.9, 4.9),
                1.75,
                s(5.8, 6.2),
                s(0.4, 1.27),
                s(0.31, 0.51),
                0.0,
            ),
            Family::Qfp => (
                48,
                12,
                0.5,
                (7.0, 7.0),
                1.6,
                s(8.8, 9.2),
                s(0.45, 0.75),
                s(0.17, 0.27),
                0.0,
            ),
            Family::Qfn => (
                32,
                8,
                0.5,
                (5.0, 5.0),
                0.9,
                s(4.9, 5.1),
                s(0.3, 0.5),
                s(0.18, 0.3),
                3.1,
            ),
            Family::Sot => (
                3,
                2,
                0.95,
                (1.3, 2.9),
                1.1,
                s(2.25, 2.55),
                s(0.3, 0.6),
                s(0.3, 0.5),
                0.0,
            ),
            Family::Header => (4, 4, 2.54, (2.54, 0.0), 8.5, zero, zero, s(0.9, 0.9), 0.0),
            Family::Dip => (
                8,
                4,
                2.54,
                (6.35, 9.27),
                4.5,
                s(7.62, 7.62),
                zero,
                s(0.36, 0.56),
                0.0,
            ),
        };
        Wizard {
            family,
            pins,
            side,
            rows: 1,
            pitch: mm(pitch),
            width: mm(body.0),
            length: mm(body.1),
            height: mm(height),
            span,
            lead,
            lead_width,
            exposed: Pt::mm(pad, pad),
        }
    }
    pub fn name(&self) -> String {
        let n = self.pins;
        let mm = |v: Nm| v.to_mm();
        let body = format!("{}x{}mm", mm(self.width), mm(self.length));
        let pitch = format!("P{}mm", mm(self.pitch));
        match self.family {
            Family::Chip => format!("Chip_{body}"),
            Family::Soic => format!("SOIC-{n}_{body}_{pitch}"),
            Family::Qfp => format!("QFP-{n}_{body}_{pitch}"),
            Family::Qfn if self.exposed.x.0 > 0 => format!(
                "QFN-{n}-1EP_{body}_{pitch}_EP{}x{}mm",
                mm(self.exposed.x),
                mm(self.exposed.y)
            ),
            Family::Qfn => format!("QFN-{n}_{body}_{pitch}"),
            Family::Sot if n == 3 => "SOT-23".into(),
            Family::Sot => format!("SOT-23-{n}"),
            Family::Header => {
                format!(
                    "PinHeader_{}x{:02}_{pitch}",
                    self.rows,
                    n / self.rows.max(1)
                )
            }
            Family::Dip => format!("DIP-{n}_W{}mm", mm(self.span.1)),
        }
    }
    fn check(&self) -> Result<(), String> {
        use Family::*;
        let f = self.family;
        let fail = |text: &str| Err(text.to_string());
        if !(1..=1000).contains(&self.pins) {
            return fail("The number of pins must be between 1 and 1000.");
        }
        let limit = Nm::mm(200.0);
        let lengths = [
            self.pitch,
            self.width,
            self.length,
            self.height,
            self.span.0,
            self.span.1,
            self.lead.0,
            self.lead.1,
            self.lead_width.0,
            self.lead_width.1,
            self.exposed.x,
            self.exposed.y,
        ];
        if lengths.iter().any(|v| v.0 < 0 || *v > limit) {
            return fail("Every dimension must be between 0 and 200 mm.");
        }
        if [self.span, self.lead, self.lead_width]
            .iter()
            .any(|r| r.0 > r.1)
        {
            return fail("A range must start with its smaller value.");
        }
        if f != Chip && self.pitch.0 <= 0 {
            return fail("The pitch must be larger than zero.");
        }
        if self.lead_width.0.0 <= 0 {
            return fail("The lead width must be larger than zero.");
        }
        if !matches!(f, Header) && self.span.0.0 <= 0 {
            return fail("The lead span must be larger than zero.");
        }
        if matches!(f, Chip | Soic | Qfp | Qfn | Sot)
            && (self.lead.0.0 <= 0 || self.lead.1.0 * 2 >= self.span.0.0)
        {
            return fail("The lead length must be larger than zero and less than half the span.");
        }
        match f {
            Chip if self.pins != 2 => fail("A chip has two pins."),
            Soic | Dip if !self.pins.is_multiple_of(2) => fail("The number of pins must be even."),
            Sot if !matches!(self.pins, 3 | 5 | 6) => fail("SOT-23 has 3, 5 or 6 pins."),
            Header if self.rows == 0 || !self.pins.is_multiple_of(self.rows) => {
                fail("The pins do not divide into full rows.")
            }
            Qfp | Qfn
                if !self.pins.is_multiple_of(2) || self.side == 0 || self.side > self.pins / 2 =>
            {
                fail("The left and right sides cannot have more pins than the package.")
            }
            Header | Dip if self.pitch.to_mm() < self.drill() + 0.3 + GAP => {
                fail("The pins are too thick for this pitch.")
            }
            _ => Ok(()),
        }
    }
    fn drill(&self) -> f64 {
        ((self.lead_width.1.to_mm() + 0.2) * 10.0 - 1e-6).ceil() / 10.0
    }
    /// Toe, heel and side fillet.
    fn fillets(&self) -> (f64, f64, f64) {
        match self.family {
            Family::Chip if self.width.to_mm() < 1.6 => (0.2, -0.05, 0.0),
            Family::Chip => (0.35, -0.05, 0.0),
            Family::Qfn => (0.3, 0.0, -0.04),
            _ if self.pitch.to_mm() <= 0.625 => (0.35, 0.35, -0.02),
            _ => (0.35, 0.35, 0.03),
        }
    }
    /// Outer distance, inner distance and width of the pads of two opposite sides. `more`: how much longer the
    /// package is in this direction than between its left and right leads.
    fn land(&self, more: f64) -> Result<(f64, f64, f64), String> {
        let mm = |s: Span| (s.0.to_mm(), s.1.to_mm());
        let (l, t, w) = (mm(self.span), mm(self.lead), mm(self.lead_width));
        let l = (l.0 + more, l.1 + more);
        let (toe, heel, side) = self.fillets();
        let rss = |tol: f64| (tol * tol + F * F + P * P).sqrt();
        let (cl, ct) = (l.1 - l.0, t.1 - t.0);
        let real = (cl * cl + 2.0 * ct * ct).sqrt();
        let s_max = l.1 - 2.0 * t.0 - (cl + 2.0 * ct - real) / 2.0;
        let outer = l.0 + 2.0 * toe + rss(cl);
        let mut inner = (s_max - 2.0 * heel - rss(real)).max(GAP);
        let mut width = w.0 + 2.0 * side + rss(w.1 - w.0);
        if self.family != Family::Chip {
            width = width.min(self.pitch.to_mm() - GAP);
        }
        if self.exposed.x.0 > 0 {
            let across = if more == 0.0 {
                self.exposed.x
            } else {
                self.exposed.y
            };
            inner = inner.max(across.to_mm() + 2.0 * SILK_GAP);
        }
        if width <= 0.05 || outer - inner <= 0.1 {
            return Err("These dimensions leave no room for the pads.".into());
        }
        Ok((outer, inner, width))
    }
    /// Pads are numbered counterclockwise from the top left, headers row by row.
    pub fn build(&self) -> Result<Footprint, String> {
        self.check()?;
        let pitch = self.pitch.to_mm();
        let mut pads = Vec::new();
        // The offset of pin `i` in a row of `n`.
        let along = |i: u32, n: u32| (f64::from(i) - f64::from(n.saturating_sub(1)) / 2.0) * pitch;
        let mut smd = |x: f64, y: f64, w: f64, h: f64| {
            let (w, h) = (round(w), round(h));
            pads.push(Pad {
                margin: Default::default(),
                number: (pads.len() + 1).to_string(),
                at: Pt::mm(round4(x), round4(y)),
                rot: Angle(0),
                size: Pt::mm(w, h),
                shape: PadShape::RoundRect {
                    radius: Nm::mm((w.min(h) * 0.25).min(0.25)),
                },
                drill: None,
                layers: vec![F_CU, F_MASK, F_PASTE],
            });
        };
        let mut length = self.length;
        let mut width = self.width;
        match self.family {
            Family::Chip | Family::Soic | Family::Sot => {
                let (outer, inner, w) = self.land(0.0)?;
                let (x, long) = ((outer + inner) / 4.0, (outer - inner) / 2.0);
                let left = self.pins.div_ceil(2);
                let right = self.pins - left;
                for i in 0..left {
                    smd(
                        -x,
                        along(i, left) * if left == 2 && right == 1 { 2.0 } else { 1.0 },
                        long,
                        w,
                    );
                }
                for i in (0..right).rev() {
                    // The two right pins of a five pin SOT-23 stand at the ends.
                    let y = along(i, right) * if left == 3 && right == 2 { 2.0 } else { 1.0 };
                    smd(x, y, long, w);
                }
            }
            Family::Qfp | Family::Qfn => {
                let (outer, inner, w) = self.land(0.0)?;
                let (x, long) = ((outer + inner) / 4.0, (outer - inner) / 2.0);
                let (side, top) = (self.side, self.pins / 2 - self.side);
                (0..side).for_each(|i| smd(-x, along(i, side), long, w));
                let (outer, inner, w) = self.land((self.length - self.width).to_mm())?;
                let (y, tall) = ((outer + inner) / 4.0, (outer - inner) / 2.0);
                (0..top).for_each(|i| smd(along(i, top), y, w, tall));
                (0..side)
                    .rev()
                    .for_each(|i| smd(x, along(i, side), long, w));
                (0..top).rev().for_each(|i| smd(along(i, top), -y, w, tall));
                self.exposed_pad(&mut pads);
            }
            Family::Header | Family::Dip => {
                let drill = self.drill();
                let size = (drill + 0.7).min(pitch - GAP);
                let n = if self.family == Family::Dip {
                    2
                } else {
                    self.rows
                };
                let long = self.pins / n;
                let at = |i: u32| match self.family {
                    Family::Dip => {
                        let (x, i) = if i < long {
                            (-0.5, i)
                        } else {
                            (0.5, self.pins - 1 - i)
                        };
                        (x * self.span.1.to_mm(), along(i, long))
                    }
                    _ => (along(i % n, n), along(i / n, long)),
                };
                for i in 0..self.pins {
                    let (x, y) = at(i);
                    pads.push(Pad {
                        margin: Default::default(),
                        number: (i + 1).to_string(),
                        at: Pt::mm(round4(x), round4(y)),
                        rot: Angle(0),
                        size: Pt::mm(size, size),
                        shape: if i == 0 {
                            PadShape::Rect
                        } else {
                            PadShape::Round
                        },
                        drill: Some(Drill {
                            size: Pt::mm(drill, drill),
                            plated: true,
                        }),
                        layers: vec![F_CU, B_CU, F_MASK, B_MASK],
                    });
                }
                if self.family == Family::Header {
                    length = Nm::mm(f64::from(long) * pitch);
                    width = Nm::mm(f64::from(n) * pitch);
                }
            }
        }
        let mut f = Footprint {
            name: self.name(),
            pads,
            drawings: Vec::new(),
            height: self.height,
            models: Vec::new(),
        };
        self.art(&mut f, width.to_mm() / 2.0, length.to_mm() / 2.0);
        let excess = match self.family {
            Family::Chip if self.width.to_mm() < 1.6 => 0.15,
            Family::Header => 0.5,
            _ => 0.25,
        };
        courtyard(&mut f, Nm::mm(excess));
        Ok(f)
    }
    /// The paste of a large pad is split into windows of about 65 % of its area, so the part does not float.
    fn exposed_pad(&self, pads: &mut Vec<Pad>) {
        let size = self.exposed;
        if size.x.0 <= 0 || size.y.0 <= 0 {
            return;
        }
        let mut pad = Pad {
            margin: Default::default(),
            number: (pads.len() + 1).to_string(),
            at: Pt::default(),
            rot: Angle(0),
            size,
            shape: PadShape::Rect,
            drill: None,
            layers: vec![F_CU, F_MASK],
        };
        pads.push(pad.clone());
        let count = |v: Nm| (v.to_mm() / 1.5).ceil().max(1.0) as i64;
        let (nx, ny) = (count(size.x), count(size.y));
        let cell = Pt::new(size.x.0 / nx, size.y.0 / ny);
        pad.number.clear();
        pad.layers = vec![F_PASTE];
        pad.size = Pt::mm(round(cell.x.to_mm() * 0.8), round(cell.y.to_mm() * 0.8));
        for j in 0..ny {
            for i in 0..nx {
                let mid = |k: i64, n: i64, c: Nm| (2 * k + 1 - n) * c.0 / 2;
                pad.at = Pt::new(mid(i, nx, cell.x), mid(j, ny, cell.y));
                pads.push(pad.clone());
            }
        }
    }
    /// Body outline on the fabrication layer, the same outline clear of the pads on the silkscreen, and a dot at pin 1.
    fn art(&self, f: &mut Footprint, w: f64, h: f64) {
        let cut = if self.family == Family::Chip {
            0.0
        } else {
            (w.min(h) * 0.5).min(1.0)
        };
        let ring = [(-w + cut, -h), (w, -h), (w, h), (-w, h), (-w, -h + cut)];
        let mut line = |layer, width, a: (f64, f64), b: (f64, f64)| {
            if a != b {
                f.drawings.push(Drawing {
                    layer,
                    width: Nm::mm(width),
                    kind: DrawingKind::Seg(Seg::Line {
                        a: Pt::mm(round4(a.0), round4(a.1)),
                        b: Pt::mm(round4(b.0), round4(b.1)),
                    }),
                });
            }
        };
        for (i, a) in ring.iter().enumerate() {
            line(F_FAB, 0.1, *a, ring[(i + 1) % ring.len()]);
        }
        let clear = SILK_GAP + SILK / 2.0;
        let boxes: Vec<[f64; 4]> = f
            .pads
            .iter()
            .filter(|p| p.layers.contains(&F_CU))
            .map(|p| {
                let (a, b) = pad_box(p);
                [
                    a.x.to_mm() - clear,
                    a.y.to_mm() - clear,
                    b.x.to_mm() + clear,
                    b.y.to_mm() + clear,
                ]
            })
            .collect();
        let (w, h) = (w + 0.11, h + 0.11);
        let mut silk = Vec::new();
        for flat in [true, false] {
            for sign in [-1.0, 1.0] {
                let (at, half) = if flat { (sign * h, w) } else { (sign * w, h) };
                let mut blocked: Vec<(f64, f64)> = boxes
                    .iter()
                    .filter(|b| {
                        if flat {
                            b[1] < at && at < b[3]
                        } else {
                            b[0] < at && at < b[2]
                        }
                    })
                    .map(|b| if flat { (b[0], b[2]) } else { (b[1], b[3]) })
                    .collect();
                blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
                blocked.push((half, half));
                let mut from = -half;
                for (a, b) in blocked {
                    if a.min(half) - from >= 0.2 {
                        let to = a.min(half);
                        silk.push(if flat {
                            ((from, at), (to, at))
                        } else {
                            ((at, from), (at, to))
                        });
                    }
                    from = from.max(b);
                }
            }
        }
        // The open corner marks pin 1, a dot has no room there.
        let quad = matches!(self.family, Family::Qfp | Family::Qfn);
        silk.retain(|(a, _)| !quad || *a != (-w, -h));
        for (a, b) in silk {
            line(F_SILK, SILK, a, b);
        }
        let dotted = matches!(self.family, Family::Soic | Family::Sot);
        if let Some(p) = f.pads.first().filter(|_| dotted) {
            let top = p.at.y - Nm(p.size.y.0 / 2) - Nm::mm(0.4);
            let dot = Drawing {
                layer: F_SILK,
                width: Nm::mm(0.2),
                kind: DrawingKind::Circle {
                    c: Pt { x: p.at.x, y: top },
                    r: Nm::mm(0.1),
                },
            };
            f.drawings.push(dot);
        }
    }
}
/// To 0.01 mm, as pad sizes are given.
fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
fn round4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}
/// Reads "6", "5.8-6.2" or "6±0.2", each with an optional unit.
pub fn parse_span(text: &str) -> Option<Span> {
    let length = |t: &str| cc_geom::units::parse_length(t.trim()).filter(|v| v.0 >= 0);
    let text = text
        .replace(['–', '—'], "-")
        .replace("to", "-")
        .replace("+/-", "±");
    if let Some((mid, tol)) = text.split_once('±') {
        let (mid, tol) = (length(mid)?, length(tol)?);
        return Some((mid - tol, mid + tol)).filter(|s| s.0.0 >= 0);
    }
    match text.split_once('-') {
        Some((a, b)) => Some((length(a)?, length(b)?)).filter(|s| s.0 <= s.1),
        None => length(&text).map(|v| (v, v)),
    }
}
pub fn span_text(s: Span) -> String {
    if s.0 == s.1 {
        return s.0.to_mm().to_string();
    }
    format!("{}-{}", s.0.to_mm(), s.1.to_mm())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn all() -> impl Iterator<Item = (Family, Footprint)> {
        Family::ALL
            .into_iter()
            .map(|f| (f, Wizard::new(f).build().unwrap()))
    }
    #[test]
    fn soic_matches_the_worked_example() {
        // L 5.8..6.2, T 0.4..1.27, W 0.31..0.51: outer 6.915, inner 2.978, width 0.599 by hand.
        let f = Wizard::new(Family::Soic).build().unwrap();
        assert_eq!(f.pads.len(), 8);
        assert_eq!(f.pads[0].size, Pt::mm(1.97, 0.6));
        assert_eq!(f.pads[0].at.y, Nm::mm(-1.905));
        assert!(
            (f.pads[0].at.x.to_mm() + 2.473).abs() < 0.002,
            "{:?}",
            f.pads[0]
        );
        assert_eq!(
            (f.pads[4].at.x, f.pads[4].at.y),
            (Nm(-f.pads[0].at.x.0), Nm::mm(1.905))
        );
    }
    #[test]
    fn every_family_keeps_pads_silk_and_courtyard_apart() {
        for (family, f) in all() {
            let copper: Vec<_> = f
                .pads
                .iter()
                .filter(|p| p.layers.contains(&F_CU))
                .map(pad_box)
                .collect();
            for (i, a) in copper.iter().enumerate() {
                for b in &copper[i + 1..] {
                    let dx = (a.0.x.max(b.0.x) - a.1.x.min(b.1.x)).to_mm();
                    let dy = (a.0.y.max(b.0.y) - a.1.y.min(b.1.y)).to_mm();
                    assert!(
                        dx.max(0.0).hypot(dy.max(0.0)) >= GAP - 0.006,
                        "{family:?}: {dx} {dy}"
                    );
                }
            }
            for d in f.drawings.iter().filter(|d| d.layer == F_SILK) {
                let DrawingKind::Seg(Seg::Line { a, b }) = &d.kind else {
                    continue;
                };
                for q in &copper {
                    let gap = Nm::mm(SILK_GAP + SILK / 2.0 - 0.001);
                    let apart = a.x.max(b.x) < q.0.x - gap + Nm(2000)
                        || a.x.min(b.x) > q.1.x + gap - Nm(2000)
                        || a.y.max(b.y) < q.0.y - gap + Nm(2000)
                        || a.y.min(b.y) > q.1.y + gap - Nm(2000);
                    assert!(apart, "{family:?}: {a:?} {b:?} {q:?}");
                }
            }
            let yard: Vec<Pt> = f
                .drawings
                .iter()
                .filter(|d| d.layer == super::super::draft::F_COURTYARD)
                .flat_map(|d| super::super::draft::points(&d.kind))
                .collect();
            assert!(!yard.is_empty());
            for q in &copper {
                assert!(yard.iter().any(|p| p.x < q.0.x) && yard.iter().any(|p| p.x > q.1.x));
                assert!(yard.iter().any(|p| p.y < q.0.y) && yard.iter().any(|p| p.y > q.1.y));
            }
        }
    }
    #[test]
    fn pads_list_their_openings() {
        for (family, f) in all() {
            for p in f.pads.iter().filter(|p| !p.number.is_empty()) {
                let want = match family {
                    Family::Header | Family::Dip => vec![F_CU, B_CU, F_MASK, B_MASK],
                    // The paste of the exposed pad is in its windows.
                    _ if p.at == Pt::default() => vec![F_CU, F_MASK],
                    _ => vec![F_CU, F_MASK, F_PASTE],
                };
                assert_eq!(p.layers, want, "{family:?}");
            }
        }
    }
    #[test]
    fn pins_run_counterclockwise() {
        let f = Wizard::new(Family::Qfn).build().unwrap();
        let at = |n: usize| f.pads[n - 1].at;
        assert!(at(1).x.0 < 0 && at(1).y < at(8).y);
        assert!(at(9).y.0 > 0 && at(9).x < at(16).x);
        assert!(at(17).x.0 > 0 && at(17).y > at(24).y);
        assert!(at(25).y.0 < 0 && at(25).x > at(32).x);
        assert_eq!(
            (f.pads[32].number.as_str(), f.pads[32].at),
            ("33", Pt::default())
        );
        let sot = Wizard {
            pins: 5,
            ..Wizard::new(Family::Sot)
        }
        .build()
        .unwrap();
        let y: Vec<_> = sot.pads.iter().map(|p| p.at.y.to_mm()).collect();
        assert_eq!(y, [-0.95, 0.0, 0.95, 0.95, -0.95]);
    }
    #[test]
    fn bad_dimensions_are_refused() {
        let broken = |family, f: fn(&mut Wizard)| {
            let mut w = Wizard::new(family);
            f(&mut w);
            assert!(w.build().is_err(), "{w:?}");
        };
        broken(Family::Soic, |w| w.pins = 7);
        broken(Family::Soic, |w| w.pins = u32::MAX);
        broken(Family::Soic, |w| w.pitch = Nm(0));
        broken(Family::Soic, |w| w.span = (Nm(i64::MIN), Nm(i64::MAX)));
        broken(Family::Soic, |w| w.pitch = Nm::mm(0.16));
        broken(Family::Qfp, |w| w.side = 40);
        broken(Family::Qfn, |w| w.exposed = Pt::mm(9.0, 9.0));
        broken(Family::Sot, |w| w.pins = 4);
        broken(Family::Header, |w| w.rows = 0);
        broken(Family::Dip, |w| w.pitch = Nm::mm(1.0));
        broken(Family::Chip, |w| w.lead = (Nm(0), Nm(0)));
    }
    #[test]
    fn ranges_are_read() {
        let mm = |a, b| Some((Nm::mm(a), Nm::mm(b)));
        assert_eq!(parse_span("6"), mm(6.0, 6.0));
        assert_eq!(parse_span("5.8 – 6.2"), mm(5.8, 6.2));
        assert_eq!(parse_span("6 ± 0.2 mm"), mm(5.8, 6.2));
        assert_eq!(parse_span("5.8 to 6.2"), mm(5.8, 6.2));
        assert_eq!(
            parse_span(&span_text((Nm::mm(5.8), Nm::mm(6.2)))),
            mm(5.8, 6.2)
        );
        for bad in ["", "6.2-5.8", "-1", "1-2-3", "x"] {
            assert_eq!(parse_span(bad), None, "{bad}");
        }
    }
    /// Compares with installed KiCad footprints of the same package. Run with `--nocapture` for the numbers.
    #[test]
    fn close_to_installed_footprints() {
        let root =
            std::path::Path::new("/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints");
        if !root.is_dir() {
            println!("skipped: no installed KiCad footprints");
            return;
        }
        let mm = Nm::mm;
        let s = |a, b| (mm(a), mm(b));
        let base = Wizard::new;
        let cases = [
            ("Resistor_SMD.pretty/R_0603_1608Metric", base(Family::Chip)),
            (
                "Resistor_SMD.pretty/R_1206_3216Metric",
                Wizard {
                    width: mm(3.2),
                    length: mm(1.6),
                    span: s(3.0, 3.4),
                    lead: s(0.25, 0.75),
                    lead_width: s(1.45, 1.75),
                    ..base(Family::Chip)
                },
            ),
            (
                "Package_SO.pretty/SOIC-8_3.9x4.9mm_P1.27mm",
                base(Family::Soic),
            ),
            (
                "Package_SO.pretty/TSSOP-16_4.4x5mm_P0.65mm",
                Wizard {
                    pins: 16,
                    pitch: mm(0.65),
                    width: mm(4.4),
                    length: mm(5.0),
                    span: s(6.2, 6.6),
                    lead: s(0.45, 0.75),
                    lead_width: s(0.19, 0.3),
                    ..base(Family::Soic)
                },
            ),
            ("Package_QFP.pretty/LQFP-48_7x7mm_P0.5mm", base(Family::Qfp)),
            (
                "Package_DFN_QFN.pretty/QFN-32-1EP_5x5mm_P0.5mm_EP3.1x3.1mm",
                base(Family::Qfn),
            ),
            ("Package_TO_SOT_SMD.pretty/SOT-23", base(Family::Sot)),
            (
                "Package_TO_SOT_SMD.pretty/SOT-23-5",
                Wizard {
                    pins: 5,
                    span: s(2.6, 3.0),
                    width: mm(1.6),
                    ..base(Family::Sot)
                },
            ),
            (
                "Connector_PinHeader_2.54mm.pretty/PinHeader_1x04_P2.54mm_Vertical",
                base(Family::Header),
            ),
            ("Package_DIP.pretty/DIP-8_W7.62mm", base(Family::Dip)),
        ];
        let mut compared = 0;
        for (path, wizard) in cases {
            let Ok(text) = std::fs::read_to_string(root.join(format!("{path}.kicad_mod"))) else {
                println!("{path}: not installed");
                continue;
            };
            // cc-app does not depend on the parser, so the engine reads the file.
            let theirs = import(&text);
            let ours = wizard.build().unwrap();
            // Headers and DIPs have pin 1 at the origin there, here the middle is.
            let first =
                |f: &Footprint, n: &str| f.pads.iter().find(|p| p.number == n).unwrap().clone();
            let last = wizard.pins.to_string();
            let mut worst = 0.0_f64;
            let (a, b) = (first(&theirs, "1"), first(&ours, "1"));
            for n in 2..=wizard.pins {
                let (x, y) = (
                    first(&theirs, &n.to_string()).at - a.at,
                    first(&ours, &n.to_string()).at - b.at,
                );
                worst = worst.max(cc_geom::dist(x, y) / 1e6);
            }
            println!(
                "{path}: pad {:?} there, {:?} here; largest distance from pad 1 differs by {worst:.3} mm (pad {last})",
                (a.size.x.to_mm(), a.size.y.to_mm()),
                (b.size.x.to_mm(), b.size.y.to_mm()),
            );
            let size = [(a.size.x, b.size.x), (a.size.y, b.size.y)];
            for (x, y) in size {
                assert!((x - y).to_mm().abs() <= 0.35, "{path}: {x:?} {y:?}");
            }
            assert!(worst <= 0.4, "{path}: {worst}");
            compared += 1;
        }
        println!("compared {compared}");
    }
    fn import(text: &str) -> Footprint {
        let file = std::env::temp_dir().join(format!("cc-wizard-{}.kicad_mod", std::process::id()));
        std::fs::write(&file, text).unwrap();
        let mut session = cc_engine::Session::new(Project::default());
        let done = session.execute("library.import_kicad", &serde_json::json!({"path": file}));
        std::fs::remove_file(&file).unwrap();
        done.unwrap();
        session
            .project()
            .parts
            .values()
            .next()
            .unwrap()
            .footprint
            .clone()
            .unwrap()
    }
}
