//! Pins from a spreadsheet: a table of cells as text becomes pins of the part.
use super::draft::{GRID, free_place};
use super::props::{DIRECTIONS, KINDS};
use cc_model::*;

/// More rows than any package has pins.
const MAX: usize = 5000;
/// The names of the columns, in the order they have without a header. It is the order of the pin table.
const COLUMNS: [&[&str]; 7] = [
    &[
        "number",
        "pin",
        "no",
        "no.",
        "#",
        "pin number",
        "pin no.",
        "ball",
        "designator",
    ],
    &["name", "pin name", "signal", "function", "label"],
    &["type", "kind", "electrical type", "i/o", "io"],
    &["direction", "side", "orientation"],
    &["x (mm)", "x"],
    &["y (mm)", "y"],
    &["unit", "part", "gate"],
];

/// The cells of copied text: tabs as a spreadsheet writes them, otherwise semicolons or commas. A cell in quotes may
/// have all of them inside.
fn cells(text: &str) -> Vec<Vec<String>> {
    let between = ['\t', ';']
        .into_iter()
        .find(|c| text.contains(*c))
        .unwrap_or(',');
    let (mut out, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut chars) = (false, text.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted || cell.is_empty() => quoted = !quoted,
            _ if quoted => cell.push(c),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                out.push(std::mem::take(&mut row));
            }
            _ if c == between => row.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    row.push(cell);
    out.push(row);
    let trim = |r: Vec<String>| r.iter().map(|c| c.trim().to_string()).collect::<Vec<_>>();
    let rows = out.into_iter().map(trim);
    rows.filter(|r| r.iter().any(|c| !c.is_empty())).collect()
}
/// Is this text a table, not a value for one cell?
pub fn is_table(text: &str) -> bool {
    text.contains('\t') || text.trim().contains('\n')
}
fn kind(text: &str) -> Option<PinKind> {
    let t = text.to_lowercase().replace(['_', '-'], " ");
    let own = KINDS.iter().find(|k| k.1.to_lowercase() == t);
    own.map(|k| k.0).or_else(|| {
        Some(match t.as_str() {
            "i" | "in" | "di" | "ai" => PinKind::Input,
            "o" | "out" | "do" | "ao" | "tri state" => PinKind::Output,
            "i/o" | "io" | "bidi" | "b" | "input/output" | "dio" => PinKind::Bidirectional,
            "" | "analog" | "a" => PinKind::Passive,
            "p" | "pwr" | "power" | "power in" | "supply" | "gnd" | "ground" | "g" | "s" => {
                PinKind::PowerIn
            }
            "po" | "power out" => PinKind::PowerOut,
            "oc" | "od" | "open drain" => PinKind::OpenCollector,
            "nc" | "n/c" | "no connect" | "dnc" => PinKind::NoConnect,
            _ => return None,
        })
    })
}
/// The side of the body the pin is on.
fn side(text: &str) -> Option<Angle> {
    let t = text.to_lowercase();
    let t = match t.as_str() {
        "l" | "180" => "left",
        "r" | "0" => "right",
        "t" | "top" | "90" => "up",
        "b" | "bottom" | "270" => "down",
        t => t,
    };
    let i = DIRECTIONS.iter().position(|d| d.eq_ignore_ascii_case(t))?;
    Some(Angle(i as i32 * 90_000))
}

/// Adds the pins of the table to `unit`; a number that is there already gets the new values. Returns what to tell
/// the user. An error names the row and changes nothing.
pub fn pins(part: &mut Part, unit: u8, text: &str) -> Result<String, String> {
    let mut rows = cells(text);
    if rows.len() > MAX {
        return Err(format!(
            "The table has {} rows; at most {MAX} are read.",
            rows.len()
        ));
    }
    let named = |c: &String| {
        COLUMNS
            .iter()
            .position(|n| n.contains(&c.to_lowercase().as_str()))
    };
    let head: Vec<_> = rows.first().into_iter().flatten().map(named).collect();
    // "1  IN" is no header, although a pin may be called like a column.
    let header = head.contains(&Some(0)) && head.contains(&Some(1));
    let order: Vec<Option<usize>> = if header {
        rows.remove(0);
        head
    } else {
        (0..COLUMNS.len()).map(Some).collect()
    };
    if rows.is_empty() {
        return Err("The clipboard has no table of pins.".into());
    }
    let (mut new, mut added, mut changed) = (part.clone(), 0, 0);
    let mut strange: Vec<&str> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let at = i + 1 + usize::from(header);
        let get = |column: usize| {
            let i = order.iter().position(|c| *c == Some(column))?;
            row.get(i).map(String::as_str).filter(|c| !c.is_empty())
        };
        let number = get(0).ok_or_else(|| format!("Row {at} has no pin number."))?;
        let mm = |column| match get(column) {
            None => Ok(None),
            Some(t) => {
                let v = cc_ui::number::parse(t, "mm")
                    .and_then(|v| super::props::valid(v, -1_000_000_000));
                let wrong = || format!("Row {at}: \"{t}\" is no position in mm.");
                v.map(Some).ok_or_else(wrong)
            }
        };
        let (x, y) = (mm(4)?, mm(5)?);
        let of = match get(6) {
            None => None,
            Some(t) => {
                let u = (0..=new.unit_count()).find(|u| unit_letter(*u).eq_ignore_ascii_case(t));
                Some(u.ok_or_else(|| format!("Row {at}: the part has no unit \"{t}\"."))?)
            }
        };
        let dir = match get(3) {
            None => None,
            Some(t) => {
                let names = DIRECTIONS.join(", ");
                let wrong = || format!("Row {at}: \"{t}\" is no direction; use {names}.");
                Some(side(t).ok_or_else(wrong)?)
            }
        };
        let kind = get(2).and_then(|t| {
            let k = kind(t);
            if k.is_none() && !strange.contains(&t) {
                strange.push(t);
            }
            k
        });
        let old = new.pins.iter().position(|p| p.number == number);
        let i = old.unwrap_or_else(|| {
            let dir = dir.unwrap_or(Angle(180_000));
            let unit = of.unwrap_or(unit);
            let used = new.pins.iter().filter(|p| p.unit == 0 || p.unit == unit);
            let used: Vec<Pt> = used.map(|p| p.at).collect();
            // Left and right pins go down, the others to the right; the body fits between them.
            let (from, step) = match dir.0 {
                0 => (Pt::new(6 * GRID, 0), Pt::new(0, 2 * GRID)),
                90_000 => (Pt::new(-4 * GRID, -6 * GRID), Pt::new(2 * GRID, 0)),
                180_000 => (Pt::new(-6 * GRID, 0), Pt::new(0, 2 * GRID)),
                _ => (Pt::new(-4 * GRID, 6 * GRID), Pt::new(2 * GRID, 0)),
            };
            new.pins.push(Pin {
                number: number.into(),
                name: number.into(),
                at: free_place(&used, from, step),
                dir,
                kind: PinKind::Passive,
                hidden: false,
                unit,
            });
            new.pins.len() - 1
        });
        *if old.is_some() {
            &mut changed
        } else {
            &mut added
        } += 1;
        let Some(pin) = new.pins.get_mut(i) else {
            continue;
        };
        if let Some(name) = get(1) {
            pin.name = name.into();
        }
        pin.kind = kind.unwrap_or(pin.kind);
        pin.dir = dir.unwrap_or(pin.dir);
        pin.unit = of.unwrap_or(pin.unit);
        pin.at = Pt {
            x: x.unwrap_or(pin.at.x),
            y: y.unwrap_or(pin.at.y),
        };
    }
    *part = new;
    let count = |n| cc_look::text::count(n, "pin");
    let mut out = match (added, changed) {
        (n, 0) => format!("Added {}.", count(n)),
        (0, n) => format!("Changed {}.", count(n)),
        (a, c) => format!("Added {} and changed {}.", count(a), count(c)),
    };
    if !strange.is_empty() {
        strange.truncate(5);
        out += &format!(
            " These types were not understood, so check them: {}.",
            strange.join(", ")
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_table_with_a_header_adds_and_changes_pins() {
        let mut p = Part::default();
        let text = "Pin\tSignal\tI/O\tSide\r\n1\tVIN\tpower\tL\r\n2\tGND\tP\tdown\r\n3\t\"OUT\"\"A\"\"\"\tO\tright\r\n";
        assert_eq!(pins(&mut p, 0, text).unwrap(), "Added 3 pins.");
        let got: Vec<_> = p
            .pins
            .iter()
            .map(|p| (p.number.as_str(), p.name.as_str(), p.kind, p.dir.0))
            .collect();
        assert_eq!(
            got,
            [
                ("1", "VIN", PinKind::PowerIn, 180_000),
                ("2", "GND", PinKind::PowerIn, 270_000),
                ("3", "OUT\"A\"", PinKind::Output, 0),
            ]
        );
        // Without a header: the order of the table. What is not named stays.
        let text = "3,OUT,zz\n4,EN,in,left,1.27,2.54";
        let told = pins(&mut p, 0, text).unwrap();
        assert!(
            told.starts_with("Added 1 pin and changed 1 pin.") && told.contains("zz"),
            "{told}"
        );
        assert_eq!(
            (p.pins[2].name.as_str(), p.pins[2].kind),
            ("OUT", PinKind::Output)
        );
        assert_eq!(p.pins[3].at, Pt::mm(1.27, 2.54));
        let places: std::collections::BTreeSet<_> =
            p.pins.iter().map(|p| (p.at.x, p.at.y)).collect();
        assert_eq!(places.len(), 4);
    }
    #[test]
    fn a_mistake_names_its_row_and_changes_nothing() {
        let mut p = Part::default();
        for (text, says) in [
            ("1\tA\n\tB", "Row 2 has no pin number"),
            ("Number\tName\tX\n1\tA\tfar", "Row 2: \"far\""),
            ("1\tA\tin\tinside", "use Right, Up, Left, Down"),
            ("1\tA\tin\tleft\t0\t0\tC", "no unit \"C\""),
            ("number\tname", "no table"),
            ("", "no table"),
        ] {
            let e = pins(&mut p, 0, text).unwrap_err();
            assert!(e.contains(says), "{text:?}: {e}");
            assert_eq!(p, Part::default());
        }
        assert!(is_table("1\tA") && is_table("1\n2") && !is_table("VIN\n"));
    }
}
