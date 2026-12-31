//! SPICE model files: lists `.model` and `.subckt` and cuts one out with everything it needs.
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub name: String,
    /// "SUBCKT", or the type of a `.model` in upper case, such as "NPN".
    pub kind: String,
    /// Pins in the order of the simulator; empty for types that are not a part.
    pub pins: Vec<String>,
}
impl Model {
    /// The letter that starts an element with this model.
    pub fn element(&self) -> Option<char> {
        Some(match self.kind.as_str() {
            "SUBCKT" => 'X',
            "D" => 'D',
            "NPN" | "PNP" => 'Q',
            "NMOS" | "PMOS" | "VDMOS" => 'M',
            "NJF" | "PJF" => 'J',
            "SW" => 'S',
            _ => return None,
        })
    }
}
fn model_pins(kind: &str) -> &'static [&'static str] {
    match kind {
        "D" => &["A", "K"],
        "NPN" | "PNP" => &["C", "B", "E"],
        "NMOS" | "PMOS" => &["D", "G", "S", "B"],
        "VDMOS" | "NJF" | "PJF" => &["D", "G", "S"],
        "SW" => &["+", "-", "C+", "C-"],
        _ => &[],
    }
}

/// A definition at the top level of a file: its lines and the names it gives.
struct Block {
    model: Option<Model>,
    names: Vec<String>,
    lines: Vec<String>,
}
/// Lines without comments, with continuations joined.
fn logical(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or_default();
        let line = line.split(" $").next().unwrap_or_default().trim();
        if line.is_empty() || line.starts_with(['*', '$']) {
            continue;
        }
        match (line.strip_prefix('+'), out.last_mut()) {
            (Some(more), Some(last)) => {
                last.push(' ');
                last.push_str(more.trim());
            }
            (Some(_), None) => {}
            (None, _) => out.push(line.into()),
        }
    }
    out
}
/// The first word in lower case.
fn keyword(line: &str) -> String {
    let word = line.split_whitespace().next().unwrap_or_default();
    word.to_ascii_lowercase()
}
/// "a=1 b = 2" gives a and b.
fn assigned(text: &str) -> Vec<String> {
    let parts: Vec<&str> = text.split('=').collect();
    let names = parts.iter().take(parts.len().saturating_sub(1));
    names
        .filter_map(|p| p.split([' ', '\t', ',']).rfind(|w| !w.is_empty()))
        .map(str::to_lowercase)
        .collect()
}
fn blocks(text: &str) -> Result<Vec<Block>, String> {
    let mut out = Vec::new();
    let mut lines = logical(text).into_iter();
    while let Some(line) = lines.next() {
        let rest = line.split_once(char::is_whitespace).map_or("", |x| x.1);
        let rest = rest.trim().to_string();
        let name = rest.split_whitespace().next().unwrap_or_default();
        let name = name.to_string();
        match keyword(&line).as_str() {
            ".subckt" if !name.is_empty() => {
                let words = rest.replace('=', " = ");
                let words: Vec<&str> = words.split_whitespace().skip(1).collect();
                let params = words.iter().position(|w| w.eq_ignore_ascii_case("params:"));
                let first = words.iter().position(|w| *w == "=");
                let end = params.or(first.map(|i| i.saturating_sub(1)));
                let pins = words.iter().take(end.unwrap_or(words.len()));
                let pins = pins.map(|w| w.to_string()).collect();
                let mut body = vec![line];
                let mut depth = 1;
                while depth > 0 {
                    let line = lines
                        .next()
                        .ok_or_else(|| format!("Subcircuit {name} has no .ends"))?;
                    match keyword(&line).as_str() {
                        ".subckt" => depth += 1,
                        ".ends" => depth -= 1,
                        _ => {}
                    }
                    body.push(line);
                }
                out.push(Block {
                    names: vec![name.to_lowercase()],
                    model: Some(Model {
                        name,
                        kind: "SUBCKT".into(),
                        pins,
                    }),
                    lines: body,
                });
            }
            ".model" if !name.is_empty() => {
                let kind = rest.get(name.len()..).unwrap_or_default().trim_start();
                let kind = kind.split(|c: char| c.is_whitespace() || c == '(').next();
                let kind = kind.unwrap_or_default().to_uppercase();
                let pins = model_pins(&kind).iter().map(|p| p.to_string());
                out.push(Block {
                    names: vec![name.to_lowercase()],
                    model: Some(Model {
                        pins: pins.collect(),
                        name,
                        kind,
                    }),
                    lines: vec![line],
                });
            }
            ".param" | ".params" => out.push(Block {
                model: None,
                names: assigned(&rest),
                lines: vec![line],
            }),
            ".func" => out.push(Block {
                model: None,
                names: vec![name.split('(').next().unwrap_or_default().to_lowercase()],
                lines: vec![line],
            }),
            // Anything else outside a definition is a circuit or a command, not a model.
            _ => {}
        }
    }
    Ok(out)
}
/// Every `.model` and `.subckt` at the top level of the text.
pub fn list(text: &str) -> Result<Vec<Model>, String> {
    Ok(blocks(text)?.into_iter().filter_map(|b| b.model).collect())
}
/// The model `name` as a card that works alone: what it refers to in the same text is copied into it.
pub fn card(text: &str, name: &str) -> Result<(Model, String), String> {
    let all = blocks(text)?;
    let is = |m: &Model| m.name.eq_ignore_ascii_case(name);
    let (start, model) = all
        .iter()
        .enumerate()
        .find_map(|(i, b)| Some((i, b.model.clone().filter(is)?)))
        .ok_or_else(|| format!("No model {name} in the text"))?;
    let mut used = BTreeSet::from([start]);
    let mut open = vec![start];
    while let Some(b) = open.pop().and_then(|i| all.get(i)) {
        let mut words: HashSet<String> = HashSet::new();
        for l in &b.lines {
            let parts = l.split(|c: char| c.is_whitespace() || "()={},'\"*/+-:".contains(c));
            words.extend(parts.chain(l.split_whitespace()).map(str::to_lowercase));
        }
        for (k, b) in all.iter().enumerate() {
            if b.names.iter().any(|n| words.contains(n)) && used.insert(k) {
                open.push(k);
            }
        }
    }
    used.remove(&start);
    let needed = used.iter().filter_map(|i| all.get(*i));
    let needed = needed.flat_map(|b| &b.lines);
    let own = all.get(start).map_or(&[][..], |b| &b.lines);
    // Inside the subcircuit they cannot clash with a model of the same name from another file.
    let lines = own.iter().take(1).chain(needed).chain(own.iter().skip(1));
    let lines: Vec<&str> = lines.map(String::as_str).collect();
    lines.iter().try_for_each(|l| allowed(l))?;
    Ok((model, lines.join("\n")))
}
/// A card describes a part. It must not give the simulator commands, pull in files or read them.
fn allowed(line: &str) -> Result<(), String> {
    let dense: String = line.split_whitespace().collect();
    let dense = dense.to_ascii_lowercase();
    let known = [".model", ".subckt", ".ends", ".param", ".params", ".func"];
    if (line.starts_with('.') && !known.contains(&keyword(line).as_str()))
        || line.chars().any(|c| c.is_control() && c != '\t')
        || dense.contains("file=")
        || dense.contains("d_process")
    {
        return Err(format!("The model has a line that is not allowed: {line}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const FILE: &str = "* library\n.include other.lib\n.param RX=5 unused = 7\n\
        .MODEL DX D(IS=1n\n+ RS=1) ; comment\n.model QN NPN BF=100\n.model big VDMOS (Rg=3)\n\
        .subckt amp in+ in- out\n+ vcc PARAMS: gain=10\nR1 in+ in- {RX}\nD1 out vcc DX\n* note\n\
        .subckt inner a b\nR1 a b 1\n.ends\n.ends amp\n.subckt two a b k=3\nX1 a b amp\n.ends\nV1 1 0 5\n";
    #[test]
    fn lists_names_kinds_and_pins() {
        let all = list(FILE).unwrap();
        let rows: Vec<_> = all
            .iter()
            .map(|m| format!("{} {} {}", m.name, m.kind, m.pins.join(",")))
            .collect();
        let want = [
            "DX D A,K",
            "QN NPN C,B,E",
            "big VDMOS D,G,S",
            "amp SUBCKT in+,in-,out,vcc",
            "two SUBCKT a,b",
        ];
        assert_eq!(rows, want);
        assert!(list(".subckt a 1 2\nR1 1 2 1").is_err());
    }
    #[test]
    fn a_card_brings_what_it_needs() {
        let (m, text) = card(FILE, "AMP").unwrap();
        assert_eq!(m.name, "amp");
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines[1], ".param RX=5 unused = 7");
        assert_eq!(lines[2], ".MODEL DX D(IS=1n RS=1)");
        assert_eq!(lines.last(), Some(&".ends amp"));
        assert!(!text.contains("QN") && !text.contains("note") && !text.contains("include"));
        // Indirect: two -> amp -> DX.
        assert!(card(FILE, "two").unwrap().1.contains("DX D"));
        assert_eq!(card(FILE, "qn").unwrap().1, ".model QN NPN BF=100");
        assert!(card(FILE, "nope").is_err());
    }
    #[test]
    fn commands_and_files_are_refused() {
        for bad in [
            ".control\nshell ls\n.endc",
            ".include /etc/passwd",
            ".LIB x.lib tt",
            ".system ls",
            "A1 [a] m\n.model m d_source(input_file=\"/etc/passwd\")",
            "A1 %v([a]) m\n.model m filesource (file = \"x\")",
            ".model m d_process (process\n+ _file=\"sh\")",
        ] {
            let text = format!(".subckt s a b\nR1 a b 1\n{bad}\n.ends");
            assert!(card(&text, "s").is_err(), "{bad}");
        }
    }
}
