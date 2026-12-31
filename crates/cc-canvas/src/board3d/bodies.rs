//! Simple bodies for parts, chosen by the package family in the footprint's name.
use super::raster::Paint;
use super::scene::{Builder, directions, to_board};
use cc_model::{Placed, Pt};
use egui::Color32;

const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
// Colors of real materials, the same in both themes.
pub(super) const EPOXY: Color32 = c(52, 54, 59);
const DOT: Color32 = c(120, 123, 130);
const TIN: Color32 = c(198, 201, 206);
const GOLD: Color32 = c(214, 180, 98);
const RESISTOR: Color32 = c(40, 42, 50);
const CERAMIC: Color32 = c(196, 168, 128);
const FERRITE: Color32 = c(88, 90, 96);
const WHITE: Color32 = c(232, 232, 226);
const LENS: Color32 = c(244, 214, 120);
const SLEEVE: Color32 = c(50, 62, 88);
const PLASTIC: Color32 = c(38, 40, 45);

/// Footprint coordinates in mm, y down.
type P = (f64, f64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Family {
    Resistor,
    Capacitor,
    Inductor,
    Diode,
    Led,
    /// Leads on two or four sides.
    Leaded,
    /// No leads: QFN, BGA.
    Flat,
    Header,
    Socket,
    /// A standing can: electrolytic capacitor.
    Can,
    /// A round body lying between two holes.
    Axial,
    Other,
}

/// `designator` decides when the name is only a size such as "0805".
pub(super) fn family(name: &str, designator: &str) -> Family {
    let n = name.rsplit(':').next().unwrap_or_default().to_uppercase();
    let has = |list: &[&str]| list.iter().any(|k| n.contains(k));
    let letter = if n.starts_with(|c: char| c.is_ascii_digit()) {
        designator.to_uppercase()
    } else {
        n.split('_').next().unwrap_or_default().to_string()
    };
    let kind = letter.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?');
    match () {
        () if has(&["PINSOCKET"]) => Family::Socket,
        () if has(&["PINHEADER", "HDR-", "HEADER"]) => Family::Header,
        () if has(&["AXIAL", "DO-35", "DO-41"]) => Family::Axial,
        () if has(&["RADIAL_D"]) => Family::Can,
        () if has(&["QFN", "DFN", "BGA", "LGA", "WLCSP", "SON-"]) => Family::Flat,
        () if has(&["SOIC", "SOP", "SOT", "QFP", "DIP", "SC-70", "SO-"]) => Family::Leaded,
        () => match kind {
            "LED" => Family::Led,
            "R" => Family::Resistor,
            "C" | "CP" => Family::Capacitor,
            "L" | "FB" => Family::Inductor,
            "D" => Family::Diode,
            _ => Family::Other,
        },
    }
}

fn size_ok(v: f64) -> bool {
    (0.05..=100.0).contains(&v)
}
/// The number at the start of a text.
fn lead(s: &str) -> Option<f64> {
    let end = s.find(|c: char| !c.is_ascii_digit() && c != '.');
    let v = s.get(..end.unwrap_or(s.len()))?.parse().ok()?;
    size_ok(v).then_some(v)
}
/// The number after a key: 5 in "CP_RADIAL_D5.0MM" for "_D".
fn after(name: &str, key: &str) -> Option<f64> {
    name.match_indices(key)
        .find_map(|(i, _)| lead(&name[i + key.len()..]))
}
/// Body size written as "3.9x4.9mm".
fn by(name: &str) -> Option<P> {
    name.split('_').find_map(|w| {
        let (a, b) = w.split_once('X')?;
        let b = &b[..b.find("MM")?];
        Some((lead(a)?, lead(b)?))
    })
}
/// Length and width of a chip from its metric or imperial code.
fn chip(name: &str) -> Option<P> {
    let digits = |w: &str| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit());
    let mut words = name.split(['_', '-', ':']);
    if let Some(d) = words
        .clone()
        .find_map(|w| w.strip_suffix("METRIC").filter(|d| digits(d)))
    {
        let part = |r| d.get(r).and_then(|v: &str| v.parse::<f64>().ok());
        let (l, w) = (part(0..2)? / 10.0, part(2..4)? / 10.0);
        return (size_ok(l) && size_ok(w)).then_some((l, w));
    }
    let code = words.find(|w| digits(w))?;
    let sizes = [
        ("0201", (0.6, 0.3)),
        ("0402", (1.0, 0.5)),
        ("0603", (1.6, 0.8)),
        ("0805", (2.0, 1.25)),
        ("1206", (3.2, 1.6)),
        ("1210", (3.2, 2.5)),
        ("1812", (4.5, 3.2)),
        ("2010", (5.0, 2.5)),
        ("2512", (6.3, 3.2)),
    ];
    sizes.iter().find(|s| s.0 == code).map(|s| s.1)
}

fn rect((x, y): P, (hx, hy): P) -> Vec<P> {
    vec![
        (x - hx, y - hy),
        (x + hx, y - hy),
        (x + hx, y + hy),
        (x - hx, y + hy),
    ]
}
fn round((x, y): P, r: f64) -> Vec<P> {
    let at = |i: i32| f64::from(i) * std::f64::consts::TAU / 24.0;
    (0..24)
        .map(|i| (x + r * at(i).cos(), y + r * at(i).sin()))
        .collect()
}

struct Pen<'a> {
    b: &'a mut Builder,
    f: &'a Placed,
}
impl Pen<'_> {
    fn at(&self, (x, y): P, z: f64) -> [f32; 3] {
        let nm = |v: f64| (v * 1e6).round() as i64;
        let z = self.b.z + z as f32;
        let p = to_board(Pt::new(nm(x), nm(y)), self.f);
        self.b.at(p, if self.f.back { -z } else { z })
    }
    /// Walls from `base` to `top` and a lid; `top` has as many corners as `base`.
    fn solid(&mut self, base: &[P], top: &[P], (z0, z1): P, color: Color32) {
        let paint = Paint::Solid(color);
        let low: Vec<_> = base.iter().map(|p| self.at(*p, z0)).collect();
        let high: Vec<_> = top.iter().map(|p| self.at(*p, z1)).collect();
        let n = low.len().min(high.len());
        let around = directions(&low, &high);
        for i in 0..n {
            let j = (i + 1) % n;
            self.b.wall(
                [low[i], low[j], high[j], high[i]],
                [around[i], around[j]],
                paint,
            );
        }
        // What stands on the board needs no underside.
        let lids = [Some(high), (z0 != 0.0).then_some(low)];
        for ring in lids.into_iter().flatten() {
            for i in 1..n.saturating_sub(1) {
                self.b.tri([ring[0], ring[i], ring[i + 1]], paint);
            }
        }
    }
    fn block(&mut self, mid: P, half: P, z: P, color: Color32) {
        let r = rect(mid, half);
        self.solid(&r, &r, z, color);
    }
    /// A block with its upper edges drawn in, as molded bodies have them.
    fn molded(&mut self, mid: P, half: P, z: P, color: Color32) {
        let cut = (half.0.min(half.1) * 0.12).min(0.15);
        let waist = z.0 + (z.1 - z.0) * 0.55;
        let (wide, top) = (rect(mid, half), rect(mid, (half.0 - cut, half.1 - cut)));
        self.solid(&wide, &wide, (z.0, waist), color);
        self.solid(&wide, &top, (waist, z.1), color);
    }
}

/// Draws the body of a known family. `false`: the caller draws a plain box.
pub(super) fn body(b: &mut Builder, f: &Placed) -> bool {
    let fp = &f.footprint;
    let name = fp
        .name
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_uppercase();
    let kind = family(&fp.name, &f.designator);
    let pads: Vec<Lead> = fp.pads.iter().map(Lead::new).collect();
    let Some((lo, hi)) = extent(&pads) else {
        return false;
    };
    let mid = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let given = Some(fp.height.to_mm()).filter(|h| size_ok(*h));
    let drilled = pads.iter().any(|p| p.drilled);
    let mut pen = Pen { b, f };
    match kind {
        Family::Other => return false,
        Family::Header | Family::Socket => {
            let half = (pitch(&pads).unwrap_or(2.54) / 2.0).min(1.27) * 0.98;
            let socket = kind == Family::Socket;
            let tall = given.unwrap_or(8.5);
            let housing = if socket { tall } else { (half * 2.0).min(tall) };
            // Through the board and out on the other side.
            let through = -f64::from(pen.b.z) * 2.0 - 1.5;
            let pin = (half * 0.25, half * 0.25);
            for p in &pads {
                pen.block(p.at, (half, half), (0.0, housing), PLASTIC);
                if p.drilled {
                    pen.block(p.at, pin, (through, 0.0), GOLD);
                }
                if socket {
                    let r = (half * 0.4, half * 0.4);
                    pen.block(p.at, r, (housing, housing + 0.01), Color32::BLACK);
                } else {
                    pen.block(p.at, pin, (housing, tall), GOLD);
                }
            }
        }
        Family::Can => {
            let r = after(&name, "_D").unwrap_or((hi.0 - lo.0).max(hi.1 - lo.1)) / 2.0;
            let h = given.unwrap_or((r * 3.0).clamp(4.0, 25.0));
            let (side, lid) = (round(mid, r), round(mid, r * 0.9));
            pen.solid(&side, &side, (0.0, h * 0.95), SLEEVE);
            pen.solid(&side, &lid, (h * 0.95, h), TIN);
        }
        Family::Leaded | Family::Flat => {
            let sides = sides(&pads, mid);
            let half = by(&name)
                .map(|s| (s.0 / 2.0, s.1 / 2.0))
                .unwrap_or_else(|| inner(&pads, &sides, mid, (lo, hi), kind));
            if half.0 <= 0.0 || half.1 <= 0.0 {
                return false;
            }
            let h = given.unwrap_or(if drilled { 3.8 } else { 1.2 });
            let lift = match () {
                () if kind == Family::Flat || h < 0.4 => 0.02,
                () if drilled => 0.5_f64.min(h * 0.3),
                () => 0.1,
            };
            pen.molded(mid, half, (lift, h), EPOXY);
            if kind == Family::Leaded {
                for (p, side) in pads.iter().zip(&sides) {
                    lead_shape(&mut pen, p, *side, mid, half, (lift + h) / 2.0);
                }
            }
            if let Some(p) = pads.first() {
                // The mark of pin 1 in its corner.
                let r = (half.0.min(half.1) * 0.12).clamp(0.08, 0.5);
                let near = |v: f64, m: f64, h: f64| {
                    let most = (h - r * 2.6).max(0.0);
                    m + (v - m).clamp(-most, most)
                };
                let at = (near(p.at.0, mid.0, half.0), near(p.at.1, mid.1, half.1));
                let ring = round(at, r);
                pen.solid(&ring, &ring, (h, h + 0.01), DOT);
            }
        }
        _ => return two_pins(&mut pen, &pads, &name, kind, (lo, hi), given),
    }
    true
}
/// Chips, diodes, LEDs and axial parts. Only footprints in line with an axis have a known body.
fn two_pins(
    pen: &mut Pen,
    pads: &[Lead],
    name: &str,
    kind: Family,
    (lo, hi): (P, P),
    given: Option<f64>,
) -> bool {
    let [a, b] = pads else {
        return false;
    };
    let mid = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let flat = (a.at.1 - b.at.1).abs() < (a.at.0 - b.at.0).abs();
    let turn = |p: P| if flat { p } else { (p.1, p.0) };
    let span = turn((hi.0 - lo.0, hi.1 - lo.1));
    let apart = turn((a.at.0 - b.at.0, a.at.1 - b.at.1)).0.abs();
    let color = match kind {
        Family::Resistor => RESISTOR,
        Family::Capacitor => CERAMIC,
        Family::Inductor => FERRITE,
        Family::Led => WHITE,
        Family::Axial if name.starts_with('R') => CERAMIC,
        _ => EPOXY,
    };
    if a.drilled || b.drilled {
        if kind == Family::Led {
            let r = after(name, "_D").unwrap_or(5.0) / 2.0;
            let h = given.unwrap_or(r * 3.4);
            let (side, lid) = (round(mid, r), round(mid, r * 0.55));
            let rim = round(mid, r * 1.15);
            pen.solid(&rim, &rim, (0.0, h * 0.12), LENS);
            pen.solid(&side, &side, (h * 0.12, h * 0.7), LENS);
            pen.solid(&side, &lid, (h * 0.7, h), LENS);
            return true;
        }
        let long = after(name, "_L").unwrap_or(apart * 0.6);
        let wide = after(name, "_D")
            .filter(|d| *d < long.max(apart))
            .unwrap_or(long * 0.35);
        let h = given.unwrap_or(wide);
        pen.molded(mid, turn((long / 2.0, wide / 2.0)), (0.1, h + 0.1), color);
        let z = h / 2.0 + 0.1;
        for p in [a, b] {
            let to = ((p.at.0 + mid.0) / 2.0, (p.at.1 + mid.1) / 2.0);
            pen.block(to, turn((apart / 4.0, 0.25)), (z - 0.25, z + 0.25), TIN);
            pen.block(p.at, (0.25, 0.25), (0.0, z + 0.25), TIN);
        }
        return true;
    }
    let (long, wide) = chip(name).unwrap_or((span.0 * 0.8, span.1 * 0.9));
    let h = given.unwrap_or(match kind {
        Family::Resistor => (wide * 0.45).min(0.6),
        Family::Capacitor | Family::Inductor => (wide * 0.9).min(2.5),
        _ => (wide * 0.6).min(1.2),
    });
    let (cap, half) = (long * 0.2, (long / 2.0, wide / 2.0));
    pen.block(mid, turn((half.0 - cap, half.1 * 0.98)), (0.0, h), color);
    for side in [-1.0, 1.0] {
        let (dx, dy) = turn((side * (half.0 - cap / 2.0), 0.0));
        let at = (mid.0 + dx, mid.1 + dy);
        pen.block(at, turn((cap / 2.0, half.1)), (0.0, h * 1.03), TIN);
    }
    if kind == Family::Led {
        let r = (wide * 0.32).min(long * 0.25);
        let (low, high) = (round(mid, r), round(mid, r * 0.8));
        pen.solid(&low, &high, (h, h * 1.15), LENS);
    }
    true
}

struct Lead {
    at: P,
    /// Half the size along x and y, turned with the pad.
    half: P,
    drilled: bool,
}
impl Lead {
    fn new(p: &cc_model::Pad) -> Self {
        let turned = (i64::from(p.rot.0).rem_euclid(180_000) - 90_000).abs() < 45_000;
        let (w, h) = (p.size.x.to_mm() / 2.0, p.size.y.to_mm() / 2.0);
        Lead {
            at: (p.at.x.to_mm(), p.at.y.to_mm()),
            half: if turned { (h, w) } else { (w, h) },
            drilled: p.drill.is_some(),
        }
    }
}
fn extent(pads: &[Lead]) -> Option<(P, P)> {
    pads.iter().fold(None, |r: Option<(P, P)>, p| {
        let lo = (p.at.0 - p.half.0, p.at.1 - p.half.1);
        let hi = (p.at.0 + p.half.0, p.at.1 + p.half.1);
        let (a, b) = r.unwrap_or((lo, hi));
        Some((
            (a.0.min(lo.0), a.1.min(lo.1)),
            (b.0.max(hi.0), b.1.max(hi.1)),
        ))
    })
}
/// The distance from the first pad to its nearest neighbour.
fn pitch(pads: &[Lead]) -> Option<f64> {
    let (first, rest) = pads.split_first()?;
    rest.iter()
        .map(|p| (p.at.0 - first.at.0).hypot(p.at.1 - first.at.1))
        .min_by(f64::total_cmp)
        .filter(|d| *d > 0.2)
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    X,
    Y,
    /// Under the body.
    Below,
}
/// Which way the lead of each pad leaves the body.
fn sides(pads: &[Lead], mid: P) -> Vec<Side> {
    let off = |p: &Lead| ((p.at.0 - mid.0).abs(), (p.at.1 - mid.1).abs());
    let far = pads
        .iter()
        .map(off)
        .fold((0.0_f64, 0.0_f64), |a, b| (a.0.max(b.0), a.1.max(b.1)));
    let below = |p: &Lead| off(p).0 < far.0 * 0.5 && off(p).1 < far.1 * 0.5;
    // Two rows: every pad has the same distance from the middle.
    let row = |k: fn(P) -> f64, far: f64| {
        far > 0.0 && pads.iter().all(|p| below(p) || k(off(p)) > far * 0.85)
    };
    let (x, y) = (row(|p| p.0, far.0), row(|p| p.1, far.1));
    pads.iter()
        .map(|p| match () {
            () if below(p) => Side::Below,
            // Four pads in the corners: the leads leave along the long side of the pad.
            () if x && y && p.half.1 > p.half.0 => Side::Y,
            () if x => Side::X,
            () if y => Side::Y,
            () if off(p).0 > far.0 * 0.95 => Side::X,
            () => Side::Y,
        })
        .collect()
}
/// Half the body between the pads when the name does not give its size.
fn inner(pads: &[Lead], sides: &[Side], mid: P, (lo, hi): (P, P), kind: Family) -> P {
    let outer = ((hi.0 - lo.0) / 2.0, (hi.1 - lo.1) / 2.0);
    if kind == Family::Flat {
        return outer;
    }
    let room = |side: Side, k: fn(P) -> f64, outer: f64| {
        let gaps = pads.iter().zip(sides).filter(|p| *p.1 == side);
        // Pads of small packages reach under the body, so the gap alone would make it too thin.
        gaps.map(|(p, _)| ((k(p.at) - k(mid)).abs(), k(p.half)))
            .map(|(at, half)| (at - half - 0.05).max(at * 0.7))
            .min_by(f64::total_cmp)
            .unwrap_or(outer)
    };
    (
        room(Side::X, |p| p.0, outer.0),
        room(Side::Y, |p| p.1, outer.1),
    )
}
/// A flat foot on the pad and a step up to the body; for a hole a leg through the board.
fn lead_shape(pen: &mut Pen, p: &Lead, side: Side, mid: P, half: P, exit: f64) {
    let swap = match side {
        Side::X => false,
        Side::Y => true,
        Side::Below => return,
    };
    let turn = |p: P| if swap { (p.1, p.0) } else { p };
    let (at, pad, mid, half) = (turn(p.at), turn(p.half), turn(mid), turn(half));
    let out = if at.0 < mid.0 { -1.0 } else { 1.0 };
    let edge = mid.0 + out * half.0;
    let thick = 0.15;
    if p.drilled {
        let wide = (pad.1 * 0.8).min(0.6);
        let through = -f64::from(pen.b.z) * 2.0 - 1.2;
        let m = ((edge + at.0) / 2.0, at.1);
        let long = ((at.0 - edge).abs() / 2.0 + 0.12, wide);
        pen.block(turn(m), turn(long), (exit - thick, exit + thick), TIN);
        pen.block(turn(at), turn((0.12, wide * 0.5)), (through, exit), TIN);
        return;
    }
    let wide = pad.1 * 0.7;
    // The foot covers the outer part of the pad.
    let (tip, heel) = (at.0 + out * pad.0 * 0.8, at.0 - out * pad.0 * 0.1);
    let foot = ((tip + heel) / 2.0, at.1);
    let long = (tip - heel).abs() / 2.0;
    pen.block(turn(foot), turn((long, wide)), (0.0, thick), TIN);
    let post = (heel + out * thick / 2.0, at.1);
    pen.block(turn(post), turn((thick / 2.0, wide)), (0.0, exit), TIN);
    let knee = heel + out * thick;
    if (knee - edge) * out > 0.0 {
        let arm = ((knee + edge) / 2.0, at.1);
        let long = (knee - edge).abs() / 2.0;
        pen.block(turn(arm), turn((long, wide)), (exit - thick, exit), TIN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn family_comes_from_the_name() {
        use Family as F;
        for (name, designator, want) in [
            ("Resistor_SMD:R_0805_2012Metric", "R1", F::Resistor),
            ("0805", "R1", F::Resistor),
            ("0805", "C12", F::Capacitor),
            ("LED_SMD:LED_0603_1608Metric", "D1", F::Led),
            ("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", "U1", F::Leaded),
            ("SOT-23", "Q1", F::Leaded),
            ("Package_QFP:LQFP-48_7x7mm_P0.5mm", "U2", F::Leaded),
            ("Package_DFN_QFN:QFN-16-1EP_3x3mm", "U2", F::Flat),
            ("Conn:PinHeader_1x04_P2.54mm_Vertical", "J1", F::Header),
            ("Conn:PinSocket_1x04_P2.54mm", "J1", F::Socket),
            ("Cap:CP_Radial_D5.0mm_P2.50mm", "C1", F::Can),
            ("Res:R_Axial_DIN0207_L6.3mm_D2.5mm", "R1", F::Axial),
            ("Crystal:Crystal_HC49-4H_Vertical", "Y1", F::Other),
            ("", "", F::Other),
            (":", "é", F::Other),
        ] {
            assert_eq!(family(name, designator), want, "{name}");
        }
    }
    #[test]
    fn sizes_come_from_the_name() {
        assert_eq!(by("SOIC-8_3.9X4.9MM_P1.27MM"), Some((3.9, 4.9)));
        assert_eq!(chip("R_0805_2012METRIC"), Some((2.0, 1.2)));
        assert_eq!(chip("0603"), Some((1.6, 0.8)));
        assert_eq!(after("CP_RADIAL_D5.0MM_P2.50MM", "_D"), Some(5.0));
        for odd in ["X", "1X", "éXéMM", "R_0000METRIC", "_D", "_D99999MM"] {
            assert_eq!((by(odd), chip(odd), after(odd, "_D")), (None, None, None));
        }
    }
    #[test]
    fn leads_leave_on_the_right_side() {
        let pad = |x: f64, y: f64| Lead {
            at: (x, y),
            half: (0.3, 0.3),
            drilled: false,
        };
        // SOT-23: one row above, one below. SOIC: left and right, also at the corners.
        let sot = [pad(-0.95, 1.0), pad(0.95, 1.0), pad(0.0, -1.0)];
        assert_eq!(sides(&sot, (0.0, 0.0)), [Side::Y; 3]);
        let mut soic: Vec<_> = (0..4).map(|i| pad(-2.7, f64::from(i) - 1.5)).collect();
        soic.extend((0..4).map(|i| pad(2.7, f64::from(i) - 1.5)));
        soic.push(pad(0.0, 0.0));
        let got = sides(&soic, (0.0, 0.0));
        assert!(got[..8].iter().all(|s| *s == Side::X) && got[8] == Side::Below);
        let quad = [
            pad(-3.0, 1.0),
            pad(3.0, -1.0),
            pad(1.0, 3.0),
            pad(-1.0, -3.0),
        ];
        let want = [Side::X, Side::X, Side::Y, Side::Y];
        assert_eq!(sides(&quad, (0.0, 0.0)), want);
    }
}
