//! Which current flows through each piece of wire, for playback.
use cc_model::{PinRef, Project, Pt, SheetId, Symbol};
use std::collections::BTreeMap;

/// A straight piece of wire. The current from `a` to `b` is the sum of `sign` times the named results.
/// `None`: the schematic does not decide it (a loop of wires, or more than one way out).
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub a: Pt,
    pub b: Pt,
    /// Result name of the net's voltage.
    pub net: String,
    pub current: Option<Vec<(String, f64)>>,
}
/// A pin that a click can probe.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub at: Pt,
    /// Result name of the current into it.
    pub current: String,
    pub net: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flow {
    pub pieces: Vec<Piece>,
    pub pins: Vec<Pin>,
}

#[derive(Default)]
struct Node {
    /// Results that leave the net here: currents into pins.
    out: Vec<String>,
    /// Current may also leave through something without a result: a power port, a child sheet, a label.
    open: bool,
    pin: bool,
    next: Vec<(usize, usize)>,
}
/// The nets come from `cc_net`; this only follows the wires of one net to split its current.
pub fn flow(p: &Project, id: SheetId) -> Flow {
    let p = &*p.expanded();
    let mut out = Flow::default();
    let Some(sheet) = p.sheets.get(&id) else {
        return out;
    };
    let place = |s: &Symbol, r: &PinRef| {
        let part = p.shown_part(s)?;
        let at = part.pins.iter().find(|n| n.number == r.pin)?.at;
        Some((cc_geom::place(at, s.at, s.rot, s.mirror), part))
    };
    for net in cc_net::extract(p).0 {
        let name = format!("v({})", net.name.0.to_lowercase());
        let mut nodes: BTreeMap<Pt, Node> = BTreeMap::new();
        for (_, r) in net.pins.iter().filter(|q| q.0 == id) {
            let Some((s, (at, part))) = sheet
                .symbols
                .get(&r.symbol)
                .and_then(|s| Some((s, place(s, r)?)))
            else {
                continue;
            };
            let node = nodes.entry(at).or_default();
            node.pin = true;
            let ground = part.spice.as_ref().is_some_and(|m| m.nodes == ["0"]);
            if ground || part.prefix == "#PWR" {
                node.open = true;
            } else if part.spice.is_some() {
                let current = format!("i({}.{})", s.designator, r.pin).to_lowercase();
                node.out.push(current.clone());
                out.pins.push(Pin {
                    at,
                    current,
                    net: name.clone(),
                });
            }
        }
        for (_, at) in sheet.children.iter().flat_map(|c| &c.ports) {
            nodes.entry(*at).or_default().open = true;
        }
        for q in &sheet.junctions {
            nodes.entry(*q).or_default();
        }
        let wires = net.wires.iter().filter(|w| w.0 == id);
        let paths: Vec<_> = wires.filter_map(|w| sheet.wires.get(&w.1)).collect();
        for q in paths.iter().flat_map(|w| &w.path) {
            nodes.entry(*q).or_default();
        }
        // shortcut: every piece looks at every point of its net, needs an index for nets with thousands of wires
        let points: Vec<Pt> = nodes.keys().copied().collect();
        let mut nodes: Vec<Node> = nodes.into_values().collect();
        let mut edges: Vec<(usize, usize)> = Vec::new();
        for s in paths.iter().flat_map(|w| w.path.windows(2)) {
            let on = |q: &Pt| *q == s[0] || *q == s[1] || cc_geom::strictly_inside(*q, s[0], s[1]);
            let mut hit: Vec<usize> = (0..points.len()).filter(|i| on(&points[*i])).collect();
            hit.sort_by(|a, b| {
                let d = |i: &usize| cc_geom::dist(s[0], points[*i]);
                d(a).total_cmp(&d(b))
            });
            edges.extend(hit.windows(2).map(|w| (w[0], w[1])));
        }
        edges.sort_unstable_by_key(|e| (e.0.min(e.1), e.0.max(e.1)));
        edges.dedup_by_key(|e| (e.0.min(e.1), e.0.max(e.1)));
        for (k, (a, b)) in edges.iter().enumerate() {
            nodes[*a].next.push((*b, k));
            nodes[*b].next.push((*a, k));
        }
        // A wire that just ends may go on under its label somewhere else.
        for n in &mut nodes {
            n.open |= n.next.len() == 1 && !n.pin;
        }
        for (k, current) in split(&nodes, edges.len()).into_iter().enumerate() {
            let (a, b) = edges[k];
            let current = current.map(|(from, terms)| {
                let sign = if from == a { 1.0 } else { -1.0 };
                terms.into_iter().map(|(n, s)| (n, s * sign)).collect()
            });
            out.pieces.push(Piece {
                a: points[a],
                b: points[b],
                net: name.clone(),
                current,
            });
        }
    }
    out
}

/// For each edge the node it starts from and the current away from it.
type Split = Vec<Option<(usize, Vec<(String, f64)>)>>;
fn split(nodes: &[Node], edges: usize) -> Split {
    let mut out: Split = vec![None; edges];
    let mut seen = vec![false; nodes.len()];
    for root in 0..nodes.len() {
        if seen[root] {
            continue;
        }
        // Depth first: a node, its parent and the edge between them, parents before children.
        let mut order: Vec<(usize, Option<(usize, usize)>)> = Vec::new();
        let mut up: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        let mut stack = vec![(root, None)];
        let mut loops = Vec::new();
        while let Some((n, parent)) = stack.pop() {
            if seen[n] {
                loops.extend(parent.map(|(p, _)| (p, n)));
                continue;
            }
            seen[n] = true;
            order.push((n, parent));
            up.extend(parent.map(|p| (n, p)));
            let from = parent.map(|p| p.1);
            let next = nodes[n].next.iter().filter(|e| Some(e.1) != from);
            stack.extend(next.map(|&(m, e)| (m, Some((n, e)))));
        }
        let mut ring = vec![false; edges];
        for (a, b) in loops {
            let path = |mut n: usize| {
                let mut v = Vec::new();
                while let Some(&(m, e)) = up.get(&n) {
                    v.push(e);
                    n = m;
                }
                v
            };
            let (a, b) = (path(a), path(b));
            a.iter()
                .filter(|e| !b.contains(e))
                .for_each(|e| ring[*e] = true);
            b.iter()
                .filter(|e| !a.contains(e))
                .for_each(|e| ring[*e] = true);
        }
        // What leaves the net below each node: the results and the number of open ends.
        let mut below: BTreeMap<usize, (Vec<String>, usize)> = BTreeMap::new();
        for (n, parent) in order.iter().rev() {
            let own = below.entry(*n).or_default();
            own.0.extend(nodes[*n].out.iter().cloned());
            own.1 += usize::from(nodes[*n].open);
            let own = own.clone();
            if let Some((p, _)) = parent {
                let sum = below.entry(*p).or_default();
                sum.0.extend(own.0);
                sum.1 += own.1;
            }
        }
        let Some(all) = below.get(&root).cloned() else {
            continue;
        };
        for (n, parent) in &order {
            let (Some((p, e)), Some(own)) = (parent, below.get(n)) else {
                continue;
            };
            if ring[*e] {
                continue;
            }
            // The flow into this side is what leaves it, or what the other side does not take.
            let terms = if own.1 == 0 {
                own.0.iter().map(|t| (t.clone(), 1.0)).collect()
            } else if own.1 == all.1 {
                let rest = all.0.iter().filter(|t| !own.0.contains(t));
                rest.map(|t| (t.clone(), -1.0)).collect()
            } else {
                continue;
            };
            out[*e] = Some((*p, terms));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_model::samples;
    const G: i64 = 1_270_000;
    fn between(f: &Flow, a: (i64, i64), b: (i64, i64)) -> Vec<(String, f64)> {
        let (a, b) = (Pt::new(a.0 * G, a.1 * G), Pt::new(b.0 * G, b.1 * G));
        for p in &f.pieces {
            let sign = match (p.a, p.b) {
                q if q == (a, b) => 1.0,
                q if q == (b, a) => -1.0,
                _ => continue,
            };
            let mut v = p.current.clone().expect("undecided");
            v.iter_mut().for_each(|t| t.1 *= sign);
            v.sort_by(|a, b| a.0.cmp(&b.0));
            return v;
        }
        panic!("no piece {a:?} {b:?}");
    }
    fn is(got: Vec<(String, f64)>, want: &[(&str, f64)]) {
        let want: Vec<_> = want.iter().map(|t| (t.0.to_string(), t.1)).collect();
        assert_eq!(got, want);
    }
    #[test]
    fn currents_split_at_a_junction() {
        let p = samples::divider();
        let f = flow(&p, p.root);
        // The source pushes current up and through R1: into R1.1.
        is(between(&f, (0, -4), (2, -4)), &[("i(r1.1)", 1.0)]);
        // Behind R1 both branches, then only R2 after the junction.
        is(
            between(&f, (6, -4), (10, -4)),
            &[("i(d1.2)", 1.0), ("i(r2.1)", 1.0)],
        );
        is(between(&f, (10, -4), (14, -4)), &[("i(r2.1)", 1.0)]);
        // The return wire has the ground symbol in its middle, so it takes what is left over.
        is(between(&f, (14, 4), (10, 4)), &[("i(r2.2)", -1.0)]);
        is(
            between(&f, (10, 4), (0, 4)),
            &[("i(d1.1)", -1.0), ("i(r2.2)", -1.0)],
        );
        assert_eq!(f.pins.len(), 8);
        assert!(
            f.pins
                .iter()
                .any(|p| p.current == "i(r1.2)" && p.net == "v(out)")
        );
    }
    #[test]
    fn a_loop_of_wires_is_not_decided() {
        let mut p = samples::divider();
        let sheet = p.sheets.get_mut(&p.root).unwrap();
        // A second wire beside the one from R1 to the junction.
        let path = [(6, -4), (6, -6), (10, -6), (10, -4)].map(|(x, y)| Pt::new(x * G, y * G));
        let wire = cc_model::Wire {
            path: path.to_vec(),
            from: None,
            to: None,
            net_name: None,
        };
        sheet.wires.insert(cc_model::WireId(99), wire);
        let f = flow(&p, p.root);
        let open: Vec<_> = f.pieces.iter().filter(|p| p.current.is_none()).collect();
        assert_eq!(open.len(), 4);
        assert!(open.iter().all(|p| p.net == "v(out)"));
        is(between(&f, (10, -4), (14, -4)), &[("i(r2.1)", 1.0)]);
    }
}
