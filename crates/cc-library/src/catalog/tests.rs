use super::*;
use crate::{Cancel, Folders, Index, checks};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn every_part_is_whole() {
    let (mut names, mut wrong) = (BTreeSet::new(), Vec::new());
    for x in ITEMS.iter() {
        assert!(names.insert(x.name.to_lowercase()), "{} twice", x.name);
        assert!(
            !x.description.is_empty() && !x.packages.is_empty(),
            "{}",
            x.name
        );
        for p in &x.packages {
            let mut part = part(&of(&x.name)).unwrap();
            part.footprint = footprint(p);
            assert!(part.footprint.is_some(), "{}: no package {p}", x.name);
            let mut found = checks::check(&part);
            // The lugs that only hold a part have no number, and a BAT54 does not use its second lead.
            // Neither are the offset pins of a single amplifier.
            let idle: &[&str] = match x.name.as_str() {
                "BAT54" => &["2"],
                _ if x.kind.shape() == "opamp1" => &["1", "5", "8"],
                _ => &[""],
            };
            found.retain(|f| {
                let own = |n: &str| f.message.starts_with(&format!("Pad \"{n}\" has no pin"));
                !idle.iter().any(|n| own(n))
            });
            if !found.is_empty() {
                wrong.push(format!(
                    "{} in {p}: {:?}",
                    x.name,
                    found.iter().map(|f| &f.message).collect::<Vec<_>>()
                ));
            }
        }
        let part = part(&of(&x.name)).unwrap();
        assert_eq!(part.pins.len(), x.kind.count() as usize, "{}", x.name);
        let mut places = BTreeMap::new();
        for p in &part.pins {
            assert_eq!(
                (p.at.x.0 % crate::shape::GRID, p.at.y.0 % crate::shape::GRID),
                (0, 0)
            );
            let other = places.insert((p.unit, p.at), &p.name);
            // Only the pins of a power transistor lie on each other.
            assert!(
                other.is_none_or(|n| *n == p.name),
                "{}: {} on {other:?}",
                x.name,
                p.name
            );
        }
        let model = x.extra.contains('=') || x.kind.model("x", "").is_some();
        assert_eq!(part.spice.is_some(), model, "{}", x.name);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    println!("{} parts, {} footprints", ITEMS.len(), footprints().len());
}
#[test]
fn the_index_has_them_without_any_library() {
    let own = Index::own();
    for (query, want) in [
        ("lm358", "CircuitCraft:LM358"),
        ("npn sot-23", ""),
        ("esp32", "CircuitCraft:ESP32-WROOM-32E"),
        ("ams1117-3.3", "CircuitCraft:AMS1117-3.3"),
        ("terminal input", "CircuitCraft:Screw terminal 1x02"),
    ] {
        let hit = own.search(query, 10).first().map(|e| e.id.as_str());
        if !want.is_empty() {
            assert_eq!(hit, Some(want), "{query}");
        }
    }
    assert!(!own.has_installed());
    let id = "CircuitCraft:Resistor";
    assert_eq!(own.footprints_for(id).first(), Some(&"CircuitCraft:0603"));
    let part = own.part(id, Some("CircuitCraft:1206")).unwrap();
    assert_eq!(part.footprint.unwrap().name, "CircuitCraft:1206");
    assert!(own.part("CircuitCraft:no such part", None).is_err());
    assert!(own.footprint("CircuitCraft:../x").is_err());
}

/// The models are our own, so the simulator has to take every one and find a sensible voltage.
#[test]
fn the_simulator_takes_every_model() {
    let mut deck = String::from("models\nVcc vcc 0 5\nVee vee 0 -5\nVin in 0 1\n");
    let mut asks = Vec::new();
    for (i, x) in ITEMS.iter().enumerate() {
        let m = part(&of(&x.name)).unwrap().spice;
        let Some((m, card)) = m.and_then(|m| Some((m.clone(), m.card?))) else {
            continue;
        };
        let name = card.split_whitespace().nth(1).unwrap().to_string();
        deck += &format!("{card}\n");
        let p = x.kind.shape();
        let up = if p == "pnp" || p == "pmos" {
            "vee"
        } else {
            "vcc"
        };
        match m.element {
            'D' => {
                deck += &format!(
                    "R{i} vcc o{i} 1k\nD{i} o{i} 0 {name}\nDz{i} 0 z{i} {name}\nRz{i} z{i} 0 1meg\n"
                )
            }
            // Switched on fully.
            'Q' => {
                deck +=
                    &format!("R{i} {up} o{i} 1k\nRb{i} {up} b{i} 4.7k\nQ{i} o{i} b{i} 0 {name}\n")
            }
            'M' => deck += &format!("R{i} {up} o{i} 1k\nM{i} o{i} {up} 0 0 {name}\n"),
            // Every amplifier follows the input.
            'X' => {
                let amps = x.kind.followers();
                let nodes = m.nodes.iter().map(|n| amps(n, i));
                deck += &format!("X{i} {} {name}\n", nodes.collect::<Vec<_>>().join(" "));
            }
            _ => unreachable!(),
        }
        asks.push((x.name.as_str(), m.element, i));
    }
    let list: Vec<String> = asks.iter().map(|a| format!("v(o{})", a.2)).collect();
    deck += &format!(
        ".control\nop\n{}\n.endc\n.end\n",
        list.iter()
            .map(|v| format!("print {v}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let file = std::env::temp_dir().join(format!("cc-models-{}.cir", std::process::id()));
    std::fs::write(&file, &deck).unwrap();
    let out = std::process::Command::new("ngspice")
        .arg("-b")
        .arg(&file)
        .output();
    let _ = std::fs::remove_file(&file);
    let Ok(out) = out else {
        println!("skipped: no ngspice here");
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for (name, element, i) in asks {
        let key = format!("v(o{i}) = ");
        let v = text
            .lines()
            .find_map(|l| l.strip_prefix(&key)?.trim().parse::<f64>().ok());
        let v = v.unwrap_or_else(|| panic!("{name}: {}", String::from_utf8_lossy(&out.stderr)));
        let good = match element {
            'D' => (0.1..2.5).contains(&v),
            'X' => (v - 1.0).abs() < 0.01,
            _ => v.abs() < 0.25,
        };
        assert!(good, "{name}: {v} V");
    }
}

/// Without case, marks and the words that only some people write.
fn plain(name: &str) -> String {
    let name = name.to_uppercase();
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || "+-".contains(*c))
        .collect()
}
/// What KiCad calls the same circuit, where the names have nothing in common.
const ALSO: [(&str, &str); 22] = [
    ("78L05", "L78L05_TO92"),
    ("HT7333", "HT75xx-1-SOT89"),
    ("MCP1700-3302E/TO", "MCP1700x-330xxTO"),
    ("MCP1700-3302E/TT", "MCP1700x-330xxTT"),
    ("XC6206P332MR", "XC6206PxxxMR"),
    ("AMS1117-ADJ", "AMS1117"),
    ("TPS562201", "TPS562200"),
    ("74HC08", "74LS08"),
    ("74HC32", "74LS32"),
    ("74HC125", "74LS125"),
    ("74HC157", "74LS157"),
    ("CD4017", "4017"),
    ("TJA1050", "TJA1051T"),
    ("INA219AID", "INA219AxD"),
    ("DHT22", "DHT11"),
    ("AT24C256", "24LC256"),
    ("W25Q64JVS", "W25Q128JVS"),
    ("NRF24L01+ module", "NRF24L01_Breakout"),
    ("TMP36", "TMP36xT"),
    ("IRFZ44N", "IRF540N"),
    ("SI2301", "IRLML6402"),
    ("SI2302", "AO3400A"),
];
/// Our list was written by hand. An independent library is the best way to find a wrong pin or a wrong land.
/// `cargo test -p cc-library compare -- --ignored --nocapture`
#[test]
#[ignore = "needs KiCad's libraries; its report is for reading"]
fn compare_with_kicad() {
    let dir = std::env::temp_dir().join(format!("cc-compare-{}", std::process::id()));
    let index = Index::open(&Folders::detect(), &dir.join("x.json"), &Cancel::default()).unwrap();
    let theirs: Vec<&Entry> = index
        .entries
        .iter()
        .filter(|e| !e.id.starts_with(LIBRARY))
        .collect();
    assert!(!theirs.is_empty(), "no KiCad libraries here");
    let (mut same, mut missing) = (0, Vec::new());
    for x in ITEMS
        .iter()
        .filter(|x| !["Passives", "Connectors", "Mechanical"].contains(&x.group))
    {
        let want = plain(&x.name);
        let mut best: Option<(usize, String, Vec<String>)> = None;
        let close = |e: &&&Entry| {
            let name = plain(e.id.split_once(':').unwrap().1);
            let (a, b) = (name.trim_end_matches('X'), want.as_str());
            if let Some(also) = ALSO.iter().find(|n| n.0 == x.name) {
                return name == plain(also.1);
            }
            a.len() > 3 && (a.starts_with(b) || b.starts_with(a) && a.len() + 4 > b.len())
        };
        for e in theirs.iter().filter(close).take(40) {
            let Ok(other) = index.part(&e.id, None) else {
                continue;
            };
            let names: BTreeMap<&str, &str> = other
                .pins
                .iter()
                .map(|p| (p.number.as_str(), p.name.as_str()))
                .collect();
            let ours = part(&of(&x.name)).unwrap();
            let differ = ours.pins.iter().filter_map(|p| {
                let n = names.get(p.number.as_str()).copied().unwrap_or("(none)");
                let (a, b) = (plain(&p.name), plain(n));
                let same = a == b || a.contains(&b) && !b.is_empty() || b.contains(&a);
                (!same).then(|| format!("{}:{}/{n}", p.number, p.name))
            });
            let differ: Vec<String> = differ.collect();
            if best.as_ref().is_none_or(|b| differ.len() < b.0) {
                best = Some((differ.len(), e.id.clone(), differ));
            }
        }
        match best {
            None => missing.push(x.name.as_str()),
            Some((0, ..)) => same += 1,
            Some((_, id, differ)) => println!("PINS {} ({id}): {}", x.name, differ.join(" ")),
        }
    }
    println!("pins agree: {same}; not in KiCad: {missing:?}");
    lands(&index);
}
/// Number, place and size of the copper of a footprint around the middle of all of it.
fn copper(f: &Footprint) -> Vec<(String, [f64; 4])> {
    let pads = f
        .pads
        .iter()
        .filter(|p| !p.number.is_empty() && p.layers.contains(&F_CU));
    let pads: Vec<_> = pads
        .map(|p| (p.number.clone(), crate::shape::pad_box(p)))
        .collect();
    let all: Vec<Pt> = pads.iter().flat_map(|p| [p.1.0, p.1.1]).collect();
    let (a, b) = crate::shape::bounds(&all).unwrap();
    let mid = [(a.x + b.x).to_mm() / 2.0, (a.y + b.y).to_mm() / 2.0];
    pads.into_iter()
        .map(|(n, (a, b))| {
            let v = [a.x, a.y, b.x, b.y].map(|v| v.to_mm());
            (
                n,
                [v[0] - mid[0], v[1] - mid[1], v[2] - mid[0], v[3] - mid[1]],
            )
        })
        .collect()
}
fn lands(index: &Index) {
    for line in include_str!("kicad.txt").lines() {
        let (ours, theirs) = line.split_once(' ').unwrap();
        let Some(a) = footprint(ours) else {
            panic!("{ours}")
        };
        let b = match index.footprint(theirs) {
            Ok(b) => b,
            Err(e) => {
                println!("LAND {ours}: {e}");
                continue;
            }
        };
        let (a, b) = (copper(&a), copper(&b));
        let mut best: Option<(f64, String)> = None;
        for turn in 0..4 {
            let turned = |v: [f64; 4]| (0..turn).fold(v, |[x0, y0, x1, y1], _| [-y1, x0, -y0, x1]);
            let (mut worst, mut what) = (0.0_f64, String::new());
            for (n, pad) in &a {
                let pad = turned(*pad);
                let far = |q: &[f64; 4]| {
                    pad.iter()
                        .zip(q)
                        .map(|(a, b)| (a - b).abs())
                        .fold(0.0, f64::max)
                };
                let near = b.iter().filter(|q| q.0 == *n).map(|q| far(&q.1));
                let d = near.fold(99.0, f64::min);
                if d > worst {
                    (worst, what) = (d, n.clone());
                }
            }
            if a.len() != b.len() {
                what += &format!(", {} pads instead of {}", a.len(), b.len());
            }
            if best.as_ref().is_none_or(|x| worst < x.0) {
                best = Some((worst, what));
            }
        }
        let (worst, what) = best.unwrap();
        println!("LAND {worst:6.2} {ours} at pad {what}");
    }
}
