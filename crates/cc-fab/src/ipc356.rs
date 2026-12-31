//! IPC-D-356A: the netlist for the electrical test of the bare board. Fixed columns, 80 characters a line.
use crate::features::{on_board, pad_angle, pad_net, pad_size};
use crate::handoff::Names;
use crate::sheet::title;
use crate::{Art, art, opens, span};
use cc_model::*;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Nets on the board and their names in the file.
fn aliases(b: &Board) -> BTreeMap<&str, String> {
    let pads = b
        .footprints
        .values()
        .flat_map(|f| f.footprint.pads.iter().filter_map(|q| pad_net(f, q)));
    let vias = b.vias.values().filter_map(|v| v.net.as_ref());
    let mut out: BTreeMap<&str, String> = pads
        .chain(vias.map(|n| n.0.as_str()))
        .map(|n| (n, String::new()))
        .collect();
    let mut n = 0;
    for (net, short) in &mut out {
        let plain = net.len() <= 14 && net.bytes().all(|c| c.is_ascii_graphic());
        if plain && !net.starts_with("NNAME") && *net != "N/C" {
            *short = (*net).into();
        } else {
            n += 1;
            *short = format!("NNAME{n}");
        }
    }
    out
}
/// One test point, in the units of the file.
struct Point<'a> {
    code: &'a str,
    net: &'a str,
    part: &'a str,
    pin: &'a str,
    /// Hole diameter and whether it is plated.
    drill: Option<(Nm, bool)>,
    /// 0 for both sides, otherwise the copper layer counted from 1.
    access: usize,
    at: Pt,
    size: Pt,
    angle: i32,
    /// 1: the mask covers the top, 2: the bottom, 3: both.
    mask: u8,
    span: Option<(usize, usize)>,
}
impl Point<'_> {
    /// `unit` is the step of the coordinates in nanometres.
    fn write(&self, out: &mut String, unit: i64) {
        let n = |v: Nm| {
            let half = if v.0 < 0 { -unit / 2 } else { unit / 2 };
            v.0.saturating_add(half) / unit
        };
        let len = |v: Nm| n(v).clamp(0, 9999);
        let place = |v: Nm| {
            let v = n(v);
            format!("{}{:06}", if v < 0 { '-' } else { '+' }, v.unsigned_abs())
        };
        let pin = match self.pin {
            "" => String::from("     "),
            p => format!("-{p:<4}"),
        };
        let drill = match self.drill {
            Some((d, plated)) => format!("D{:04}{}", len(d), if plated { 'P' } else { 'U' }),
            None => "      ".into(),
        };
        let mut line = format!(
            "{}{:<14}   {:<6}{pin} {drill}A{:02}X{}Y{}X{:04}Y{:04}R{:03} S{}",
            self.code,
            self.net,
            self.part,
            self.access,
            place(self.at.x),
            place(Nm(0) - self.at.y),
            len(self.size.x),
            len(self.size.y),
            self.angle,
            self.mask
        );
        if let Some((a, b)) = self.span {
            let _ = write!(line, "L{:02}L{:02}", a + 1, b + 1);
        }
        let _ = writeln!(out, "{line:<80}");
    }
}
/// Bare-board test netlist with every pad, hole and via. It holds no copper, so stale fills do not matter.
pub fn ipc356(p: &Project) -> Result<String, String> {
    let art = art(p)?;
    let Art { b, copper, .. } = &art;
    let nets = aliases(b);
    let short = |n: Option<&str>| n.and_then(|n| nets.get(n)).map_or("N/C", String::as_str);
    let (mut refs, mut long, mut points) = (Names::default(), Vec::new(), Vec::new());
    let last = copper.len();
    let ids: Vec<(String, Vec<String>)> = b
        .footprints
        .values()
        .map(|f| {
            let graphic = |c: char| c.is_ascii_graphic();
            let name = refs.add(&f.designator, 6, graphic);
            if name != f.designator {
                long.push((name.clone(), f.designator.clone()));
            }
            let mut pins = Names::default();
            let mut pin = |q: &Pad| {
                let own = q.number.trim();
                let short = pins.add(if own.is_empty() { "NP" } else { own }, 4, graphic);
                if short != own && !own.is_empty() {
                    long.push((format!("{name}-{short}"), format!("{}-{own}", f.designator)));
                }
                short
            };
            let pins = f.footprint.pads.iter().map(&mut pin).collect();
            (name, pins)
        })
        .collect();
    for (f, (part, pins)) in b.footprints.values().zip(&ids) {
        for (pad, pin) in f.footprint.pads.iter().zip(pins) {
            let on = |l| opens(pad, f, l, copper);
            let has = |l: Option<&LayerId>| l.is_some_and(|l| on(*l));
            let (top, bottom) = (has(copper.first()), has(copper.last()));
            let mask = u8::from(!on(F_MASK)) + 2 * u8::from(!on(B_MASK));
            let size = pad_size(pad);
            let round = size.x == size.y
                && matches!(
                    pad.shape,
                    PadShape::Round | PadShape::Oval | PadShape::RoundRect { .. }
                )
                && crate::features::symbol(pad, false)
                    == Some(crate::features::Symbol::Round(size.x));
            let point = Point {
                code: "327",
                net: short(pad_net(f, pad)),
                part,
                pin,
                drill: None,
                access: 0,
                at: on_board(f, pad, Pt::default()),
                size: Pt {
                    y: if round { Nm(0) } else { size.y },
                    ..size
                },
                angle: if round {
                    0
                } else {
                    (pad_angle(f, pad).0 + 500) / 1000 % 360
                },
                mask,
                span: None,
            };
            match &pad.drill {
                Some(d) => points.push(Point {
                    // A hole without copper is no test point; it is listed for the fixture.
                    code: if top || bottom { "317" } else { "367" },
                    drill: Some((d.size.x.min(d.size.y), d.plated)),
                    ..point
                }),
                None => {
                    for (here, access) in [(top, 1), (bottom && last > 1, last)] {
                        if here {
                            points.push(Point { access, ..point });
                        }
                    }
                }
            }
        }
    }
    for v in b.vias.values() {
        let (from, to) = span(v, copper)?;
        let through = (from, to) == (0, last - 1);
        let open = b.via(v).open;
        points.push(Point {
            code: if through { "317" } else { "307" },
            net: short(v.net.as_ref().map(|n| n.0.as_str())),
            part: "VIA",
            pin: "",
            drill: Some((v.drill, true)),
            access: match (from, to) {
                _ if through => 0,
                (_, t) if from > 0 && t + 1 == last => last,
                (f, _) => f + 1,
            },
            at: v.at,
            size: Pt {
                x: v.size,
                y: Nm(0),
            },
            angle: 0,
            mask: u8::from(!open[0]) + 2 * u8::from(!open[1]),
            span: (!through).then_some((from, to)),
        });
    }
    // Micrometres, unless the board or a pad is too large for the columns.
    let fits = |q: &Point| {
        let far = q.at.x.0.unsigned_abs().max(q.at.y.0.unsigned_abs());
        far < 999_999_000 && q.size.x.max(q.size.y).0 < 9_999_000
    };
    let metric = points.iter().all(fits);
    let unit = if metric { 1000 } else { 2540 };
    let most = 999_999 * unit;
    if points
        .iter()
        .any(|q| q.at.x.0.abs() > most || q.at.y.0.abs() > most)
    {
        return Err("the board is too far from the origin for IPC-D-356A".into());
    }

    let text = |s: &str| s.replace(char::is_control, " ");
    let mut out = String::new();
    let revision = crate::sheet::info(p, "revision");
    let mut head = |s: String| {
        let _ = writeln!(out, "{s:<80}");
    };
    head(format!("P  JOB   {}", text(title(p))));
    head("P  CODE  00".into());
    head(format!("P  UNITS CUST {}", u8::from(metric)));
    head("P  DIM   N".into());
    if !revision.is_empty() {
        head(format!("P  REV   {}", text(revision)));
    }
    head("P  VER   IPC-D-356A".into());
    head("P  IMAGE PRIMARY".into());
    for (net, short) in nets.iter().filter(|n| n.1.starts_with("NNAME")) {
        head(format!("P  {short} {}", text(net)));
    }
    for (short, name) in long {
        head(format!("C  {short} is {}", text(&name)));
    }
    if points
        .iter()
        .any(|q| q.size.x.max(q.size.y).0 > 9999 * unit)
    {
        head("C  Pads wider than 25.3974 mm are given as 9999".into());
    }
    points.sort_by(|a, b| a.net.cmp(b.net));
    points.iter().for_each(|q| q.write(&mut out, unit));
    out.push_str("999\n");
    Ok(out)
}
