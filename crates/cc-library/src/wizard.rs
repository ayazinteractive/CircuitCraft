//! Footprints from datasheet dimensions.
//!
//! Surface pads follow the method of IPC-7351B. With the lead span L, terminal length T and terminal width W, each as
//! min..max, F = 0.1 mm board tolerance, P = 0.05 mm placement tolerance and the solder fillets J (toe, heel, side):
//!   S     = L - 2T, its tolerance reduced to the root sum of squares of the tolerances of L and T
//!   outer = Lmin + 2 Jtoe  + sqrt(tol(L)^2 + F^2 + P^2)
//!   inner = Smax - 2 Jheel - sqrt(tol(S)^2 + F^2 + P^2)
//!   width = Wmin + 2 Jside + sqrt(tol(W)^2 + F^2 + P^2)
//! The fillets are in `GOALS`. The result is limited so that neighbouring pads keep `GAP`.
use crate::shape::{F_FAB, ball_row, courtyard, pad_box};
use cc_model::*;
use serde::Deserialize;

const F: f64 = 0.1;
const P: f64 = 0.05;
/// Smallest copper gap between the pads of one footprint, in millimetres.
const GAP: f64 = 0.15;
/// What the two edges at a gap lose when sizes are rounded.
const ROUNDING: f64 = 0.01;
/// Space between silkscreen and pads.
const SILK_GAP: f64 = 0.2;
const SILK: f64 = 0.12;

/// How much room the board has: the density levels A, B and C of IPC-7351.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Density {
    Most,
    #[default]
    Nominal,
    Least,
}
impl Density {
    pub const ALL: [Density; 3] = [Density::Most, Density::Nominal, Density::Least];
    pub fn label(self) -> &'static str {
        ["A, most copper", "B, nominal", "C, least copper"][self as usize]
    }
}
/// Millimetres for the levels A, B and C.
type Levels = [f64; 3];
/// The solder fillets a kind of lead should get, and the space around the part.
#[derive(Debug, PartialEq)]
struct Goals {
    /// Outer end, inner end and long sides of the joint.
    toe: Levels,
    heel: Levels,
    side: Levels,
    courtyard: Levels,
}
/// Gull-wing leads, pitch above 0.625 mm: IPC-7351B table 3-2.
const GULL_WIDE: Goals = Goals {
    toe: [0.55, 0.35, 0.15],
    heel: [0.45, 0.35, 0.25],
    side: [0.05, 0.03, 0.01],
    courtyard: [0.5, 0.25, 0.1],
};
/// Gull-wing leads, pitch up to 0.625 mm: IPC-7351B table 3-3.
const GULL_FINE: Goals = Goals {
    side: [0.01, -0.02, -0.04],
    ..GULL_WIDE
};
/// Chips from 1.6 mm x 0.8 mm: IPC-7351B table 3-5.
const CHIP: Goals = Goals {
    toe: [0.55, 0.35, 0.15],
    heel: [0.0, 0.0, 0.0],
    side: [0.05, 0.0, -0.05],
    courtyard: [0.5, 0.25, 0.1],
};
/// Smaller chips: IPC-7351B table 3-6.
const CHIP_SMALL: Goals = Goals {
    toe: [0.3, 0.2, 0.1],
    courtyard: [0.2, 0.15, 0.1],
    ..CHIP
};
/// Round end caps (MELF): IPC-7351B table 3-7.
const MELF: Goals = Goals {
    toe: [0.6, 0.4, 0.2],
    heel: [0.2, 0.1, 0.02],
    side: [0.1, 0.05, 0.01],
    courtyard: [0.5, 0.25, 0.1],
};
/// Leads bent under a moulded body: IPC-7351B, J leads and inward L leads. There the heel is outside; `toe` is the
/// outer end all the same.
const MOULDED: Goals = Goals {
    toe: [0.55, 0.35, 0.15],
    heel: [0.1, 0.0, -0.1],
    side: [0.05, 0.03, 0.01],
    courtyard: [0.5, 0.25, 0.1],
};
/// Terminals under the body (QFN, DFN): IPC-7351B, flat no-lead.
const NO_LEAD: Goals = Goals {
    toe: [0.4, 0.3, 0.2],
    heel: [0.0, 0.0, 0.0],
    side: [-0.04, -0.04, -0.04],
    courtyard: [0.5, 0.25, 0.1],
};
/// Space around ball grids and connectors: IPC-7351B, BGA and connector tables.
const BGA_COURTYARD: Levels = [2.0, 1.0, 0.5];
const CONNECTOR_COURTYARD: Levels = [1.0, 0.5, 0.25];
/// Hole over the largest lead: IPC-2222 table 9-3.
const HOLE: Levels = [0.25, 0.2, 0.15];
/// Pad over hole: twice the 0.05 mm ring plus the allowance of IPC-2221 table 9-1.
const RING: Levels = [0.7, 0.6, 0.5];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Family {
    #[default]
    Chip,
    Moulded,
    Melf,
    Sot,
    Sot223,
    Soic,
    Qfp,
    Qfn,
    Dfn,
    Bga,
    Dip,
    Sip,
    Header,
    Connector,
}
impl Family {
    pub const ALL: [Family; 14] = [
        Family::Chip,
        Family::Moulded,
        Family::Melf,
        Family::Sot,
        Family::Sot223,
        Family::Soic,
        Family::Qfp,
        Family::Qfn,
        Family::Dfn,
        Family::Bga,
        Family::Dip,
        Family::Sip,
        Family::Header,
        Family::Connector,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Family::Chip => "Chip (R, C, L)",
            Family::Moulded => "Molded body (tantalum, SMA)",
            Family::Melf => "MELF",
            Family::Sot => "SOT-23",
            Family::Sot223 => "SOT-223",
            Family::Soic => "SOIC, SSOP, TSSOP",
            Family::Qfp => "QFP",
            Family::Qfn => "QFN",
            Family::Dfn => "DFN, SON",
            Family::Bga => "BGA",
            Family::Dip => "DIP",
            Family::Sip => "SIP",
            Family::Header => "Pin header",
            Family::Connector => "Connector, grid of pins",
        }
    }
    /// What commands call it.
    pub fn id(self) -> &'static str {
        match self {
            Family::Chip => "chip",
            Family::Moulded => "moulded",
            Family::Melf => "melf",
            Family::Sot => "sot23",
            Family::Sot223 => "sot223",
            Family::Soic => "soic",
            Family::Qfp => "qfp",
            Family::Qfn => "qfn",
            Family::Dfn => "dfn",
            Family::Bga => "bga",
            Family::Dip => "dip",
            Family::Sip => "sip",
            Family::Header => "header",
            Family::Connector => "connector",
        }
    }
    /// Two terminals, one at each end.
    pub fn two_ends(self) -> bool {
        matches!(self, Family::Chip | Family::Moulded | Family::Melf)
    }
    /// Pads on all four sides.
    pub fn quad(self) -> bool {
        matches!(self, Family::Qfp | Family::Qfn)
    }
    /// Leads through the board.
    pub fn drilled(self) -> bool {
        use Family::*;
        matches!(self, Dip | Sip | Header | Connector)
    }
    /// Rows and columns of pins.
    pub fn grid(self) -> bool {
        matches!(self, Family::Header | Family::Connector)
    }
    /// Can it have an exposed pad?
    pub fn exposed(self) -> bool {
        use Family::*;
        matches!(self, Soic | Qfp | Qfn | Dfn)
    }
    /// Does it have leads or terminals with a length on the pad?
    pub fn leads(self) -> bool {
        !self.drilled() && self != Family::Bga
    }
}
/// A datasheet dimension: smallest and largest value.
pub type Span = (Nm, Nm);
#[derive(Clone, Debug, PartialEq)]
pub struct Wizard {
    pub family: Family,
    pub density: Density,
    /// Not for a ball grid, where it follows from the rows and columns.
    pub pins: u32,
    /// QFN and QFP: pins on the left side, the same number on the right.
    pub side: u32,
    /// Pin header and connector: pins side by side. Ball grid: rows.
    pub rows: u32,
    /// Ball grid: balls in a row.
    pub columns: u32,
    /// Ball grid: columns and rows in the middle that have no balls.
    pub omit: (u32, u32),
    /// Pins count down each row instead of across the rows.
    pub down: bool,
    pub pitch: Nm,
    /// Between the rows of a header, connector or ball grid.
    pub row_pitch: Nm,
    pub width: Nm,
    pub length: Nm,
    pub height: Nm,
    /// Tip to tip over the leads; between the rows for DIP.
    pub span: Span,
    pub lead: Span,
    /// Width of a terminal, diameter of a lead or ball.
    pub lead_width: Span,
    /// SOT-223: width of the tab.
    pub tab: Span,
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
        use Family::*;
        // pins, pitch, body width, length and height, span, lead length, lead width
        type Row = (u32, f64, [f64; 3], [f64; 2], [f64; 2], [f64; 2]);
        let none = [0.0, 0.0];
        let (pins, pitch, body, span, lead, lead_width): Row = match family {
            Chip => (
                2,
                0.0,
                [1.6, 0.8, 0.55],
                [1.5, 1.7],
                [0.15, 0.45],
                [0.7, 0.9],
            ),
            Moulded => (2, 0.0, [3.2, 1.6, 1.8], [3.0, 3.4], [0.5, 1.1], [1.1, 1.3]),
            Melf => (
                2,
                0.0,
                [3.5, 1.5, 1.5],
                [3.3, 3.7],
                [0.25, 0.55],
                [1.35, 1.6],
            ),
            Sot => (
                3,
                0.95,
                [1.3, 2.9, 1.1],
                [2.25, 2.55],
                [0.3, 0.6],
                [0.3, 0.5],
            ),
            Sot223 => (
                3,
                2.3,
                [3.5, 6.5, 1.8],
                [6.7, 7.3],
                [0.75, 1.15],
                [0.6, 0.84],
            ),
            Soic => (
                8,
                1.27,
                [3.9, 4.9, 1.75],
                [5.8, 6.2],
                [0.4, 1.27],
                [0.31, 0.51],
            ),
            Qfp => (
                48,
                0.5,
                [7.0, 7.0, 1.6],
                [8.8, 9.2],
                [0.45, 0.75],
                [0.17, 0.27],
            ),
            Qfn => (
                32,
                0.5,
                [5.0, 5.0, 0.9],
                [4.9, 5.1],
                [0.3, 0.5],
                [0.18, 0.3],
            ),
            Dfn => (
                8,
                0.65,
                [3.0, 3.0, 0.9],
                [2.9, 3.1],
                [0.3, 0.5],
                [0.25, 0.35],
            ),
            Bga => (64, 0.8, [8.0, 8.0, 1.2], none, none, [0.45, 0.55]),
            Dip => (8, 2.54, [6.35, 9.27, 4.5], [7.62, 7.62], none, [0.36, 0.56]),
            Sip => (8, 2.54, [3.0, 19.0, 6.0], none, none, [0.4, 0.6]),
            Header => (4, 2.54, [0.0, 0.0, 8.5], none, none, [0.9, 0.9]),
            Connector => (8, 2.54, [8.0, 12.0, 9.0], none, none, [0.9, 0.9]),
        };
        let mm = Nm::mm;
        let range = |s: [f64; 2]| (mm(s[0]), mm(s[1]));
        let [width, length, height] = body.map(mm);
        let pad = match family {
            Qfn => Pt::mm(3.1, 3.1),
            Dfn => Pt::mm(1.55, 2.4),
            _ => Pt::default(),
        };
        Wizard {
            family,
            density: Density::Nominal,
            pins,
            side: pins / 4,
            rows: match family {
                Bga => 8,
                Connector => 2,
                _ => 1,
            },
            columns: 8,
            omit: (0, 0),
            down: false,
            pitch: mm(pitch),
            row_pitch: mm(pitch),
            width,
            length,
            height,
            span: range(span),
            lead: range(lead),
            lead_width: range(lead_width),
            tab: range(if family == Sot223 { [2.9, 3.1] } else { none }),
            exposed: pad,
        }
    }
    /// The number of pins the package really has.
    pub fn count(&self) -> u32 {
        match self.family {
            Family::Bga => {
                let hole = self.omit.0.min(self.columns) * self.omit.1.min(self.rows);
                self.columns.saturating_mul(self.rows).saturating_sub(hole)
            }
            _ => self.pins,
        }
    }
    pub fn name(&self) -> String {
        let n = self.count();
        let mm = |v: Nm| v.to_mm();
        let body = format!("{}x{}mm", mm(self.width), mm(self.length));
        let pitch = format!("P{}mm", mm(self.pitch));
        let grid = format!("{}x{:02}", self.rows, n / self.rows.max(1));
        let leads = |kind: &str| {
            let (x, y) = (mm(self.exposed.x), mm(self.exposed.y));
            if x > 0.0 {
                format!("{kind}-{n}-1EP_{body}_{pitch}_EP{x}x{y}mm")
            } else {
                format!("{kind}-{n}_{body}_{pitch}")
            }
        };
        let name = match self.family {
            Family::Chip => format!("Chip_{body}"),
            Family::Moulded => format!("Moulded_{body}"),
            Family::Melf => format!("MELF_{body}"),
            Family::Soic => leads("SOIC"),
            Family::Qfp => leads("QFP"),
            Family::Qfn => leads("QFN"),
            Family::Dfn => leads("DFN"),
            Family::Bga => format!(
                "BGA-{n}_{body}_Layout{}x{}_{pitch}",
                self.columns, self.rows
            ),
            Family::Sot if n == 3 => "SOT-23".into(),
            Family::Sot => format!("SOT-23-{n}"),
            Family::Sot223 if n == 3 => "SOT-223-3_TabPin2".into(),
            Family::Sot223 => "SOT-223".into(),
            Family::Header => format!("PinHeader_{grid}_{pitch}"),
            Family::Connector => format!("Connector_{grid}_{pitch}"),
            Family::Dip => format!("DIP-{n}_W{}mm", mm(self.span.1)),
            Family::Sip => format!("SIP-{n}_{body}_{pitch}"),
        };
        match self.density {
            Density::Most => name + "_LevelA",
            Density::Nominal => name,
            Density::Least => name + "_LevelC",
        }
    }
    fn check(&self) -> Result<(), String> {
        use Family::*;
        let f = self.family;
        let fail = |text: &str| Err(text.to_string());
        if self.rows > 100 || self.columns > 100 {
            return fail("There can be at most 100 rows and columns.");
        }
        let most = if f == Bga { 10_000 } else { 1000 };
        if !(1..=most).contains(&self.count()) {
            return fail("The number of pins must be between 1 and 1000.");
        }
        let limit = Nm::mm(200.0);
        let ranges = [self.span, self.lead, self.lead_width, self.tab];
        let single = [
            self.pitch,
            self.row_pitch,
            self.width,
            self.length,
            self.height,
            self.exposed.x,
            self.exposed.y,
        ];
        let all = ranges.iter().flat_map(|r| [r.0, r.1]).chain(single);
        if all.into_iter().any(|v| v.0 < 0 || v > limit) {
            return fail("Every dimension must be between 0 and 200 mm.");
        }
        if ranges.iter().any(|r| r.0 > r.1) {
            return fail("A range must start with its smaller value.");
        }
        if (self.exposed.x.0 > 0) != (self.exposed.y.0 > 0) {
            return fail("An exposed pad needs both of its sides.");
        }
        if self.exposed.x.0 > 0 && !f.exposed() {
            return fail("This package has no exposed pad.");
        }
        if !f.two_ends() && self.pitch.0 <= 0 {
            return fail("The pitch must be larger than zero.");
        }
        if (f == Bga || f.grid() && self.rows > 1) && self.row_pitch.0 <= 0 {
            return fail("The distance between the rows must be larger than zero.");
        }
        if self.lead_width.0.0 <= 0 {
            return fail("The lead width must be larger than zero.");
        }
        if (f.leads() || f == Dip) && self.span.0.0 <= 0 {
            return fail("The lead span must be larger than zero.");
        }
        if f.leads() && (self.lead.0.0 <= 0 || self.lead.1.0 * 2 >= self.span.0.0) {
            return fail("The lead length must be larger than zero and less than half the span.");
        }
        let near = match f {
            Dip => self.pitch.min(self.span.0),
            _ if self.rows > 1 => self.pitch.min(self.row_pitch),
            _ => self.pitch,
        };
        match f {
            _ if f.two_ends() && self.pins != 2 => fail("This package has two pins."),
            Soic | Dfn | Dip if !self.pins.is_multiple_of(2) => {
                fail("The number of pins must be even.")
            }
            Sot if !matches!(self.pins, 3 | 5 | 6 | 8) => fail("SOT-23 has 3, 5, 6 or 8 pins."),
            Sot223 if !matches!(self.pins, 3 | 4) => {
                fail("SOT-223 has 3 pins with the tab on pin 2, or 4 with the tab on pin 4.")
            }
            Sot223 if self.tab.0.0 <= 0 => fail("The tab width must be larger than zero."),
            Bga if self.omit.0 > self.columns || self.omit.1 > self.rows => {
                fail("The empty middle is larger than the grid.")
            }
            Bga if self.lead_width.1 >= near || near.to_mm() < GAP + 0.05 => {
                fail("The balls are too large for this pitch.")
            }
            Header | Connector if self.rows == 0 || !self.pins.is_multiple_of(self.rows) => {
                fail("The pins do not divide into full rows.")
            }
            Qfp | Qfn
                if !self.pins.is_multiple_of(2) || self.side == 0 || self.side > self.pins / 2 =>
            {
                fail("The left and right sides cannot have more pins than the package.")
            }
            _ if f.drilled() && near.to_mm() < self.drill() + 0.3 + GAP => {
                fail("The pins are too thick for this pitch.")
            }
            _ => Ok(()),
        }
    }
    fn level(&self, v: Levels) -> f64 {
        v[self.density as usize]
    }
    fn drill(&self) -> f64 {
        ((self.lead_width.1.to_mm() + self.level(HOLE)) * 20.0 - 1e-6).ceil() / 20.0
    }
    /// The land under a ball: smaller by 25, 20 or 15 %, to 0.05 mm (IPC-7351B, collapsing balls).
    fn ball_land(&self) -> f64 {
        let ball = (self.lead_width.0 + self.lead_width.1).to_mm() / 2.0;
        let share = match ball {
            b if b >= 0.55 => 0.75,
            b if b >= 0.25 => 0.8,
            _ => 0.85,
        };
        let near = self.pitch.min(self.row_pitch).to_mm();
        ((ball * share * 20.0).round().max(1.0) / 20.0).min(floor(near - GAP))
    }
    fn goals(&self) -> &'static Goals {
        match self.family {
            Family::Chip if self.width.to_mm() < 1.6 => &CHIP_SMALL,
            Family::Chip => &CHIP,
            Family::Moulded => &MOULDED,
            Family::Melf => &MELF,
            Family::Qfn | Family::Dfn => &NO_LEAD,
            _ if self.pitch.to_mm() <= 0.625 => &GULL_FINE,
            _ => &GULL_WIDE,
        }
    }
    /// Toe, heel and side fillet and the courtyard excess, as shown to the user; none for holes and balls.
    pub fn fillets(&self) -> Option<[f64; 3]> {
        let g = self.goals();
        self.family
            .leads()
            .then(|| [g.toe, g.heel, g.side].map(|v| self.level(v)))
    }
    pub fn excess(&self) -> f64 {
        self.level(match self.family {
            Family::Bga => BGA_COURTYARD,
            Family::Header | Family::Connector => CONNECTOR_COURTYARD,
            _ if self.family.drilled() => GULL_WIDE.courtyard,
            _ => self.goals().courtyard,
        })
    }
    /// Outer distance, inner distance and width of the pads of two opposite sides. `more`: how much longer the
    /// package is in this direction than between its left and right leads.
    fn land(&self, more: f64, terminal: Span) -> Result<(f64, f64, f64), String> {
        let mm = |s: Span| (s.0.to_mm(), s.1.to_mm());
        let (l, t, w) = (mm(self.span), mm(self.lead), mm(terminal));
        let l = (l.0 + more, l.1 + more);
        let [toe, heel, side] = self.fillets().unwrap_or_default();
        let rss = |tol: f64| (tol * tol + F * F + P * P).sqrt();
        let (cl, ct) = (l.1 - l.0, t.1 - t.0);
        let real = (cl * cl + 2.0 * ct * ct).sqrt();
        let s_max = l.1 - 2.0 * t.0 - (cl + 2.0 * ct - real) / 2.0;
        let outer = l.0 + 2.0 * toe + rss(cl);
        let mut inner = (s_max - 2.0 * heel - rss(real)).max(GAP + ROUNDING);
        let mut width = w.0 + 2.0 * side + rss(w.1 - w.0);
        if !self.family.two_ends() && terminal == self.lead_width {
            width = width.min(floor(self.pitch.to_mm() - GAP));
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
    /// The pads of a package with four sides: `land` for the left and right ones and for the others. Where the first
    /// pad of one side would come too close to the last one of the next, both sides start further out.
    fn quad_land(&self, side: u32, top: u32) -> Result<[(f64, f64, f64); 2], String> {
        let more = (self.length - self.width).to_mm();
        let mut x = self.land(0.0, self.lead_width)?;
        let mut y = self.land(more, self.lead_width)?;
        if side == 0 || top == 0 {
            return Ok([x, y]);
        }
        let reach = |n: u32, w: f64| (f64::from(n - 1) * self.pitch.to_mm() + w) / 2.0;
        let (dx, dy) = (x.1 / 2.0 - reach(top, y.2), y.1 / 2.0 - reach(side, x.2));
        let gap = GAP + ROUNDING;
        if dx.max(0.0).hypot(dy.max(0.0)) < gap || dx.max(dy) <= 0.0 {
            // (dx + out)^2 + (dy + out)^2 = gap^2, or one of the two alone if the other stays below zero.
            let off = (dx - dy).abs();
            let out = if off < gap {
                ((2.0 * gap * gap - off * off).sqrt() - dx - dy) / 2.0
            } else {
                gap - dx.max(dy)
            };
            x.1 += 2.0 * out;
            y.1 += 2.0 * out;
        }
        if x.0 - x.1 <= 0.1 || y.0 - y.1 <= 0.1 {
            return Err(format!(
                "The pads at the corners would be closer than {GAP} mm: there are too many pins for this lead span and pitch."
            ));
        }
        Ok([x, y])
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
        let (mut width, mut length) = (self.width, self.length);
        match self.family {
            Family::Chip
            | Family::Moulded
            | Family::Melf
            | Family::Soic
            | Family::Dfn
            | Family::Sot => {
                let (outer, inner, w) = self.land(0.0, self.lead_width)?;
                let (x, long) = ((outer + inner) / 4.0, (outer - inner) / 2.0);
                let left = self.pins.div_ceil(2);
                let right = self.pins - left;
                for i in 0..left {
                    let wide = if left == 2 && right == 1 { 2.0 } else { 1.0 };
                    smd(-x, along(i, left) * wide, long, w);
                }
                for i in (0..right).rev() {
                    // The two right pins of a five pin SOT-23 stand at the ends.
                    let y = along(i, right) * if left == 3 && right == 2 { 2.0 } else { 1.0 };
                    smd(x, y, long, w);
                }
                self.exposed_pad(&mut pads);
            }
            Family::Sot223 => {
                let (outer, inner, w) = self.land(0.0, self.lead_width)?;
                let (x, long) = ((outer + inner) / 4.0, (outer - inner) / 2.0);
                (0..3).for_each(|i| smd(-x, along(i, 3), long, w));
                let tab = self.land(0.0, self.tab)?.2;
                smd(x, 0.0, long, tab);
                if let Some(p) = pads.last_mut().filter(|_| self.pins == 3) {
                    p.number = "2".into();
                }
            }
            Family::Qfp | Family::Qfn => {
                let (side, top) = (self.side, self.pins / 2 - self.side);
                let [(outer, inner, w), upright] = self.quad_land(side, top)?;
                let (x, long) = ((outer + inner) / 4.0, (outer - inner) / 2.0);
                (0..side).for_each(|i| smd(-x, along(i, side), long, w));
                let (outer, inner, w) = upright;
                let (y, tall) = ((outer + inner) / 4.0, (outer - inner) / 2.0);
                (0..top).for_each(|i| smd(along(i, top), y, w, tall));
                (0..side)
                    .rev()
                    .for_each(|i| smd(x, along(i, side), long, w));
                (0..top).rev().for_each(|i| smd(along(i, top), -y, w, tall));
                self.exposed_pad(&mut pads);
            }
            Family::Bga => {
                let land = self.ball_land();
                let (nx, ny) = (self.columns, self.rows);
                let empty = |i: u32, n: u32, hole: u32| {
                    let from = (n - hole) / 2;
                    (from..from + hole).contains(&i)
                };
                let row = |i: u32| {
                    let middle = f64::from(ny.saturating_sub(1)) / 2.0;
                    (f64::from(i) - middle) * self.row_pitch.to_mm()
                };
                for j in 0..ny {
                    for i in 0..nx {
                        if empty(i, nx, self.omit.0) && empty(j, ny, self.omit.1) {
                            continue;
                        }
                        pads.push(Pad {
                            margin: Default::default(),
                            number: format!("{}{}", ball_row(j), i + 1),
                            at: Pt::mm(round4(along(i, nx)), round4(row(j))),
                            rot: Angle(0),
                            size: Pt::mm(land, land),
                            shape: PadShape::Round,
                            drill: None,
                            layers: vec![F_CU, F_MASK, F_PASTE],
                        });
                    }
                }
            }
            Family::Header | Family::Connector | Family::Dip | Family::Sip => {
                let drill = self.drill();
                let (n, apart) = match self.family {
                    Family::Dip => (2, self.span.1.to_mm()),
                    Family::Sip => (1, 0.0),
                    _ => (self.rows, self.row_pitch.to_mm()),
                };
                let near = if n > 1 { pitch.min(apart) } else { pitch };
                let size = round(drill + self.level(RING)).min(floor(near - GAP));
                let long = self.pins / n;
                let place = |i: u32| match self.family {
                    Family::Dip if i < long => (0, i),
                    Family::Dip => (1, self.pins - 1 - i),
                    _ if self.down => (i / long, i % long),
                    _ => (i % n, i / n),
                };
                for i in 0..self.pins {
                    let (column, row) = place(i);
                    let x = (f64::from(column) - f64::from(n - 1) / 2.0) * apart;
                    pads.push(Pad {
                        margin: Default::default(),
                        number: (i + 1).to_string(),
                        at: Pt::mm(round4(x), round4(along(row, long))),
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
                    width = Nm::mm(f64::from(n - 1) * apart + pitch);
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
        courtyard(&mut f, Nm::mm(self.excess()));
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
            number: (self.pins + 1).to_string(),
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
    /// Body outline on the fabrication layer, the same outline clear of the pads on the silkscreen, and the marks of
    /// pin 1: a cut corner on the fabrication layer, on the silkscreen a dot, an open corner or a bar.
    pub(crate) fn art(&self, f: &mut Footprint, w: f64, h: f64) {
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
        // The open corner marks pin 1 as well.
        let corner = self.family.quad() || self.family == Family::Bga;
        silk.retain(|(a, _)| !corner || *a != (-w, -h));
        let first = boxes.first().copied().unwrap_or_default();
        if matches!(self.family, Family::Moulded | Family::Melf) {
            // A bar outside pin 1: the cathode of a diode, the plus of a capacitor.
            let (x, top) = (first[0], h.max(-first[1]));
            silk.push(((x, -top), (x, top)));
        }
        for (a, b) in silk {
            line(F_SILK, SILK, a, b);
        }
        // Above the first pad, or beside it where the next pad or the body is above.
        let (r, dot) = (0.1, 0.2);
        let gap = clear - SILK / 2.0 + r + dot / 2.0;
        let (x, y) = f
            .pads
            .first()
            .map_or((0.0, 0.0), |p| (p.at.x.to_mm(), p.at.y.to_mm()));
        let (left, top) = (first[0] + clear, first[1] + clear);
        let spot = match self.family {
            _ if self.family.two_ends() => return,
            Family::Bga => (-w - 0.3, -h - 0.3),
            Family::Header | Family::Connector | Family::Sip => ((left - gap).min(-w - 0.35), y),
            _ => (x, top - gap),
        };
        f.drawings.push(Drawing {
            layer: F_SILK,
            width: Nm::mm(dot),
            kind: DrawingKind::Circle {
                c: Pt::mm(round4(spot.0), round4(spot.1)),
                r: Nm::mm(r),
            },
        });
    }
}
/// To 0.01 mm, as pad sizes are given.
fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
/// The same, never larger.
fn floor(v: f64) -> f64 {
    (v * 100.0 + 1e-6).floor() / 100.0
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

/// A length as commands give it: millimetres, text such as "5.8-6.2" or "6±0.2 mm", or [smallest, largest].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size(pub Span);
impl<'de> Deserialize<'de> for Size {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            One(f64),
            Two([f64; 2]),
            Text(String),
        }
        let good = |v: &f64| (0.0..=1000.0).contains(v);
        let read = match Raw::deserialize(d) {
            Ok(Raw::One(v)) if good(&v) => Some((Nm::mm(v), Nm::mm(v))),
            Ok(Raw::Two([a, b])) if good(&a) && good(&b) && a <= b => Some((Nm::mm(a), Nm::mm(b))),
            Ok(Raw::Text(t)) => parse_span(&t),
            _ => None,
        };
        let help = "a length is a number in mm, a text such as \"5.8-6.2\" or \"6±0.2\", or [smallest, largest]";
        read.map(Size).ok_or_else(|| serde::de::Error::custom(help))
    }
}
/// What `library.footprint_wizard` takes; everything but the package may be left out.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub package: String,
    pub density: Option<String>,
    pub pins: Option<u32>,
    pub pins_left: Option<u32>,
    pub rows: Option<u32>,
    pub columns: Option<u32>,
    pub empty_middle: Option<[u32; 2]>,
    pub numbering: Option<String>,
    pub pitch: Option<Size>,
    pub row_pitch: Option<Size>,
    pub body_width: Option<Size>,
    pub body_length: Option<Size>,
    pub height: Option<Size>,
    pub lead_span: Option<Size>,
    pub lead_length: Option<Size>,
    pub lead_width: Option<Size>,
    pub tab_width: Option<Size>,
    pub exposed_pad: Option<[f64; 2]>,
}
impl Request {
    /// The wizard and the dimensions it needs that were not given, which stay typical ones; an error is the
    /// parameter and what is wrong with it.
    pub fn wizard(self) -> Result<(Wizard, Vec<&'static str>), (&'static str, String)> {
        let wanted = self.package.to_lowercase().replace(['-', ' '], "");
        let family = Family::ALL.into_iter().find(|f| f.id() == wanted);
        let family = family.ok_or_else(|| {
            let all: Vec<_> = Family::ALL.iter().map(|f| f.id()).collect();
            (
                "package",
                format!("Package must be one of: {}", all.join(", ")),
            )
        })?;
        let mut w = Wizard::new(family);
        w.density = match self.density.as_deref() {
            Some("A" | "a") => Density::Most,
            None | Some("B" | "b") => Density::Nominal,
            Some("C" | "c") => Density::Least,
            _ => return Err(("density", "Density must be A, B or C".into())),
        };
        w.down = match self.numbering.as_deref() {
            None | Some("across") => false,
            Some("down") => true,
            _ => return Err(("numbering", "Numbering must be across or down".into())),
        };
        let mut assumed = Vec::new();
        let mut need = |name, used: bool, given: bool| {
            if used && !given {
                assumed.push(name);
            }
        };
        // What the package does not have is refused, or a typed value would do nothing.
        let refuse = |name, used: bool, given: bool| {
            if given && !used {
                let text = format!("{} has no {name}", family.id());
                return Err((name, text));
            }
            Ok(())
        };
        let ball = family == Family::Bga;
        let (rows, drilled) = (family.grid() || ball, family.drilled());
        let table = [
            ("pins", !ball && !family.two_ends(), self.pins.is_some()),
            ("pitch", !family.two_ends(), self.pitch.is_some()),
            (
                "body_width",
                family != Family::Header,
                self.body_width.is_some(),
            ),
            (
                "body_length",
                family != Family::Header,
                self.body_length.is_some(),
            ),
            ("height", true, self.height.is_some()),
            (
                "lead_span",
                family.leads() || family == Family::Dip,
                self.lead_span.is_some(),
            ),
            ("lead_length", family.leads(), self.lead_length.is_some()),
            ("lead_width", true, self.lead_width.is_some()),
            (
                "tab_width",
                family == Family::Sot223,
                self.tab_width.is_some(),
            ),
            ("rows", rows, self.rows.is_some()),
            ("columns", ball, self.columns.is_some()),
        ];
        for (name, used, given) in table {
            refuse(name, used, given)?;
            need(name, used, given);
        }
        refuse("pins_left", family.quad(), self.pins_left.is_some())?;
        refuse("row_pitch", rows, self.row_pitch.is_some())?;
        refuse("empty_middle", ball, self.empty_middle.is_some())?;
        refuse(
            "numbering",
            family.grid() && drilled,
            self.numbering.is_some(),
        )?;
        refuse("exposed_pad", family.exposed(), self.exposed_pad.is_some())?;
        // A single number is the middle of a range; the largest is the safe one for a body.
        let one = |v: Option<Size>, old: Nm| v.map_or(old, |s| s.0.1);
        w.pins = self.pins.unwrap_or(w.pins);
        w.side = self.pins_left.unwrap_or(w.pins / 4);
        w.rows = self.rows.unwrap_or(w.rows);
        w.columns = self.columns.unwrap_or(w.columns);
        w.omit = self.empty_middle.map_or(w.omit, |m| (m[0], m[1]));
        w.pitch = one(self.pitch, w.pitch);
        w.row_pitch = one(self.row_pitch, w.pitch);
        let middle = |v: Option<Size>, old: Nm| v.map_or(old, |s| Nm((s.0.0.0 + s.0.1.0) / 2));
        w.width = middle(self.body_width, w.width);
        w.length = middle(self.body_length, w.length);
        w.height = one(self.height, w.height);
        w.span = self.lead_span.map_or(w.span, |s| s.0);
        if family == Family::Dip {
            w.span.0 = w.span.1;
        }
        w.lead = self.lead_length.map_or(w.lead, |s| s.0);
        w.lead_width = self.lead_width.map_or(w.lead_width, |s| s.0);
        w.tab = self.tab_width.map_or(w.tab, |s| s.0);
        // An exposed pad is a surprise when nobody named it, so there is none then.
        w.exposed = match self.exposed_pad {
            Some([x, y]) if (0.0..=200.0).contains(&x) && (0.0..=200.0).contains(&y) => {
                Pt::mm(x, y)
            }
            Some(_) => return Err(("exposed_pad", "The exposed pad is [x, y] in mm".into())),
            None => Pt::default(),
        };
        Ok((w, assumed))
    }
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
                        dx.max(0.0).hypot(dy.max(0.0)) >= GAP - 1e-6,
                        "{family:?}: {dx} {dy}"
                    );
                }
            }
            for d in f.drawings.iter().filter(|d| d.layer == F_SILK) {
                let ends = crate::shape::points(&d.kind);
                let (a, b) = (ends[0], ends[1]);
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
                .filter(|d| d.layer == crate::shape::F_COURTYARD)
                .flat_map(|d| crate::shape::points(&d.kind))
                .collect();
            assert!(!yard.is_empty());
            for q in &copper {
                assert!(yard.iter().any(|p| p.x < q.0.x) && yard.iter().any(|p| p.x > q.1.x));
                assert!(yard.iter().any(|p| p.y < q.0.y) && yard.iter().any(|p| p.y > q.1.y));
            }
        }
    }
    /// Small packages of any shape: the pads keep the gap that is promised, or the reason is told.
    #[test]
    fn random_packages_keep_the_gap() {
        let mut seed = 7_u64;
        let mut next = move |from: f64, to: f64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let v = from + (to - from) * (seed >> 33) as f64 / 2_147_483_648.0;
            Nm::mm((v * 1000.0).round() / 1000.0)
        };
        let (mut made, mut refused) = ([0; 14], 0);
        for i in 0..14_000 {
            let mut w = Wizard::new(Family::ALL[i % 14]);
            w.density = Density::ALL[i / 14 % 3];
            let whole = |v: Nm| v.to_mm() as u32;
            if !w.family.two_ends() && !matches!(w.family, Family::Sot | Family::Sot223) {
                w.pins = whole(next(1.0, 26.0)) * 4;
            }
            w.side = whole(next(1.0, 1.0 + f64::from(w.pins) / 2.0)).max(1);
            if i % 2 == 0 {
                w.side = (w.pins / 4).max(1);
            }
            w.rows = if w.family == Family::Header {
                2
            } else {
                w.rows
            };
            w.pitch = next(0.3, if w.family.drilled() { 3.0 } else { 1.3 });
            w.row_pitch = next(0.3, 3.0);
            (w.width, w.length) = (next(1.0, 9.0), next(1.0, 9.0));
            let tol = |from: Nm, by: Nm| (from, from + by);
            w.span = tol(next(1.0, 9.0), next(0.0, 0.4));
            w.lead = tol(next(0.1, 0.8), next(0.0, 0.4));
            w.lead_width = tol(next(0.1, 0.6), next(0.0, 0.2));
            if w.family.exposed() && i % 3 == 0 {
                w.exposed = Pt::new(next(0.5, 6.0).0, next(0.5, 6.0).0);
            }
            let Ok(f) = w.build() else {
                refused += 1;
                continue;
            };
            made[i % 14] += 1;
            let copper = f.pads.iter().filter(|p| p.layers.contains(&F_CU));
            let copper: Vec<_> = copper.map(pad_box).collect();
            for (i, a) in copper.iter().enumerate() {
                for b in &copper[i + 1..] {
                    let dx = (a.0.x.max(b.0.x) - a.1.x.min(b.1.x)).to_mm();
                    let dy = (a.0.y.max(b.0.y) - a.1.y.min(b.1.y)).to_mm();
                    let gap = dx.max(0.0).hypot(dy.max(0.0));
                    assert!(gap >= GAP - 1e-6, "{gap} {a:?} {b:?} {w:?}");
                }
            }
        }
        println!("made {made:?}, refused {refused}");
        assert!(made.iter().all(|n| *n > 50), "{made:?}, refused {refused}");
    }
    #[test]
    fn pads_list_their_openings() {
        for (family, f) in all() {
            for p in f.pads.iter().filter(|p| !p.number.is_empty()) {
                let want = match family {
                    f if f.drilled() => vec![F_CU, B_CU, F_MASK, B_MASK],
                    // The paste of the exposed pad is in its windows.
                    _ if p.at == Pt::default() && family.exposed() => vec![F_CU, F_MASK],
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
    #[test]
    fn density_levels_order_copper_and_courtyard() {
        for family in Family::ALL {
            let at = |density| {
                let w = Wizard {
                    density,
                    ..Wizard::new(family)
                };
                (w.build().unwrap().pads[0].size.x, w.excess())
            };
            let [a, b, c] = Density::ALL.map(at);
            assert!(a.1 > b.1 && b.1 > c.1, "{family:?}");
            assert!(
                family == Family::Bga || a.0 > b.0 && b.0 > c.0,
                "{family:?} {a:?} {b:?} {c:?}"
            );
        }
    }
    #[test]
    fn grids_leave_out_the_middle_and_count_both_ways() {
        let w = Wizard {
            columns: 10,
            rows: 21,
            row_pitch: Nm::mm(0.8),
            omit: (4, 1),
            ..Wizard::new(Family::Bga)
        };
        let f = w.build().unwrap();
        assert_eq!((f.pads.len(), w.count()), (206, 206));
        assert_eq!(
            (f.pads[0].number.as_str(), f.pads[205].number.as_str()),
            ("A1", "AA10")
        );
        assert!(f.pads.iter().all(|p| p.number != "L5"));
        let w = Wizard {
            down: true,
            ..Wizard::new(Family::Connector)
        };
        let f = w.build().unwrap();
        assert_eq!(f.pads[1].at - f.pads[0].at, Pt::mm(0.0, 2.54));
        assert_eq!(f.pads[4].at - f.pads[0].at, Pt::mm(2.54, 0.0));
    }
    #[test]
    fn requests_name_what_is_wrong_and_what_was_assumed() {
        let read = |v| serde_json::from_value::<Request>(v).map_err(|e| e.to_string());
        let v = serde_json::json!({"package": "SOIC", "pins": 16, "pitch": 0.65, "body_width": 4.4, "body_length": 5,
            "height": "1.2", "lead_span": "6.2-6.6", "lead_length": [0.45, 0.75]});
        let (w, assumed) = read(v).unwrap().wizard().unwrap();
        assert_eq!(
            (w.pins, w.span, assumed),
            (16, (Nm::mm(6.2), Nm::mm(6.6)), vec!["lead_width"])
        );
        let bad = |v| read(v).unwrap().wizard().unwrap_err().0;
        assert_eq!(bad(serde_json::json!({"package": "SO"})), "package");
        assert_eq!(
            bad(serde_json::json!({"package": "chip", "pins": 2})),
            "pins"
        );
        assert_eq!(
            bad(serde_json::json!({"package": "chip", "density": "D"})),
            "density"
        );
        assert!(
            read(serde_json::json!({"package": "chip", "lead_width": "6.6-6.2"}))
                .unwrap_err()
                .contains("in mm")
        );
        assert!(read(serde_json::json!({"package": "chip", "lead": 1})).is_err());
    }
    /// Compares with installed KiCad footprints of the same package: the largest difference of any pad's centre and
    /// side. Run with `--nocapture` for the table.
    #[test]
    fn close_to_installed_footprints() {
        let root =
            std::path::Path::new("/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints");
        if !root.is_dir() {
            println!("skipped: no installed KiCad footprints");
            return;
        }
        // Dimensions as commands take them, and the tolerances of centre and size in mm.
        let cases = [
            (
                "Resistor_SMD.pretty/R_0402_1005Metric",
                0.05,
                0.1,
                r#"{"package":"chip","body_width":1,"body_length":0.5,"height":0.35,"lead_span":"0.95-1.05","lead_length":"0.1-0.3","lead_width":"0.45-0.55"}"#,
            ),
            (
                "Resistor_SMD.pretty/R_0603_1608Metric",
                0.05,
                0.1,
                r#"{"package":"chip","body_width":1.6,"body_length":0.8,"height":0.45,"lead_span":"1.5-1.7","lead_length":"0.15-0.45","lead_width":"0.7-0.9"}"#,
            ),
            (
                "Resistor_SMD.pretty/R_1206_3216Metric",
                0.05,
                0.1,
                r#"{"package":"chip","body_width":3.2,"body_length":1.6,"height":0.55,"lead_span":"3.0-3.4","lead_length":"0.25-0.75","lead_width":"1.45-1.75"}"#,
            ),
            (
                "Capacitor_Tantalum_SMD.pretty/CP_EIA-3216-18_Kemet-A",
                0.12,
                0.25,
                r#"{"package":"moulded","body_width":3.2,"body_length":1.6,"height":1.8,"lead_span":"3.0-3.4","lead_length":"0.5-1.1","lead_width":"1.1-1.3"}"#,
            ),
            (
                "Capacitor_Tantalum_SMD.pretty/CP_EIA-7343-31_Kemet-D",
                0.12,
                0.25,
                r#"{"package":"moulded","body_width":7.3,"body_length":4.3,"height":3.1,"lead_span":"7.0-7.6","lead_length":"1.0-1.6","lead_width":"2.3-2.5"}"#,
            ),
            (
                "Diode_SMD.pretty/D_MiniMELF",
                0.12,
                0.35,
                r#"{"package":"melf","body_width":3.5,"body_length":1.5,"height":1.5,"lead_span":"3.3-3.7","lead_length":"0.25-0.55","lead_width":"1.35-1.6"}"#,
            ),
            (
                "Package_TO_SOT_SMD.pretty/SOT-23",
                0.1,
                0.1,
                r#"{"package":"sot23","pins":3,"pitch":0.95,"body_width":1.3,"body_length":2.9,"height":1.1,"lead_span":"2.1-2.64","lead_length":"0.4-0.6","lead_width":"0.3-0.5"}"#,
            ),
            (
                "Package_TO_SOT_SMD.pretty/SOT-23-5",
                0.1,
                0.1,
                r#"{"package":"sot23","pins":5,"pitch":0.95,"body_width":1.6,"body_length":2.9,"height":1.45,"lead_span":"2.6-3.0","lead_length":"0.3-0.6","lead_width":"0.3-0.5"}"#,
            ),
            (
                "Package_TO_SOT_SMD.pretty/SOT-223-3_TabPin2",
                0.16,
                0.65,
                r#"{"package":"sot223","pins":3,"pitch":2.3,"body_width":3.5,"body_length":6.5,"height":1.8,"lead_span":"6.7-7.3","lead_length":"0.75-1.15","lead_width":"0.6-0.84","tab_width":"2.9-3.1"}"#,
            ),
            (
                "Package_SO.pretty/SOIC-8_3.9x4.9mm_P1.27mm",
                0.1,
                0.1,
                r#"{"package":"soic","pins":8,"pitch":1.27,"body_width":3.9,"body_length":4.9,"height":1.75,"lead_span":"5.8-6.2","lead_length":"0.4-1.27","lead_width":"0.31-0.51"}"#,
            ),
            (
                "Package_SO.pretty/SOIC-16W_7.5x10.3mm_P1.27mm",
                0.1,
                0.1,
                r#"{"package":"soic","pins":16,"pitch":1.27,"body_width":7.5,"body_length":10.3,"height":2.65,"lead_span":"9.97-10.63","lead_length":"0.4-1.27","lead_width":"0.31-0.51"}"#,
            ),
            (
                "Package_SO.pretty/TSSOP-16_4.4x5mm_P0.65mm",
                0.1,
                0.1,
                r#"{"package":"soic","pins":16,"pitch":0.65,"body_width":4.4,"body_length":5,"height":1.2,"lead_span":"6.2-6.6","lead_length":"0.45-0.75","lead_width":"0.19-0.3"}"#,
            ),
            (
                "Package_QFP.pretty/LQFP-48_7x7mm_P0.5mm",
                0.1,
                0.1,
                r#"{"package":"qfp","pins":48,"pitch":0.5,"body_width":7,"body_length":7,"height":1.6,"lead_span":"8.8-9.2","lead_length":"0.45-0.75","lead_width":"0.17-0.27"}"#,
            ),
            (
                "Package_QFP.pretty/TQFP-100_14x14mm_P0.5mm",
                0.1,
                0.1,
                r#"{"package":"qfp","pins":100,"pitch":0.5,"body_width":14,"body_length":14,"height":1.2,"lead_span":"15.8-16.2","lead_length":"0.45-0.75","lead_width":"0.17-0.27"}"#,
            ),
            (
                "Package_DFN_QFN.pretty/QFN-32-1EP_5x5mm_P0.5mm_EP3.1x3.1mm",
                0.1,
                0.1,
                r#"{"package":"qfn","pins":32,"pitch":0.5,"body_width":5,"body_length":5,"height":0.9,"lead_span":"4.9-5.1","lead_length":"0.3-0.5","lead_width":"0.18-0.3","exposed_pad":[3.1,3.1]}"#,
            ),
            (
                "Package_DFN_QFN.pretty/DFN-8-1EP_3x3mm_P0.65mm_EP1.55x2.4mm",
                0.15,
                0.25,
                r#"{"package":"dfn","pins":8,"pitch":0.65,"body_width":3,"body_length":3,"height":0.9,"lead_span":"2.9-3.1","lead_length":"0.3-0.5","lead_width":"0.25-0.35","exposed_pad":[1.55,2.4]}"#,
            ),
            (
                "Package_BGA.pretty/BGA-256_17.0x17.0mm_Layout16x16_P1.0mm_Ball0.5mm_Pad0.4mm_NSMD",
                0.001,
                0.051,
                r#"{"package":"bga","columns":16,"rows":16,"pitch":1,"body_width":17,"body_length":17,"height":1.5,"lead_width":0.5}"#,
            ),
            (
                "Package_BGA.pretty/BGA-36_3.396x3.466mm_Layout6x6_P0.4mm_Ball0.25mm_Pad0.2mm_NSMD",
                0.001,
                0.051,
                r#"{"package":"bga","columns":6,"rows":6,"pitch":0.4,"body_width":3.396,"body_length":3.466,"height":0.5,"lead_width":0.25}"#,
            ),
            (
                "Package_DIP.pretty/DIP-8_W7.62mm",
                0.001,
                0.25,
                r#"{"package":"dip","pins":8,"pitch":2.54,"body_width":6.35,"body_length":9.27,"height":4.5,"lead_span":7.62,"lead_width":"0.36-0.56"}"#,
            ),
            (
                "Connector_PinHeader_2.54mm.pretty/PinHeader_2x05_P2.54mm_Vertical",
                0.001,
                0.1,
                r#"{"package":"header","pins":10,"rows":2,"pitch":2.54,"height":8.5,"lead_width":0.9}"#,
            ),
        ];
        println!("{:<62} {:>7} {:>7}", "footprint", "centre", "size");
        let mut bad = Vec::new();
        for (path, centre, size, dimensions) in cases {
            let Ok(text) = std::fs::read_to_string(root.join(format!("{path}.kicad_mod"))) else {
                println!("{path}: not installed");
                continue;
            };
            let request: Request = serde_json::from_str(dimensions).unwrap();
            let (wizard, assumed) = request.wizard().unwrap();
            assert!(assumed.is_empty(), "{path}: {assumed:?}");
            let (theirs, ours) = (import(&text), wizard.build().unwrap());
            let copper = |f: &Footprint| -> Vec<Pad> {
                let numbered = f.pads.iter().filter(|p| !p.number.is_empty());
                let mut all: Vec<Pad> = numbered.cloned().collect();
                // Through-hole footprints have pin 1 at the origin there, here the middle is.
                let first = all
                    .iter()
                    .find(|p| p.drill.is_some())
                    .map_or(Pt::default(), |p| p.at);
                all.iter_mut().for_each(|p| p.at = p.at - first);
                all.sort_by_key(|p| (p.number.clone(), p.at.x));
                all
            };
            let (a, b) = (copper(&theirs), copper(&ours));
            assert_eq!(a.len(), b.len(), "{path}");
            let (mut far, mut wide) = (0.0_f64, 0.0_f64);
            for (a, b) in a.iter().zip(&b) {
                assert_eq!(a.number, b.number, "{path}");
                far = far.max(cc_geom::dist(a.at, b.at) / 1e6);
                let side = |x: Nm, y: Nm| (x - y).to_mm().abs();
                wide = wide
                    .max(side(a.size.x, b.size.x))
                    .max(side(a.size.y, b.size.y));
            }
            println!(
                "{:<62} {far:>7.3} {wide:>7.3}",
                path.split_once('/').unwrap().1
            );
            if far > centre + 1e-6 || wide > size + 1e-6 {
                bad.push(format!("{path}: {far} {wide}"));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
    fn import(text: &str) -> Footprint {
        cc_kicad::parse_footprint(text).unwrap()
    }
}
