//! Takes one model out of a SPICE file, so the part carries it and needs no file later.
use cc_model::{Part, SpiceModel};

/// Files larger than this are not model libraries.
pub const MAX_FILE: u64 = 16 << 20;

struct Block {
    name: String,
    /// "SUBCKT" or the type of a `.model`.
    kind: String,
    pins: Vec<String>,
    text: String,
}
/// Every top level `.model` and `.subckt`.
fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut depth = 0_u32;
    // The block that takes the next "+" line.
    let mut open = false;
    for line in text.lines().map(str::trim_end) {
        let lower = line.trim_start().to_lowercase();
        let mut words = line.split_whitespace();
        let word = words.next().unwrap_or_default().to_lowercase();
        if depth > 0 {
            if let Some(b) = out.last_mut() {
                b.text += "\n";
                b.text += line.trim_start();
                if open && lower.starts_with('+') {
                    b.pins.extend(pins(lower.trim_start_matches('+')));
                }
            }
            open &= lower.starts_with('+');
            match word.as_str() {
                ".subckt" => depth += 1,
                ".ends" => depth -= 1,
                _ => {}
            }
            continue;
        }
        if lower.starts_with('+') {
            if let Some(b) = out.last_mut().filter(|_| open) {
                b.text += "\n";
                b.text += line.trim_start();
            }
            continue;
        }
        open = matches!(word.as_str(), ".model" | ".subckt");
        let Some(name) = words.next().filter(|_| open) else {
            open = false;
            continue;
        };
        let rest: Vec<&str> = words.collect();
        let subckt = word == ".subckt";
        depth = u32::from(subckt);
        let kind = rest
            .first()
            .map_or("", |k| k.split('(').next().unwrap_or(k));
        out.push(Block {
            name: name.into(),
            kind: if subckt {
                "SUBCKT".into()
            } else {
                kind.to_uppercase()
            },
            pins: if subckt {
                pins(&rest.join(" "))
            } else {
                Vec::new()
            },
            text: line.trim_start().into(),
        });
    }
    out
}
/// The nodes of a `.subckt` line, up to its parameters.
fn pins(rest: &str) -> Vec<String> {
    rest.split_whitespace()
        .take_while(|w| !w.contains('=') && !w.eq_ignore_ascii_case("params:"))
        .map(Into::into)
        .collect()
}
/// The model `name` for the part, with the definitions it uses. Nodes go to the pins with the same name, or else
/// to the pins in order.
pub fn model(text: &str, name: &str, part: &Part) -> Result<SpiceModel, String> {
    let all = blocks(text);
    let find = |n: &str| all.iter().position(|b| b.name.eq_ignore_ascii_case(n));
    let first = find(name).ok_or_else(|| format!("The file has no model {name}."))?;
    let block = &all[first];
    let element = match block.kind.as_str() {
        "SUBCKT" => 'X',
        "NPN" | "PNP" => 'Q',
        "D" => 'D',
        "NMOS" | "PMOS" | "VDMOS" => 'M',
        "NJF" | "PJF" => 'J',
        "R" | "RES" => 'R',
        "C" | "CAP" => 'C',
        "L" | "IND" => 'L',
        "SW" => 'S',
        k => return Err(format!("{name} is of type {k}, which is not supported.")),
    };
    if block.kind == "SUBCKT" && !block.text.to_lowercase().contains("\n.ends") {
        return Err(format!(
            "{name} has no .ends line, the file is not complete."
        ));
    }
    let mut used = vec![first];
    let mut i = 0;
    while let Some(&at) = used.get(i) {
        for word in all[at]
            .text
            .split(|c: char| c.is_whitespace() || "()=,".contains(c))
        {
            if let Some(k) = find(word).filter(|k| !used.contains(k)) {
                used.push(k);
            }
        }
        i += 1;
    }
    let text: Vec<&str> = used.iter().map(|i| all[*i].text.as_str()).collect();
    let numbers = || part.pins.iter().map(|p| p.number.clone());
    let nodes: Vec<String> = if block.pins.is_empty() {
        match &part.spice {
            Some(m) if m.element == element => m.nodes.clone(),
            _ => numbers().collect(),
        }
    } else {
        let named = block.pins.iter().map(|n| {
            let mut pins = part.pins.iter();
            pins.find(|p| p.name.eq_ignore_ascii_case(n))
                .map(|p| p.number.clone())
        });
        let named: Option<Vec<_>> = named.collect();
        named.unwrap_or_else(|| numbers().take(block.pins.len()).collect())
    };
    if nodes.len() < block.pins.len() {
        return Err(format!(
            "{name} has {}, but the part has only {}.",
            cc_look::text::count(block.pins.len(), "pin"),
            nodes.len()
        ));
    }
    Ok(SpiceModel {
        element,
        nodes,
        card: Some(text.join("\n")),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    const FILE: &str = "* demo\n.model DX D(IS=1n\n+ N=1.2)\n.MODEL Q1 NPN (BF=100)\n.subckt AMP out in+ in-\n+ vcc params: g=1\nD1 out vcc DX\nR1 in+ in- 1k\n.model own D\n.ends AMP\n.subckt CUT a b\n";
    fn part(names: &[&str]) -> Part {
        let mut p = Part::default();
        for (i, n) in names.iter().enumerate() {
            super::super::draft::add_pin(&mut p, 0);
            p.pins[i].name = (*n).into();
        }
        p
    }
    #[test]
    fn subcircuit_brings_the_models_it_uses() {
        let m = model(FILE, "amp", &part(&["IN+", "IN-", "OUT", "VCC"])).unwrap();
        assert_eq!((m.element, m.nodes.join(" ")), ('X', "3 1 2 4".into()));
        let card = m.card.unwrap();
        assert!(
            card.starts_with(".subckt AMP") && card.contains(".ends AMP"),
            "{card}"
        );
        assert!(card.ends_with(".model DX D(IS=1n\n+ N=1.2)"), "{card}");
        assert!(!card.contains("Q1"));
        let m = model(FILE, "AMP", &part(&["a", "b", "c", "d"])).unwrap();
        assert_eq!(m.nodes, ["1", "2", "3", "4"]);
    }
    #[test]
    fn mistakes_are_explained() {
        let p = part(&["a", "b"]);
        assert!(model(FILE, "AMP", &p).unwrap_err().contains("4 pins"));
        assert!(model(FILE, "nope", &p).unwrap_err().contains("no model"));
        assert!(model(FILE, "CUT", &p).unwrap_err().contains(".ends"));
        let m = model(FILE, "Q1", &part(&["c", "b", "e"])).unwrap();
        assert_eq!((m.element, m.nodes.len()), ('Q', 3));
    }
}
