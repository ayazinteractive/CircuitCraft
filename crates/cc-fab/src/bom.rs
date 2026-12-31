//! Lists for buying and placing parts.
use crate::{is_fitted, mm};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// Column title and the field names it is read from, as `plain` writes them.
const COLUMNS: [(&str, &[&str]); 6] = [
    ("Value", &["value"]),
    ("Footprint", &["footprint"]),
    ("Description", &["description", "desc"]),
    ("Manufacturer", &["manufacturer", "mfr", "mfg"]),
    (
        "Part number",
        &[
            "partnumber",
            "mpn",
            "partno",
            "manufacturerpartnumber",
            "mfrpartnumber",
            "mfgpartnumber",
        ],
    ),
    ("Datasheet", &["datasheet"]),
];

/// Symbols whose field `dnp` is "yes": they stay on the board but are not fitted.
pub fn not_fitted(p: &Project) -> BTreeSet<SymbolId> {
    p.sheets
        .values()
        .flat_map(|s| &s.symbols)
        .filter(|(_, s)| is_dnp(s))
        .map(|(id, _)| *id)
        .collect()
}
pub(crate) fn is_dnp(s: &Symbol) -> bool {
    let yes = |v: &String| v.trim().eq_ignore_ascii_case("yes");
    s.fields.get("dnp").is_some_and(yes)
}
/// "Part Number", "part_number" and "PartNumber" are one field.
fn plain(key: &str) -> String {
    let letters = key.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}
/// Do both names mean the same column, as "MPN" and "Part number" do?
pub fn same_field(a: &str, b: &str) -> bool {
    let (a, b) = (plain(a), plain(b));
    let group = |n: &str| COLUMNS.iter().position(|c| c.1.contains(&n));
    a == b || group(&a).is_some_and(|g| group(&b) == Some(g))
}
/// The first of the names that is filled in, on the symbol or else in the library. KiCad writes "~" for nothing.
fn field<'a>(s: &'a Symbol, part: Option<&'a Part>, names: &[&str]) -> &'a str {
    // The footprint in use counts, not the one a library file suggested.
    if let Some(f) = part
        .and_then(|q| q.footprint.as_ref())
        .filter(|_| names == ["footprint"])
    {
        return &f.name;
    }
    let sets = [Some(&s.fields), part.map(|q| &q.fields)];
    for set in sets.into_iter().flatten() {
        for name in names {
            let hit = set
                .iter()
                .find(|(k, v)| plain(k) == *name && !["", "~"].contains(&v.trim()));
            if let Some((_, v)) = hit {
                return v.trim();
            }
        }
    }
    ""
}

/// Neutralises prefixes that spreadsheets read as formulas, and quotes the field.
fn csv(s: &str) -> String {
    let risky =
        s.trim_start().starts_with(['=', '+', '-', '@']) || s.starts_with(['\t', '\r', '\n']);
    let s = if risky { format!("'{s}") } else { s.to_owned() };
    if s.contains([',', '"', '\n', '\r', ';']) || s.trim() != s {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}
/// Puts R2 before R10.
fn natural(d: &str) -> (String, u64, String) {
    // The channel of R1_CH2 says nothing about the kind of part.
    let own = d.split_once('_').map_or(d, |x| x.0);
    let head = own.trim_end_matches(|c: char| c.is_ascii_digit());
    (
        head.into(),
        own[head.len()..].parse().unwrap_or(0),
        d.into(),
    )
}

pub struct Bom {
    /// Titles of the cells of a line.
    pub columns: Vec<String>,
    /// Fitted parts first, then those that are not.
    pub lines: Vec<Line>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub designators: Vec<String>,
    pub cells: Vec<String>,
    pub fitted: bool,
}
/// Parts of the board that no symbol of the schematic stands for: only their footprint is known.
pub fn without_symbol(p: &Project) -> impl Iterator<Item = &Placed> {
    let known: BTreeSet<&SymbolId> = p.sheets.values().flat_map(|s| s.symbols.keys()).collect();
    let all = p.board.iter().flat_map(|b| b.footprints.values());
    all.filter(move |f| f.symbol.is_none_or(|id| !known.contains(&id)) && !crate::handoff::bare(f))
}
/// Bill of materials. Without `group`, parts with the same value, footprint, part number and kind of designator share a line.
pub fn bom(p: &Project, group: &[String]) -> Result<Bom, String> {
    // The units of a component are bought once.
    let leads = p.leads();
    let mut symbols: Vec<(&Symbol, Option<&Part>)> = p
        .symbols()
        .filter(|(id, _)| leads.get(id) == Some(id))
        .map(|(_, s)| (s, p.parts.get(&s.part)))
        // Power ports and ground are not purchased.
        .filter(|(s, part)| {
            let port = |q: &Part| {
                q.prefix.starts_with('#') || q.spice.as_ref().is_some_and(|m| m.nodes == ["0"])
            };
            !part.is_some_and(port) && !s.designator.starts_with('#')
        })
        .collect();
    symbols.sort_by_key(|(s, _)| natural(&s.designator));

    let mut columns: Vec<(String, Vec<String>)> = COLUMNS
        .iter()
        .map(|(t, names)| ((*t).into(), names.iter().map(|n| (*n).into()).collect()))
        .collect();
    let internal = ["dnp", "reference", "designator", "library"];
    for (s, part) in &symbols {
        let library = part.iter().flat_map(|q| &q.fields);
        for (key, value) in s.fields.iter().chain(library) {
            let (name, low) = (plain(key), key.to_lowercase());
            let known = columns.iter().any(|c| c.1.contains(&name));
            // KiCad keeps search words and simulator settings in fields.
            let hidden = internal.contains(&name.as_str())
                || low.starts_with("ki_")
                || low.starts_with("sim.")
                || low.starts_with("spice");
            if !known && !hidden && !name.is_empty() && !["", "~"].contains(&value.trim()) {
                let mut letters = key.trim().chars();
                let first = letters.next().into_iter().flat_map(char::to_uppercase);
                columns.push((first.chain(letters).collect(), vec![name]));
            }
        }
    }
    let mut keys = Vec::new();
    for g in group {
        let name = plain(g);
        let i = columns.iter().position(|c| c.1.contains(&name));
        keys.push(i.ok_or_else(|| {
            let known: Vec<&str> = columns.iter().map(|c| c.0.as_str()).collect();
            format!(
                "no part has a field \"{g}\" to group by; there is {}",
                known.join(", ")
            )
        })?);
    }
    let mut members: Vec<(&str, bool, Vec<String>)> = Vec::new();
    for (s, part) in symbols {
        let cells: Vec<String> = columns
            .iter()
            .map(|(_, names)| {
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                field(s, part, &names).to_owned()
            })
            .collect();
        members.push((&s.designator, is_dnp(s), cells));
    }
    let mut placed: Vec<&Placed> = without_symbol(p).collect();
    placed.sort_by_key(|f| natural(&f.designator));
    for f in placed {
        let mut cells = vec![String::new(); columns.len()];
        cells[0].clone_from(&f.value);
        cells[1].clone_from(&f.footprint.name);
        members.push((&f.designator, !is_fitted(f, &BTreeSet::new()), cells));
    }
    type Member<'a> = (&'a str, Vec<String>);
    let mut groups: BTreeMap<(bool, Vec<String>), Vec<Member>> = BTreeMap::new();
    for (name, dnp, cells) in members {
        let pick = |i: &usize| cells.get(*i).cloned().unwrap_or_default();
        let key = if group.is_empty() {
            // A 10 nH coil and a 10 ohm resistor may both read "10".
            let mut key: Vec<String> = [0, 1, 4].iter().map(pick).collect();
            key.push(natural(name).0);
            key
        } else {
            keys.iter().map(pick).collect()
        };
        groups.entry((dnp, key)).or_default().push((name, cells));
    }
    let mut lines: Vec<Line> = groups
        .into_iter()
        .map(|((dnp, _), members)| Line {
            designators: members.iter().map(|m| m.0.into()).collect(),
            cells: (0..columns.len())
                .map(|i| {
                    let mut all: Vec<&str> = Vec::new();
                    for v in members.iter().filter_map(|m| m.1.get(i)) {
                        if !v.is_empty() && !all.contains(&v.as_str()) {
                            all.push(v);
                        }
                    }
                    all.join("; ")
                })
                .collect(),
            fitted: !dnp,
        })
        .collect();
    lines.sort_by_key(|l| (!l.fitted, l.designators.first().map(|d| natural(d))));
    Ok(Bom {
        columns: columns.into_iter().map(|c| c.0).collect(),
        lines,
    })
}
impl Bom {
    pub fn csv(&self) -> String {
        let mut out = String::from("Designators,Quantity");
        for c in &self.columns {
            let _ = write!(out, ",{}", csv(c));
        }
        out.push_str(",Fitted\r\n");
        for l in &self.lines {
            let _ = write!(
                out,
                "{},{}",
                csv(&l.designators.join(",")),
                l.designators.len()
            );
            for c in &l.cells {
                let _ = write!(out, ",{}", csv(c));
            }
            out.push_str(if l.fitted { ",yes\r\n" } else { ",no\r\n" });
        }
        out
    }
    /// One page without outside files, made for the screen and for paper.
    pub fn html(&self, p: &Project) -> String {
        let title = html(crate::sheet::title(p));
        let mut out = format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width\">\n<title>{title} - Bill of materials</title>\n<style>{CSS}</style>\n</head>\n<body>\n<header>\n<p class=\"kind\">Bill of materials</p>\n<h1>{title}</h1>\n<dl>\n"
        );
        if let Some(v) = crate::sheet::variant(p) {
            let _ = writeln!(out, "<div><dt>Variant</dt><dd>{}</dd></div>", html(v));
        }
        for (name, key) in [
            ("Company", "company"),
            ("Revision", "revision"),
            ("Date", "date"),
            ("Author", "author"),
        ] {
            let v = crate::sheet::info(p, key);
            if !v.is_empty() {
                let _ = writeln!(out, "<div><dt>{name}</dt><dd>{}</dd></div>", html(v));
            }
        }
        let count = |fitted| {
            let l = || self.lines.iter().filter(move |l| l.fitted == fitted);
            (l().count(), l().map(|l| l.designators.len()).sum::<usize>())
        };
        let ((kinds, parts), (_, absent)) = (count(true), count(false));
        for (name, n) in [("Lines", kinds), ("Parts", parts), ("Not fitted", absent)] {
            let _ = writeln!(out, "<div><dt>{name}</dt><dd>{n}</dd></div>");
        }
        out.push_str("</dl>\n</header>\n");
        // Columns nobody filled in only take up paper.
        let used: Vec<usize> = (0..self.columns.len())
            .filter(|i| {
                *i < 2
                    || self
                        .lines
                        .iter()
                        .any(|l| l.cells.get(*i).is_some_and(|c| !c.is_empty()))
            })
            .collect();
        for (fitted, heading) in [(true, "Fitted parts"), (false, "Not fitted")] {
            if !self.lines.iter().any(|l| l.fitted == fitted) {
                if fitted {
                    out.push_str("<p>There are no fitted parts.</p>\n");
                }
                continue;
            }
            let _ = write!(
                out,
                "<h2>{heading}</h2>\n<table>\n<thead><tr><th>Designators</th><th class=\"n\">Qty</th>"
            );
            for i in &used {
                let _ = write!(out, "<th>{}</th>", html(&self.columns[*i]));
            }
            out.push_str("</tr></thead>\n<tbody>\n");
            for l in self.lines.iter().filter(|l| l.fitted == fitted) {
                let _ = write!(
                    out,
                    "<tr><td class=\"d\">{}</td><td class=\"n\">{}</td>",
                    html(&l.designators.join(", ")),
                    l.designators.len()
                );
                for i in &used {
                    let v = &l.cells[*i];
                    let low = v.to_lowercase();
                    let web = low.starts_with("https://") || low.starts_with("http://");
                    let v = html(v);
                    // Any other scheme stays text: it comes from a library file.
                    let _ = if web && !v.contains(char::is_whitespace) {
                        write!(
                            out,
                            "<td class=\"u\"><a href=\"{v}\" rel=\"noreferrer\">{v}</a></td>"
                        )
                    } else {
                        write!(out, "<td>{v}</td>")
                    };
                }
                out.push_str("</tr>\n");
            }
            out.push_str("</tbody>\n</table>\n");
        }
        out.push_str("</body>\n</html>\n");
        out
    }
}
const CSS: &str = "
body{font:14px/1.45 system-ui,-apple-system,'Segoe UI',Helvetica,Arial,sans-serif;color:#1f232b;background:#fff;margin:32px auto;max-width:1200px;padding:0 24px}
.kind{margin:0;color:#646a76}h1{font-size:26px;line-height:1.2;margin:2px 0 14px}h2{font-size:16px;margin:28px 0 8px}
dl{display:flex;flex-wrap:wrap;gap:8px 32px;margin:0}dt{font-size:12px;color:#646a76}dd{margin:0;font-weight:600}
table{width:100%;border-collapse:collapse}th{text-align:left;font-size:12px;color:#646a76;font-weight:600;border-bottom:1.5px solid #1f232b;white-space:nowrap}
th,td{padding:7px 14px 7px 0;vertical-align:top}td{border-bottom:1px solid #dfe2e7;overflow-wrap:break-word}.u{overflow-wrap:anywhere;min-width:150px}
.n{text-align:right;font-variant-numeric:tabular-nums}.d{min-width:120px;font-weight:600;overflow-wrap:normal}a{color:#1f5fae}
@page{size:landscape;margin:12mm}
@media print{body{margin:0;max-width:none;padding:0;font-size:10px}thead{display:table-header-group}tr{break-inside:avoid}h2{break-after:avoid}a{color:inherit;text-decoration:none}}
";
pub(crate) fn html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}
pub fn bom_csv(p: &Project) -> String {
    // Only an unknown group key is an error, and there is none.
    bom(p, &[]).map(|b| b.csv()).unwrap_or_default()
}
/// The angle of a part as assemblers get it, in degrees counterclockwise seen from the top. As in KiCad's list a part
/// goes to the bottom over its top edge, not over its side as in the model, which is half a turn more.
pub fn placed_angle(f: &Placed) -> f64 {
    let turn = if f.back { 180_000 } else { 0 };
    f64::from((f.rot.0.rem_euclid(360_000) + turn) % 360_000) / 1000.0
}
/// Coordinates use the same axes as Gerber (mm, y up). Parts that are not fitted and bare holes are left out.
pub fn pick_place_csv(p: &Project) -> String {
    let mut out = String::from("Designator,Value,Package,X (mm),Y (mm),Rotation,Side\r\n");
    let absent = not_fitted(p);
    let mut parts: Vec<&Placed> = p
        .board
        .iter()
        .flat_map(|b| b.footprints.values())
        .filter(|f| is_fitted(f, &absent) && !crate::handoff::bare(f))
        .collect();
    parts.sort_by_key(|f| natural(&f.designator));
    let symbols: BTreeMap<&SymbolId, &Symbol> =
        p.sheets.values().flat_map(|s| &s.symbols).collect();
    for f in parts {
        let symbol = f.symbol.as_ref().and_then(|id| symbols.get(id));
        let value = symbol.map_or(f.value.as_str(), |s| {
            field(s, p.parts.get(&s.part), &["value"])
        });
        let rot = placed_angle(f);
        let face = if f.back { "bottom" } else { "top" };
        let _ = write!(
            out,
            "{},{},{},{},{},{rot},{face}\r\n",
            csv(&f.designator),
            csv(value),
            csv(&f.footprint.name),
            mm(f.at.x),
            mm(Nm(-f.at.y.0))
        );
    }
    out
}
