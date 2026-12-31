//! Why the solver gave up: the parts and nets it names, and what to try.
use crate::VECTOR;
use std::collections::BTreeMap;

/// What the user calls the nodes and devices of a deck, by their names in it.
struct Known {
    nodes: BTreeMap<String, String>,
    parts: BTreeMap<String, String>,
}
impl Known {
    fn new(deck: &str) -> Self {
        let mut nodes = BTreeMap::new();
        let mut parts = BTreeMap::new();
        for rest in deck.lines().filter_map(|l| l.strip_prefix(VECTOR)) {
            let mut w = rest.splitn(3, ' ');
            let (Some(vector), _, shown) = (w.next(), w.next(), w.next()) else {
                continue;
            };
            let inner = |s: &str| Some(s.get(2..)?.strip_suffix(')')?.to_string());
            let (Some(name), Some(shown)) = (inner(vector), shown.and_then(inner)) else {
                continue;
            };
            if vector.starts_with("v(") {
                nodes.insert(name.to_lowercase(), format!("net {shown}"));
            } else if let Some((device, pin)) = name
                .strip_prefix("vpin.")
                .and_then(|n| n.rsplit_once('.').map(|x| x.0))
                .zip(shown.rsplit_once('.'))
                .map(|(a, b)| (a.to_lowercase(), b))
            {
                let at = name.replacen("vpin.", "pin.", 1);
                nodes.insert(at, format!("{} (pin {})", pin.0, pin.1));
                parts.insert(device, pin.0.to_string());
            }
        }
        Known { nodes, parts }
    }
    /// "d1", "d.xu1.d3" (a device in the subcircuit of XU1) or "x1.mid" (a node in it).
    fn part(&self, name: &str) -> Option<String> {
        let mut path = name.split('.');
        path.find_map(|p| self.parts.get(p)).cloned()
    }
    fn node(&self, name: &str) -> String {
        let n = name.trim_matches(['"', '\'', ',', '.']).to_lowercase();
        if let Some(device) = n.strip_suffix("#branch") {
            let device = device.strip_prefix("vpin.").unwrap_or(device);
            return self.part(device).unwrap_or_else(|| device.to_uppercase());
        }
        let inside = || {
            let part = self.part(&n).filter(|_| n.contains('.'))?;
            Some(format!("inside {part}"))
        };
        self.nodes
            .get(&n)
            .cloned()
            .or_else(inside)
            .unwrap_or(format!("net {n}"))
    }
}

/// One line for the user, or `None` when the log does not say that the solver failed.
pub(crate) fn explain(log: &str, deck: &str) -> Option<String> {
    let known = Known::new(deck);
    let mut at: Vec<String> = Vec::new();
    let mut add = |name: String| {
        if at.len() < 4 && !at.contains(&name) {
            at.push(name);
        }
    };
    let lower = log.to_lowercase();
    let word = |s: &str| s.split_whitespace().next().unwrap_or_default().to_string();
    let (mut branch, mut singular) = (false, false);
    for l in lower.lines() {
        if let Some((_, n)) = l.split_once("check node ") {
            singular = true;
            branch |= n.contains("#branch");
            add(known.node(&word(n)));
        } else if let Some((_, n)) = l.split_once("trouble with node ") {
            add(known.node(&word(n)));
        } else if let Some((_, n)) = l
            .split_once("trouble with ")
            .and_then(|l| l.1.split_once("-instance "))
        {
            let n = word(n);
            add(known.part(&n).unwrap_or_else(|| n.to_uppercase()));
        }
    }
    // The nodes that still moved in the last two tries.
    let table = lower
        .lines()
        .skip_while(|l| !l.starts_with("last node volt"));
    for l in table.filter(|l| l.ends_with(" *") || l.contains(" nan")) {
        add(known.node(&word(l)));
    }
    let step = lower.contains("timestep too small");
    let op = lower.contains("dc solution failed") || lower.contains("operating point could not");
    if !step && !op && !singular {
        return None;
    }
    let place = if at.is_empty() {
        "The solver found no solution.".into()
    } else {
        format!("The solver found no solution at {}.", at.join(", "))
    };
    let advice = match () {
        _ if branch => {
            "Voltage sources or inductors form a loop there: put a small resistor into it, or remove one of them."
        }
        _ if singular => {
            "Something there has no DC path to ground: add a large resistor (1G) from it to ground."
        }
        _ if op => {
            "Check the values, polarity and models of these parts. Then try gmin 1e-10 or reltol 0.01 under Advanced."
        }
        _ => {
            "Give pulse sources a rise time above zero. Then try a smaller step, or the gear method and reltol 0.01 \
             under Advanced."
        }
    };
    Some(format!("{place} {advice}"))
}
