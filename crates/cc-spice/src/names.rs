//! ngspice has one name space for the models of all parts and silently keeps the first of two with the same name. Cards
//! that disagree about a name get their own names here.
use crate::models::{blocks, keyword};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The names at the top level of a card, and what is added to each to make it differ from other cards.
pub(crate) type Names = HashMap<String, String>;

#[derive(Default)]
pub(crate) struct Separated {
    /// For every card.
    pub names: BTreeMap<String, Names>,
    pub notes: Vec<String>,
    /// A `.param` or `.func` that two cards define differently: name and the parts.
    pub clashes: Vec<(String, String)>,
}

/// Lower case, without the number of a bin: "NX.1" and "NX.2" are used as "NX".
fn split_bin(name: &str) -> (&str, &str) {
    let bin = name.rfind('.').filter(|i| {
        let n = &name[i + 1..];
        *i > 0 && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    });
    name.split_at(bin.unwrap_or(name.len()))
}
fn key(name: &str) -> String {
    split_bin(name).0.to_ascii_lowercase()
}

/// `cards` are clean cards with the designators of the parts that use them.
pub(crate) fn separate(cards: &BTreeMap<String, Vec<String>>) -> Result<Separated, String> {
    let mut out = Separated::default();
    // Name -> card -> definition.
    let mut models: BTreeMap<String, BTreeMap<&str, String>> = BTreeMap::new();
    let mut params = models.clone();
    let mut taken: HashSet<String> = HashSet::new();
    for card in cards.keys() {
        taken.extend(card.split_whitespace().map(str::to_ascii_lowercase));
        for b in blocks(card)? {
            let kind = b.lines.first().map(|l| keyword(l)).unwrap_or_default();
            let map = match b.model {
                Some(_) => &mut models,
                None if kind != ".global" => &mut params,
                None => continue,
            };
            for name in b.names {
                let of = map.entry(key(&name)).or_default().entry(card).or_default();
                *of += &b.lines.join("\n");
                of.push('\n');
            }
        }
    }
    let differ = |of: &BTreeMap<&str, String>| {
        let mut all = of.values();
        let first = all.next();
        all.any(|t| Some(t) != first)
    };
    let users = |of: &BTreeMap<&str, String>| {
        let all = of.keys().filter_map(|c| cards.get(*c)).flatten();
        let mut all: Vec<&str> = all.map(String::as_str).collect();
        all.sort_unstable();
        all.truncate(10);
        all.join(", ")
    };
    let mut disagree: HashSet<&str> = HashSet::new();
    for (name, of) in models.iter().filter(|x| differ(x.1)) {
        disagree.extend(of.keys());
        out.notes.push(format!(
            "The models named {name} of {} differ; each part is simulated with its own",
            users(of)
        ));
    }
    let clashes = params.iter().filter(|x| differ(x.1));
    out.clashes = clashes.map(|(n, of)| (n.clone(), users(of))).collect();
    let mut own: BTreeMap<&str, Vec<(&String, bool)>> = BTreeMap::new();
    for (name, of) in &models {
        for card in of.keys() {
            // Also a name with the same text everywhere: it may use one that differs.
            let shared = of.len() > 1 && disagree.contains(card);
            own.entry(card).or_default().push((name, shared));
        }
    }
    for (card, designators) in cards {
        let own = own.remove(card.as_str()).unwrap_or_default();
        let part = designators.first().map_or("", String::as_str);
        let part: String = part.chars().filter(char::is_ascii_alphanumeric).collect();
        let mut suffix = format!("_{part}");
        let mut n = 1;
        let shared = || own.iter().filter(|x| x.1).map(|x| x.0);
        while shared().any(|k| taken.contains(&format!("{k}{suffix}").to_ascii_lowercase())) {
            n += 1;
            suffix = format!("_{part}_{n}");
        }
        taken.extend(shared().map(|k| format!("{k}{suffix}").to_ascii_lowercase()));
        let names = own.iter().map(|(k, shared)| {
            let suffix = if *shared { suffix.as_str() } else { "" };
            (k.to_string(), suffix.to_string())
        });
        out.names.insert(card.clone(), names.collect());
    }
    Ok(out)
}

/// The card, or the line of a part that uses it, with the new names.
pub(crate) fn rename(text: &str, names: &Names) -> String {
    if names.values().all(String::is_empty) {
        return text.into();
    }
    // What each subcircuit defines inside itself hides the names outside.
    let mut local: Vec<HashSet<String>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for line in text.lines() {
        let word = keyword(line);
        if word == ".model" || word == ".subckt" {
            let name = line.split_whitespace().nth(1).map(key);
            if let Some(l) = open.last().and_then(|i| local.get_mut(*i)) {
                l.extend(name);
            }
        }
        if word == ".subckt" {
            open.push(local.len());
            local.push(HashSet::new());
        } else if word == ".ends" {
            open.pop();
        }
    }
    let mut next = 0;
    open.clear();
    let mut out = Vec::new();
    for line in text.lines() {
        let word = keyword(line);
        if word == ".ends" {
            open.pop();
        }
        let hidden = |k: &String| {
            let mut sets = open.iter().filter_map(|i| local.get(*i));
            sets.any(|l| l.contains(k))
        };
        // Where a new name goes: the end of the old one, without its bin.
        let mut at: Vec<(usize, &str)> = Vec::new();
        let mut look = |start: usize, w: &str| {
            let k = key(w);
            let suffix = names.get(&k).filter(|_| !hidden(&k));
            at.extend(suffix.map(|s| (start + split_bin(w).0.len(), s.as_str())));
            suffix.is_some() || hidden(&k)
        };
        let words = words(line);
        match word.as_str() {
            ".model" | ".subckt" | ".ends" => {
                if let Some((i, w)) = words.get(1) {
                    look(*i, w);
                }
                if let Some((i, w)) = words.get(2).filter(|_| word == ".model")
                    && w.get(..4).is_some_and(|a| a.eq_ignore_ascii_case("ako:"))
                {
                    look(i + 4, &w[4..]);
                }
            }
            w if w.starts_with(|c| "xdqmjzswrcloy".contains(c)) => {
                // Nodes and values stand before the name, an area or parameters after it.
                let first = if w.starts_with('x') { 1 } else { 3 };
                let mut last = words.iter().skip(first).rev();
                last.any(|(i, w)| look(*i, w));
            }
            _ => {}
        }
        if word == ".subckt" {
            open.push(next);
            next += 1;
        }
        let mut line = line.to_string();
        for (i, suffix) in at.into_iter().rev() {
            line.insert_str(i, suffix);
        }
        out.push(line);
    }
    out.join("\n")
}

/// The words of a line and where they start, without {expressions} and both sides of a "=".
fn words(line: &str) -> Vec<(usize, &str)> {
    let mut out: Vec<(usize, &str)> = Vec::new();
    let mut close = None;
    let mut start = None;
    let mut assigned = false;
    for (i, c) in line.char_indices().chain([(line.len(), ' ')]) {
        let end = c.is_whitespace() || "=,{}'".contains(c);
        if !end {
            start = start.or(Some(i));
            continue;
        }
        if let Some(s) = start.take().filter(|_| close.is_none())
            && !std::mem::take(&mut assigned)
        {
            out.push((s, &line[s..i]));
        }
        match c {
            _ if close == Some(c) => (close, assigned) = (None, false),
            _ if close.is_some() => {}
            '{' => close = Some('}'),
            '\'' => close = Some('\''),
            '=' => {
                out.pop();
                assigned = true;
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_references_are_renamed() {
        let names: Names = [("d", "_U1"), ("n", "_U1"), ("sub", "_U1"), ("keep", "")]
            .map(|(k, s)| (k.to_string(), s.to_string()))
            .into();
        for (from, to) in [
            (".model D D(IS=1 N=2)", ".model D_U1 D(IS=1 N=2)"),
            (".model N.2 AKO:n.1 NMOS", ".model N_U1.2 AKO:n_U1.1 NMOS"),
            ("D1 d n D 2 temp = 5", "D1 d n D_U1 2 temp = 5"),
            ("D1 d n other", "D1 d n other"),
            ("Q1 d n 0 sub D off", "Q1 d n 0 sub D_U1 off"),
            (
                "M1 1 2 3 3 N l=1u n = {n * d} w={d}",
                "M1 1 2 3 3 N_U1 l=1u n = {n * d} w={d}",
            ),
            (
                "X1 sub n SUB PARAMS: d=1 n = sub",
                "X1 sub n SUB_U1 PARAMS: d=1 n = sub",
            ),
            ("X1 1 2 keep", "X1 1 2 keep"),
            ("R1 d n {d + n} D", "R1 d n {d + n} D_U1"),
            ("R1 d n D '2 * d'", "R1 d n D_U1 '2 * d'"),
            ("V1 d n 5", "V1 d n 5"),
            ("E1 d n VALUE={v(d)}", "E1 d n VALUE={v(d)}"),
            (
                ".subckt sub d n\nD1 d n D\nQ1 1 2 3 N\n.model D D\n.subckt x a\nD2 a 0 D\n.ends x\n.ends sub\nD3 1 2 D",
                ".subckt sub_U1 d n\nD1 d n D\nQ1 1 2 3 N_U1\n.model D D\n.subckt x a\nD2 a 0 D\n.ends x\n.ends sub_U1\nD3 1 2 D_U1",
            ),
        ] {
            assert_eq!(rename(from, &names), to);
        }
    }
}
