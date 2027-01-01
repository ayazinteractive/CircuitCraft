//! Footprints by name: the regular packages through the wizard, the others from `packages.txt`.
use crate::shape::courtyard;
use crate::wizard::{Family, Wizard};
use cc_model::*;

/// Smallest and largest value in millimetres.
type S = (f64, f64);
/// Body width, length and height, then lead span, lead length and lead width.
type Row = ([f64; 3], S, S, S);

/// The footprint with this name, without the name of the library.
pub fn footprint(name: &str) -> Option<Footprint> {
    let mut f = regular(name)
        .and_then(|w| w.build().ok())
        .or_else(|| listed(name))
        .or_else(|| strip(name))?;
    f.name = name.into();
    Some(f)
}
fn leads(family: Family, pins: u32, pitch: f64, (body, span, lead, width): Row) -> Wizard {
    let range = |s: S| (Nm::mm(s.0), Nm::mm(s.1));
    Wizard {
        pins,
        side: pins / 4,
        pitch: Nm::mm(pitch),
        width: Nm::mm(body[0]),
        length: Nm::mm(body[1]),
        height: Nm::mm(body[2]),
        span: range(span),
        lead: range(lead),
        lead_width: range(width),
        exposed: Pt::default(),
        ..Wizard::new(family)
    }
}
fn regular(name: &str) -> Option<Wizard> {
    use Family::*;
    let two = |family, row| Some(leads(family, 2, 0.0, row));
    let chip = name.strip_prefix("LED_").unwrap_or(name);
    let found = match chip {
        "0402" => two(
            Chip,
            ([1.0, 0.5, 0.35], (0.95, 1.05), (0.15, 0.35), (0.45, 0.55)),
        ),
        "0603" => two(
            Chip,
            ([1.6, 0.8, 0.5], (1.5, 1.7), (0.15, 0.45), (0.7, 0.9)),
        ),
        "0805" => two(
            Chip,
            ([2.0, 1.25, 0.6], (1.85, 2.15), (0.25, 0.65), (1.15, 1.35)),
        ),
        "1206" => two(
            Chip,
            ([3.2, 1.6, 0.6], (3.0, 3.4), (0.3, 0.7), (1.45, 1.75)),
        ),
        "1210" => two(Chip, ([3.2, 2.5, 1.0], (3.0, 3.4), (0.3, 0.7), (2.3, 2.7))),
        "1812" => two(Chip, ([4.5, 3.2, 1.5], (4.3, 4.7), (0.3, 0.9), (3.0, 3.4))),
        "2010" => two(
            Chip,
            ([5.0, 2.5, 0.6], (4.85, 5.15), (0.4, 0.8), (2.35, 2.65)),
        ),
        "2512" => two(
            Chip,
            ([6.3, 3.2, 0.6], (6.15, 6.45), (0.4, 0.8), (3.05, 3.35)),
        ),
        "SMA" => two(
            Moulded,
            ([4.3, 2.6, 2.3], (4.8, 5.28), (0.76, 1.52), (1.27, 1.63)),
        ),
        "SMB" => two(
            Moulded,
            ([4.3, 3.6, 2.3], (5.21, 5.59), (0.76, 1.52), (1.96, 2.21)),
        ),
        "SMC" => two(
            Moulded,
            ([6.9, 5.9, 2.3], (7.75, 8.13), (0.76, 1.52), (2.9, 3.18)),
        ),
        "SOD-123" => two(
            Moulded,
            ([2.7, 1.6, 1.2], (3.55, 3.85), (0.25, 0.6), (0.45, 0.65)),
        ),
        "SOD-323" => two(
            Moulded,
            ([1.7, 1.25, 1.0], (2.3, 2.7), (0.2, 0.45), (0.25, 0.4)),
        ),
        "Tantalum_A" => two(
            Moulded,
            ([3.2, 1.6, 1.6], (3.0, 3.4), (0.5, 1.1), (1.1, 1.3)),
        ),
        "Tantalum_B" => two(
            Moulded,
            ([3.5, 2.8, 1.9], (3.3, 3.7), (0.5, 1.1), (2.1, 2.3)),
        ),
        "Tantalum_C" => two(
            Moulded,
            ([6.0, 3.2, 2.5], (5.7, 6.3), (1.0, 1.6), (2.1, 2.3)),
        ),
        "Tantalum_D" => two(
            Moulded,
            ([7.3, 4.3, 2.8], (7.0, 7.6), (1.0, 1.6), (2.3, 2.5)),
        ),
        _ => None,
    };
    if found.is_some() {
        return found;
    }
    let (plain, exposed) = match name.strip_suffix("-EP") {
        Some(n) => (n, true),
        None => (name, false),
    };
    if name == "SOT-223" {
        return Some(Wizard::new(Sot223));
    }
    let (kind, pins) = plain.split_once('-')?;
    let wide = pins.ends_with('W');
    let pins = pins.trim_end_matches('W').trim_end_matches("_5.3mm");
    let sot = ([1.6, 2.9, 1.1], (2.6, 3.0), (0.3, 0.6), (0.3, 0.5));
    match name {
        "SOT-23" => return Some(Wizard::new(Sot)),
        "SOT-23-5" => return Some(leads(Sot, 5, 0.95, sot)),
        "SOT-23-6" => return Some(leads(Sot, 6, 0.95, sot)),
        "SOT-353" => {
            let row = ([1.25, 2.0, 1.0], (1.8, 2.4), (0.26, 0.46), (0.15, 0.3));
            return Some(leads(Sot, 5, 0.65, row));
        }
        "SOIC-8_5.3mm" => {
            let row = ([5.3, 5.3, 2.0], (7.7, 8.1), (0.5, 0.8), (0.35, 0.48));
            return Some(leads(Soic, 8, 1.27, row));
        }
        _ => {}
    }
    let n: u32 = pins.parse().ok()?;
    let half = f64::from(n / 2);
    let mut w = match kind {
        "SOIC" if wide => {
            let row = (
                [7.5, half * 1.27 + 0.14, 2.5],
                (9.97, 10.63),
                (0.4, 1.27),
                (0.31, 0.51),
            );
            leads(Soic, n, 1.27, row)
        }
        "SOIC" => {
            let row = (
                [3.9, half * 1.27 - 0.24, 1.75],
                (5.8, 6.2),
                (0.4, 1.27),
                (0.31, 0.51),
            );
            leads(Soic, n, 1.27, row)
        }
        "TSSOP" => {
            let long = (half * 0.65 + 0.2).max(3.0);
            let row = ([4.4, long, 1.2], (6.2, 6.6), (0.45, 0.75), (0.19, 0.3));
            leads(Soic, n, 0.65, row)
        }
        "SSOP" => {
            let row = (
                [5.3, half * 0.65 + 1.0, 2.0],
                (7.4, 8.2),
                (0.55, 0.95),
                (0.19, 0.33),
            );
            leads(Soic, n, 0.65, row)
        }
        "MSOP" => {
            let (pitch, width) = if n == 10 {
                (0.5, (0.17, 0.27))
            } else {
                (0.65, (0.22, 0.38))
            };
            let row = ([3.0, 3.0, 1.1], (4.75, 5.05), (0.4, 0.7), width);
            leads(Soic, n, pitch, row)
        }
        "LQFP" | "TQFP" => {
            let (side, pitch, width) = match n {
                32 => (7.0, 0.8, (0.3, 0.45)),
                44 => (10.0, 0.8, (0.3, 0.45)),
                48 => (7.0, 0.5, (0.17, 0.27)),
                64 => (10.0, 0.5, (0.17, 0.27)),
                100 => (14.0, 0.5, (0.17, 0.27)),
                _ => return None,
            };
            let row = (
                [side, side, 1.6],
                (side + 1.8, side + 2.2),
                (0.45, 0.75),
                width,
            );
            leads(Qfp, n, pitch, row)
        }
        "QFN" => {
            let (side, pitch, pad, width) = match n {
                // That of motion sensors, which has nothing to solder below.
                24 => (4.0, 0.5, 0.0, (0.15, 0.2)),
                28 => (5.0, 0.5, 3.35, (0.15, 0.2)),
                48 => (7.0, 0.5, 5.6, (0.2, 0.3)),
                // Thin enough for the usual clearance of 0.2 mm.
                56 => (7.0, 0.4, 3.2, (0.1, 0.16)),
                _ => return None,
            };
            let row = (
                [side, side, 0.9],
                (side - 0.1, side + 0.1),
                (0.3, 0.5),
                width,
            );
            Wizard {
                exposed: Pt::mm(pad, pad),
                ..leads(Qfn, n, pitch, row)
            }
        }
        "DIP" if n >= 8 => {
            let apart = if n > 28 { 15.24 } else { 7.62 };
            let row = (
                [apart - 1.27, half * 2.54, 4.5],
                (apart, apart),
                (0.0, 0.0),
                (0.36, 0.56),
            );
            leads(Dip, n, 2.54, row)
        }
        _ => return None,
    };
    if exposed {
        w.exposed = match name {
            "SOIC-8-EP" => Pt::mm(2.4, 3.1),
            "TSSOP-16-EP" => Pt::mm(2.46, 2.46),
            _ => Pt::mm(3.1, 5.18),
        };
    }
    Some(w)
}
/// A row or two of pins: headers, terminal blocks and cable connectors.
fn strip(name: &str) -> Option<Footprint> {
    let (kind, size) = name.rsplit_once('_')?;
    let (rows, n) = size.split_once('x')?;
    let (rows, n): (u32, u32) = (rows.parse().ok()?, n.parse().ok()?);
    if !(1..=2).contains(&rows) || !(1..=40).contains(&n) {
        return None;
    }
    // pitch, pad width and length, hole, body depth, its height, where its middle is above the pins
    let (pitch, pad, hole, depth, height, off): (f64, [f64; 2], f64, f64, f64, f64) = match kind {
        "Header" => (2.54, [1.7, 1.7], 1.0, 2.54 * f64::from(rows), 8.5, 0.0),
        "ScrewTerminal_P5.08" => (5.08, [2.6, 2.6], 1.3, 9.8, 13.0, 0.3),
        "ScrewTerminal_P3.50" => (3.5, [2.0, 2.0], 1.2, 7.6, 8.5, 0.3),
        "JST_XH" => (2.5, [1.7, 2.0], 1.0, 5.75, 7.0, -0.5),
        "JST_PH" => (2.0, [1.2, 1.75], 0.75, 4.5, 6.0, -0.55),
        _ => return None,
    };
    let mut pads = Vec::new();
    for i in 0..n * rows {
        // Two rows are numbered across, as people count the pins of a header.
        let (column, row) = (i / rows, i % rows);
        let x = (f64::from(column) - f64::from(n - 1) / 2.0) * pitch;
        let y = (f64::from(rows - 1) / 2.0 - f64::from(row)) * pitch;
        pads.push(drilled(i + 1, (x, y), pad, [hole, hole]));
    }
    let margin = if kind.starts_with("JST") {
        2.45
    } else {
        pitch / 2.0
    };
    let half = f64::from(n - 1) * pitch / 2.0 + margin;
    let body = ([-half, off - depth / 2.0], [half, off + depth / 2.0]);
    Some(finish(pads, body, height, Family::Header))
}
fn drilled(number: impl ToString, at: (f64, f64), size: [f64; 2], hole: [f64; 2]) -> Pad {
    let number = number.to_string();
    Pad {
        shape: match () {
            () if number == "1" => PadShape::Rect,
            () if size[0] == size[1] => PadShape::Round,
            () => PadShape::Oval,
        },
        number,
        at: Pt::mm(at.0, at.1),
        rot: Angle(0),
        size: Pt::mm(size[0], size[1]),
        drill: Some(Drill {
            size: Pt::mm(hole[0], hole[1]),
            plated: true,
        }),
        layers: vec![F_CU, B_CU, F_MASK, B_MASK],
        margin: Default::default(),
    }
}
fn finish(pads: Vec<Pad>, body: ([f64; 2], [f64; 2]), height: f64, look: Family) -> Footprint {
    let mut f = Footprint {
        pads,
        height: Nm::mm(height),
        ..Default::default()
    };
    // The wizard draws around the middle.
    let (a, b) = body;
    let mid = Pt::mm((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
    let shift = |f: &mut Footprint, by: Pt| {
        f.pads.iter_mut().for_each(|p| p.at = p.at + by);
        for d in &mut f.drawings {
            d.kind = crate::shape::moved(&d.kind, by);
        }
    };
    shift(&mut f, Pt::default() - mid);
    if b[0] > a[0] {
        Wizard::new(look).art(&mut f, (b[0] - a[0]) / 2.0, (b[1] - a[1]) / 2.0);
    }
    if height <= 0.0 {
        // A hole or a test point is only what it is.
        f.drawings.retain(|d| d.layer != F_SILK);
    }
    shift(&mut f, mid);
    courtyard(&mut f, Nm::mm(if height > 7.0 { 0.5 } else { 0.25 }));
    f
}
fn pair(text: &str, by: char) -> Option<[f64; 2]> {
    let (a, b) = text.split_once(by)?;
    Some([a.parse().ok()?, b.parse().ok()?])
}
fn listed(name: &str) -> Option<Footprint> {
    let all = include_str!("packages.txt").lines();
    let line = all
        .filter(|l| !l.starts_with('#'))
        .find(|l| l.split(" ; ").next() == Some(name))?;
    let mut cells = line.split(" ; ").skip(1);
    let size: Vec<f64> = cells
        .next()?
        .split('x')
        .filter_map(|v| v.parse().ok())
        .collect();
    let &[w, l, h] = size.as_slice() else {
        return None;
    };
    let mut pads = Vec::new();
    for cell in cells {
        pads.extend(pad(cell)?);
    }
    let look = match () {
        () if name.starts_with("CP_") || name.starts_with("DO-") || name.starts_with("LED_D") => {
            Family::Moulded
        }
        () if pads.len() == 2 => Family::Chip,
        // Another pad lies above the first, so its mark goes beside it.
        () if pads.first().is_some_and(|p| p.at.y.0 > 0) => Family::Header,
        () => Family::Soic,
    };
    // The origin is the middle of the pads, where a machine takes the part.
    let box_of = |v: Vec<&Pad>| {
        let corners: Vec<Pt> = v.into_iter().flat_map(crate::shape::pad_ring).collect();
        crate::shape::bounds(&corners)
    };
    let numbered = pads.iter().filter(|p| !p.number.is_empty()).collect();
    let (a, b) = box_of(numbered).or_else(|| box_of(pads.iter().collect()))?;
    let mid = Pt::new((a.x + b.x).0 / 2, (a.y + b.y).0 / 2);
    pads.iter_mut().for_each(|p| p.at = p.at - mid);
    let (x, y) = (mid.x.to_mm(), mid.y.to_mm());
    let body = ([-w / 2.0 - x, -l / 2.0 - y], [w / 2.0 - x, l / 2.0 - y]);
    Some(finish(pads, body, h, look))
}
/// "1-8/2 @-1.27,-3.81 +0,2.54 1.7x1.7 d1"
fn pad(text: &str) -> Option<Vec<Pad>> {
    let mut words = text.split_whitespace();
    let numbers = words.next()?;
    let [mut x, mut y] = pair(words.next()?.strip_prefix('@')?, ',')?;
    let mut word = words.next()?;
    let mut step = [0.0; 2];
    if let Some(s) = word.strip_prefix('+') {
        step = pair(s, ',')?;
        word = words.next()?;
    }
    let size = pair(word, 'x')?;
    let hole = words.next().filter(|h| *h != "smd");
    let (range, by) = match numbers.split_once('/') {
        Some((r, by)) if r.contains('-') => (r, by.parse().ok()?),
        _ => (numbers, 1),
    };
    let names: Vec<String> = match range.split_once('-') {
        Some((a, b)) => {
            let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
            (a..=b).step_by(by).map(|n| n.to_string()).collect()
        }
        None if range == "_" => vec![String::new()],
        None => vec![range.into()],
    };
    let mut out = Vec::new();
    for number in names {
        out.push(match hole {
            Some(h) => {
                let (kind, d) = h.split_at(1);
                let d = pair(d, 'x').or_else(|| d.parse().ok().map(|v| [v, v]))?;
                let mut p = drilled(number, (x, y), size, d);
                if kind == "n" {
                    p.layers = vec![F_MASK, B_MASK];
                    if let Some(d) = &mut p.drill {
                        d.plated = false;
                    }
                }
                p
            }
            None => Pad {
                shape: PadShape::RoundRect {
                    radius: Nm::mm((size[0].min(size[1]) * 0.25).min(0.25)),
                },
                drill: None,
                layers: vec![F_CU, F_MASK, F_PASTE],
                ..drilled(number, (x, y), size, [0.0; 2])
            },
        });
        (x, y) = (x + step[0], y + step[1]);
    }
    Some(out)
}
