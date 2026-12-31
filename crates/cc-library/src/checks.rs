//! What a part should have before it is saved.
use crate::shape::{B_COURTYARD, F_COURTYARD, bounds, pad_box, pad_ring, points};
use cc_geom::{dist, in_ring, place, segments_touch};
use cc_model::*;
use std::collections::BTreeSet;

pub fn finding(severity: Severity, code: &str, message: String) -> Finding {
    Finding {
        code: code.into(),
        severity,
        message,
        at: None,
        subjects: Vec::new(),
    }
}
/// What is wrong with the part, before it is saved.
pub fn check(part: &Part) -> Vec<Finding> {
    use Severity::{Error, Warning};
    let mut out = Vec::new();
    let mut add = |severity, code: &str, text: String| out.push(finding(severity, code, text));
    if part.name.trim().is_empty() {
        add(Error, "part.name", "The part has no name".into());
    }
    if part.prefix.trim().is_empty() {
        let text = "The designator prefix is empty; type one, for example R or U";
        add(Error, "part.prefix", text.into());
    }
    let (mut seen, mut twice) = (BTreeSet::new(), BTreeSet::new());
    for p in &part.pins {
        if p.number.trim().is_empty() {
            let text = format!("Pin \"{}\" has no number", p.name);
            add(Error, "pin.number", text);
        } else if !seen.insert(p.number.as_str()) && twice.insert(p.number.as_str()) {
            let text = format!("Pin number {} is used more than once", p.number);
            add(Error, "pin.number", text);
        }
    }
    if let Some(m) = &part.spice {
        // The ground symbol has no element: its only node is the fixed ground.
        if m.nodes != ["0"] && !m.element.is_ascii_alphabetic() {
            let text = format!("SPICE element \"{}\" is not a letter", m.element);
            add(Error, "spice.element", text);
        }
        if m.nodes.is_empty() {
            add(Error, "spice.nodes", "The SPICE model has no nodes".into());
        }
        for n in &m.nodes {
            // The netlist looks a node up by pin number, then by pin name.
            let want = n.strip_prefix('@').unwrap_or(n);
            if n != "0" && !part.pins.iter().any(|p| p.number == want || p.name == want) {
                add(
                    Error,
                    "spice.nodes",
                    format!("SPICE node \"{n}\" names no pin"),
                );
            }
        }
        let card = m.card.as_deref().unwrap_or_default().to_lowercase();
        if card.trim_start().starts_with(".subckt")
            && !card.lines().any(|l| l.trim_start().starts_with(".ends"))
        {
            let text = "The SPICE card starts a .subckt but no line starts with .ends; type each line in its own row";
            add(Error, "spice.card", text.into());
        }
    }
    let mut lone = BTreeSet::new();
    let copper = |p: &&Pad| p.layers.iter().any(|l| *l <= B_CU);
    for p in part.footprint.iter().flat_map(|f| &f.pads) {
        let empty = match &p.shape {
            PadShape::Polygon(v) => v.len() < 3,
            _ => p.size.x.0 <= 0 || p.size.y.0 <= 0,
        };
        if empty {
            add(
                Error,
                "pad.size",
                format!("Pad \"{}\" has no size", p.number),
            );
        }
        if copper(&p) && !seen.contains(p.number.as_str()) && lone.insert(p.number.as_str()) {
            let text = format!("Pad \"{}\" has no pin with that number", p.number);
            add(Warning, "pad.number", text);
        }
    }
    if let Some(f) = &part.footprint {
        footprint(part, f, &mut out);
    }
    out
}

/// The edge of the copper; round ends count as sixteen corners.
fn ring(p: &Pad) -> Vec<Pt> {
    if p.shape != PadShape::Round {
        return pad_ring(p);
    }
    let r = Pt::new(p.size.x.0.min(p.size.y.0) / 2, 0);
    let corner = |i| place(r, p.at, Angle(i * 22_500), false);
    (0..16).map(corner).collect()
}
fn overlap(a: &[Pt], b: &[Pt]) -> bool {
    let edges = |r: &[Pt]| -> Vec<(Pt, Pt)> {
        let next = r.iter().cycle().skip(1);
        r.iter().copied().zip(next.copied()).collect()
    };
    let (ea, eb) = (edges(a), edges(b));
    let crossing = |x: &(Pt, Pt)| eb.iter().any(|y| segments_touch(x.0, x.1, y.0, y.1));
    let inside = |p: &[Pt], r: &[Pt]| p.first().is_some_and(|p| in_ring(*p, r));
    ea.iter().any(crossing) || inside(a, b) || inside(b, a)
}
/// At most eight of them, then how many more.
fn few(all: &[&str]) -> String {
    let more = all.len().saturating_sub(8);
    let first = all[..all.len() - more].join(", ");
    if more == 0 {
        return first;
    }
    format!("{first} and {more} more")
}
fn footprint(part: &Part, f: &Footprint, out: &mut Vec<Finding>) {
    let mut add = |code: &str, text: String| out.push(finding(Severity::Warning, code, text));
    let sides = |p: &Pad| [F_CU, B_CU].map(|l| p.layers.contains(&l));
    let copper: Vec<&Pad> = f.pads.iter().filter(|p| sides(p) != [false; 2]).collect();
    let numbered: Vec<&Pad> = copper
        .iter()
        .filter(|p| !p.number.is_empty())
        .copied()
        .collect();
    let numbers: BTreeSet<&str> = numbered.iter().map(|p| p.number.as_str()).collect();
    // A pin that is not connected inside may have no pad.
    let lone: BTreeSet<&str> = part
        .pins
        .iter()
        .filter(|p| p.kind != PinKind::NoConnect && !p.number.trim().is_empty())
        .map(|p| p.number.as_str())
        .filter(|n| !numbers.contains(n))
        .collect();
    if !lone.is_empty() {
        let lone: Vec<&str> = lone.into_iter().collect();
        let mut text = format!("No pad for pin {}", few(&lone));
        // Often the missing number stands on another pad twice.
        let mut seen = BTreeSet::new();
        let all = numbered.iter().map(|p| p.number.as_str());
        let twice: BTreeSet<&str> = all.filter(|n| !seen.insert(*n)).collect();
        if !twice.is_empty() {
            let twice: Vec<&str> = twice.into_iter().collect();
            text += &format!("; several pads have the number {}", few(&twice));
        }
        add("pin.pad", text);
    }
    // By their left edge, so that only neighbours are compared.
    let mut rings: Vec<(&Pad, (Pt, Pt), Vec<Pt>)> =
        copper.iter().map(|p| (*p, pad_box(p), ring(p))).collect();
    rings.sort_by_key(|r| r.1.0.x);
    let mut touching = Vec::new();
    for (i, (p, a, ra)) in rings.iter().enumerate() {
        for (q, b, rb) in rings.iter().skip(i + 1).take_while(|r| r.1.0.x <= a.1.x) {
            let layers = sides(p).iter().zip(sides(q)).any(|(x, y)| *x && y);
            let near = a.0.y <= b.1.y && b.0.y <= a.1.y;
            if p.number != q.number && layers && near && overlap(ra, rb) {
                touching.push(format!("{} and {}", p.number, q.number));
            }
        }
    }
    if !touching.is_empty() {
        let all: Vec<&str> = touching.iter().map(String::as_str).collect();
        add("pad.overlap", format!("Pads overlap: {}", few(&all)));
    }
    let corners: Vec<Pt> = numbered.iter().flat_map(|p| pad_ring(p)).collect();
    let Some((lo, hi)) = bounds(&corners) else {
        return;
    };
    let centre = Pt::new((lo.x.0 + hi.x.0) / 2, (lo.y.0 + hi.y.0) / 2);
    let first = numbered
        .iter()
        .find(|p| matches!(p.number.as_str(), "1" | "A1"));
    if let Some(p) = first.filter(|_| numbers.len() > 3) {
        // Turned by 90 degrees either way it is still next to that corner; the opposite one is a mistake.
        let off = p.at - centre;
        if 8 * off.x.0 > (hi.x - lo.x).0 && 8 * off.y.0 > (hi.y - lo.y).0 {
            let text = "Pin 1 is at the bottom right; it belongs at the top left";
            add("pad.first", text.into());
        }
    }
    let yard = |d: &&Drawing| matches!(d.layer, F_COURTYARD | B_COURTYARD);
    let yard: Vec<Pt> = f
        .drawings
        .iter()
        .filter(yard)
        .flat_map(|d| points(&d.kind))
        .collect();
    let mut centres = vec![centre];
    match bounds(&yard) {
        Some((a, b)) => centres.push(Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2)),
        None => add(
            "footprint.courtyard",
            "The footprint has no courtyard".into(),
        ),
    }
    let origin = Pt::default();
    let on_first = numbered
        .iter()
        .take(1)
        .chain(first)
        .any(|p| dist(p.at, origin) < 1e4);
    // Tabs and exposed pads move the middle of the pads a little away from that of the body.
    let reach = ((hi.x - lo.x).max(hi.y - lo.y).0 as f64 / 10.0).max(1e5);
    if !on_first && centres.iter().all(|c| dist(*c, origin) > reach) {
        let text = "The origin is neither at the centre of the footprint nor on pin 1";
        add("footprint.origin", text.into());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wizard::{Family, Wizard};
    fn part(family: Family) -> Part {
        let mut p = Part {
            name: "X".into(),
            prefix: "U".into(),
            footprint: Some(Wizard::new(family).build().unwrap()),
            ..Default::default()
        };
        crate::shape::box_symbol(&mut p);
        p
    }
    #[test]
    fn the_wizard_makes_sound_parts() {
        for f in Family::ALL {
            assert_eq!(check(&part(f)), [], "{f:?}");
        }
    }
    #[test]
    fn each_mistake_of_a_footprint_is_reported() {
        let codes = |edit: fn(&mut Part, &mut Footprint)| {
            let mut p = part(Family::Soic);
            let mut f = p.footprint.take().unwrap();
            edit(&mut p, &mut f);
            p.footprint = Some(f);
            let all = check(&p).into_iter();
            all.map(|f| f.code).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(codes(|_, f| f.pads[7].number = "7".into()), "pin.pad");
        assert_eq!(codes(|p, _| p.pins.truncate(7)), "pad.number");
        assert_eq!(codes(|_, f| f.pads[1].at = f.pads[0].at), "pad.overlap");
        assert_eq!(
            codes(|_, f| f.pads.iter_mut().for_each(|p| p.at = Pt::default() - p.at)),
            "pad.first"
        );
        assert_eq!(codes(|_, f| f.drawings.clear()), "footprint.courtyard");
        let away = codes(|_, f| {
            f.drawings.retain(|d| d.layer != F_COURTYARD);
            f.pads
                .iter_mut()
                .for_each(|p| p.at = p.at + Pt::mm(9.0, 0.0));
            crate::shape::courtyard(f, Nm::mm(0.25));
        });
        assert_eq!(away, "footprint.origin");
    }
    /// How often the published footprints would be blamed; run with `--nocapture`.
    #[test]
    fn published_footprints_are_rarely_blamed() {
        let folders = crate::Folders::detect();
        let dir = crate::tests::folder("checks");
        let x = crate::Index::open(&folders, &dir.join("cache"), &Cancel::default()).unwrap();
        let mut found = std::collections::BTreeMap::<String, (usize, String)>::new();
        let all: Vec<&String> = x.footprints.iter().step_by(41).collect();
        for id in &all {
            let Ok(f) = x.footprint(id) else { continue };
            let mut out = Vec::new();
            footprint(&Part::default(), &f, &mut out);
            for f in out {
                let e = found.entry(f.code).or_default();
                e.0 += 1;
                e.1 = format!("{id}: {}", f.message);
            }
        }
        println!("{} footprints: {found:#?}", all.len());
        for code in ["pad.first", "pad.overlap", "footprint.origin"] {
            let n = found.get(code).map_or(0, |e| e.0);
            assert!(n * 10 <= all.len(), "{code}: {n} of {}", all.len());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
