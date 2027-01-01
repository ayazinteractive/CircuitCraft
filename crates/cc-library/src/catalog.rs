//! The parts that come with the program: common parts that are there without any installed library. `parts.txt` says what
//! they are and `packages.txt` how the less regular packages look; the symbols and footprints are drawn here.
mod draw;
mod packages;
#[cfg(test)]
mod tests;
use crate::Entry;
use cc_model::*;
use draw::{Kind, symbol};
pub use packages::footprint;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// The name of this library, in "CircuitCraft:LM358".
pub const LIBRARY: &str = "CircuitCraft";

/// One line of the list.
#[derive(Debug)]
struct Item {
    name: String,
    group: &'static str,
    kind: Kind,
    /// Names of packages, the usual one first.
    packages: Vec<String>,
    description: &'static str,
    /// A value to start from, or what the simulation model is made of.
    extra: &'static str,
}
static ITEMS: LazyLock<Vec<Item>> = LazyLock::new(read);

fn read() -> Vec<Item> {
    let mut out = Vec::new();
    let mut group = "";
    for line in include_str!("catalog/parts.txt").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            group = name.trim_end_matches(']');
            continue;
        }
        let mut cells = line.split(" ; ").map(|c| c.trim_end_matches(" ;").trim());
        let mut next = || cells.next().unwrap_or_default();
        let (names, kind, packages, description, extra) = (next(), next(), next(), next(), next());
        // A slash also belongs to the name of some parts: only whole names share a line.
        let several = names.split('/').all(|n| n.len() > 3);
        let names: Vec<&str> = match several {
            true => names.split('/').collect(),
            false => vec![names],
        };
        out.extend(names.into_iter().map(|name| Item {
            name: name.into(),
            group,
            kind: Kind::read(kind),
            packages: packages.split_whitespace().map(String::from).collect(),
            description,
            extra,
        }));
    }
    for rows in 1..=2_u32 {
        for n in (1..=20).chain((rows == 1).then_some(40)) {
            let size = format!("{rows}x{n:02}");
            let strip = |what: &str, note| Item {
                name: format!("{what} {size}"),
                group: "Connectors",
                kind: Kind::strip(rows, n),
                packages: vec![format!("Header_{size}")],
                description: note,
                extra: "",
            };
            out.push(strip(
                "Pin header",
                "Pins in a row, 2.54 mm apart, for jumper wires and modules",
            ));
            out.push(strip(
                "Pin socket",
                "Sockets in a row, 2.54 mm apart, that take a pin header",
            ));
        }
    }
    for (what, package, most, note) in [
        (
            "Screw terminal",
            "ScrewTerminal_P5.08",
            12,
            "Terminal block for wires, input or output, 5.08 mm",
        ),
        (
            "Screw terminal 3.5 mm",
            "ScrewTerminal_P3.50",
            12,
            "Terminal block for wires, input or output, 3.5 mm",
        ),
        (
            "JST XH",
            "JST_XH",
            8,
            "Connector for a cable, 2.5 mm, as on batteries and motors",
        ),
        (
            "JST PH",
            "JST_PH",
            8,
            "Small connector for a cable, 2 mm, as on lithium batteries",
        ),
    ] {
        out.extend((2..=most).map(|n| Item {
            name: format!("{what} 1x{n:02}"),
            group: "Connectors",
            kind: Kind::strip(1, n),
            packages: vec![format!("{package}_1x{n:02}")],
            description: note,
            extra: "",
        }));
    }
    out
}
fn item(id: &str) -> Option<&'static Item> {
    let name = id.strip_prefix(LIBRARY)?.strip_prefix(':')?;
    ITEMS.iter().find(|x| x.name == name)
}
fn of(name: &str) -> String {
    format!("{LIBRARY}:{name}")
}
/// All parts, as the search shows them.
pub(crate) fn entries() -> Vec<Entry> {
    let entry = |x: &Item| Entry {
        id: of(&x.name),
        description: x.description.into(),
        keywords: words(x).into(),
        prefix: prefix(x).into(),
        footprint: x.packages.first().map_or(String::new(), |p| of(p)),
        filters: x.packages.clone(),
        pins: x.kind.count(),
        group: x.group.into(),
        ..Default::default()
    };
    ITEMS.iter().map(entry).collect()
}
/// The letter of the designator.
fn prefix(x: &Item) -> &'static str {
    let box_of = |p| {
        if x.kind.prefix() == "U" {
            p
        } else {
            x.kind.prefix()
        }
    };
    match x.group {
        "Connectors" => box_of("J"),
        "Diodes" => box_of("D"),
        "Transistors" => box_of("Q"),
        "Switches and relays" => match &x.name[..4] {
            "Rela" => "K",
            "Buzz" => "BZ",
            "Batt" => "BT",
            _ => "SW",
        },
        _ if x.name == "Servo" => "J",
        _ => x.kind.prefix(),
    }
}
/// What people also call these parts.
fn words(x: &Item) -> &'static str {
    match x.group {
        "Amplifiers" if x.description.contains("perational") => "opamp op-amp amplifier",
        "Regulators" => "voltage power supply buck boost converter ldo",
        "Microcontrollers" => "mcu processor",
        "Connectors" => "io plug jack",
        "Passives" => match x.name.as_str() {
            "Capacitor, polarized" => "elco electrolytic polarised",
            "Inductor" => "coil choke",
            "Crystal" | "Crystal 4 pins" => "quartz xtal oscillator",
            _ => "",
        },
        "Switches and relays" => "button switch tactile input",
        "Interfaces" => "converter usb uart serial i2c spi can",
        _ => "",
    }
}
/// The footprints a part comes in.
pub(crate) fn packages(id: &str) -> Option<Vec<String>> {
    Some(item(id)?.packages.iter().map(|p| of(p)).collect())
}
/// Every footprint of the list.
pub(crate) fn footprints() -> Vec<String> {
    let all = ITEMS.iter().flat_map(|x| &x.packages);
    let all: std::collections::BTreeSet<&String> = all.collect();
    all.into_iter().map(|p| of(p)).collect()
}
/// The whole part with its usual footprint.
pub(crate) fn part(id: &str) -> Option<Part> {
    let x = item(id)?;
    let mut part = symbol(&x.kind);
    part.name.clone_from(&x.name);
    part.prefix = prefix(x).into();
    let value = if x.group == "Passives" {
        x.extra
    } else {
        &x.name
    };
    let fields = [
        ("value", value),
        ("description", x.description),
        ("library", id),
    ];
    part.fields = fields
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect::<BTreeMap<_, _>>();
    if let Some(p) = x.packages.first() {
        part.fields.insert("footprint".into(), of(p));
        part.footprint = footprint(p).map(|f| Footprint { name: of(p), ..f });
    }
    part.spice = x.kind.model(&x.name, x.extra);
    Some(part)
}
