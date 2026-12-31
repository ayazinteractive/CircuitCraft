//! What a sweep changes: the value of a part, a parameter of its model, the model itself or the temperature.
use super::{Case, Step, symbols, value_of, with_dc};
use crate::{
    check,
    expr::number,
    models::{keyword, loose},
    wave::Source,
};
use cc_geom::units;
use cc_model::{PartId, Project, Symbol};
use std::collections::BTreeMap;
use std::ops::Range;

/// Where a word starts that is the parameter `key`, and where its value stands: "bf = 100", "R={x + 1}".
fn parameter(line: &str, key: &str) -> Option<Range<usize>> {
    let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    line.match_indices('=').find_map(|(i, _)| {
        let head = line[..i].trim_end();
        let word = &head[head.trim_end_matches(name).len()..];
        if !word.eq_ignore_ascii_case(key) {
            return None;
        }
        let rest = &line[i + 1..];
        let start = i + 1 + (rest.len() - rest.trim_start().len());
        let rest = &line[start..];
        let end = match rest.chars().next()? {
            '{' => rest.find('}')? + 1,
            '\'' => rest[1..].find('\'')? + 2,
            _ => rest.find([' ', '\t', ',', ')']).unwrap_or(rest.len()),
        };
        Some(start..start + end)
    })
}
/// The line of a card that has the parameter `path` ("BF", or "DX.IS" of the model DX in it), and its value there.
/// A `.model` need not have it yet.
fn find(lines: &[String], path: &str) -> Result<(usize, Option<Range<usize>>), String> {
    let (model, key) = match path.rsplit_once('.') {
        Some((m, k)) => (Some(m), k),
        None => (None, path),
    };
    let good = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if key.is_empty() || !key.chars().all(good) {
        return Err(format!("\"{path}\" is not the name of a parameter"));
    }
    let defines = |l: &String| matches!(keyword(l).as_str(), ".model" | ".subckt");
    let name = |i: usize| {
        lines[i]
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_string()
    };
    let all: Vec<usize> = (0..lines.len()).filter(|i| defines(&lines[*i])).collect();
    if let Some(m) = model {
        let at = all.iter().find(|i| name(**i).eq_ignore_ascii_case(m));
        let at = *at.ok_or_else(|| {
            let names: Vec<_> = all.iter().map(|i| name(*i)).collect();
            format!("there is no model {m} in it; it has {}", names.join(", "))
        })?;
        return Ok((at, parameter(&lines[at], key)));
    }
    let first = *all.first().ok_or("it has no .model or .subckt")?;
    let own = parameter(&lines[first], key);
    if own.is_some() || keyword(&lines[first]) == ".model" {
        return Ok((first, own));
    }
    let inside: Vec<usize> = all[1..]
        .iter()
        .copied()
        .filter(|i| parameter(&lines[*i], key).is_some())
        .collect();
    match inside[..] {
        [i] => Ok((i, parameter(&lines[i], key))),
        [] => Err(format!(
            "its subcircuit has no parameter {key}; name the model inside it too, such as {}.{key}",
            all.get(1).map_or("DX".into(), |i| name(*i))
        )),
        _ => Err(format!(
            "several models in it have {key}; name one, such as {}.{key}",
            name(inside[0])
        )),
    }
}
/// The card with another value of the parameter.
fn with(card: &str, path: &str, value: &str) -> Result<String, String> {
    let mut lines = check::clean(card, false)?;
    let (i, at) = find(&lines, path)?;
    let key = path.rsplit('.').next().unwrap_or(path);
    let is_model = keyword(&lines[i]) == ".model";
    let line = &mut lines[i];
    match at {
        Some(at) => line.replace_range(at, value),
        None if !is_model => return Err(format!("its subcircuit has no parameter {key}")),
        None => {
            let end = line.trim_end();
            let end = if end.ends_with(')') {
                end.len() - 1
            } else {
                end.len()
            };
            line.insert_str(end, &format!(" {key}={value}"));
        }
    }
    Ok(lines.join("\n"))
}

/// What the name of a sweep stands for.
pub(super) enum Target<'a> {
    Temperature,
    /// A part whose value is a number: its element and its value.
    Value(&'a Symbol, char, &'a str),
    /// A part with a model: other models take its place.
    Model(&'a Symbol),
    /// The card and the parameter in it.
    Parameter(&'a Symbol, &'a str, String),
}
fn card<'a>(p: &'a Project, y: &Symbol) -> Option<&'a str> {
    let model = p.parts.get(&y.part)?.spice.as_ref()?;
    model.card.as_deref().filter(|c| !c.trim().is_empty())
}
pub(super) fn target<'a>(p: &'a Project, what: &str) -> Result<Target<'a>, String> {
    let what = what.trim();
    let part = |name: &str| symbols(p).find(|y| y.designator.eq_ignore_ascii_case(name));
    if let Some(y) = part(what) {
        if let Some((el, text)) = value_of(p, y) {
            return Ok(Target::Value(y, el, text));
        }
        return card(p, y).map(|_| Target::Model(y)).ok_or_else(|| {
            format!(
                "{} has no value that can be swept; use a resistor, capacitor, inductor, source, a part with a model or \
                 \"temperature\"",
                y.designator
            )
        });
    }
    if what.eq_ignore_ascii_case("temperature") {
        return Ok(Target::Temperature);
    }
    // "Q1.BF" and "U1.DX.IS"; the designator itself may have a dot.
    let mut dots = what.match_indices('.').map(|d| d.0).rev();
    let found = dots.find_map(|i| Some((part(&what[..i])?, &what[i + 1..])));
    let Some((y, path)) = found else {
        return Err(format!(
            "\"{what}\" is not a part of the schematic; use a designator, a parameter of its model such as Q1.BF, or \
             \"temperature\""
        ));
    };
    let d = &y.designator;
    let card =
        card(p, y).ok_or_else(|| format!("{d} has no model, so it has no parameter {path}"))?;
    let lines = check::clean(card, false).map_err(|e| format!("{d}: {e}"))?;
    find(&lines, path).map_err(|e| format!("{d}: {e}"))?;
    Ok(Target::Parameter(y, card, path.to_string()))
}
/// Does a sweep of it compare models? Then its values are names of parts or cards.
pub fn compares_models(p: &Project, what: &str) -> bool {
    matches!(target(p, what), Ok(Target::Model(..)))
}
/// The number that a sweep of it would change; none for a waveform, a model and a parameter that is not in the card.
pub fn present(p: &Project, what: &str) -> Option<f64> {
    match target(p, what).ok()? {
        Target::Temperature => Some(27.0),
        Target::Value(_, el, text) if "VI".contains(el) => {
            let s = Source::parse(el, text).filter(|s| s.wave.is_none());
            s.map(|s| s.dc)
        }
        Target::Value(_, el, text) => units::parse_component(el, text).map(|v| v.0),
        Target::Model(..) => None,
        Target::Parameter(_, card, path) => {
            let lines = check::clean(card, false).ok()?;
            let (i, at) = find(&lines, &path).ok()?;
            number(&lines[i][at?])
        }
    }
}

/// The card of the part with this name in the project, for `y`.
fn other(p: &Project, y: &Symbol, name: &str) -> Result<String, String> {
    let own = p.parts.get(&y.part).and_then(|q| q.spice.as_ref());
    let (element, pins) = own.map_or((' ', 0), |m| (m.element, m.nodes.len()));
    let mut named = p
        .parts
        .values()
        .filter(|q| q.name.eq_ignore_ascii_case(name));
    let part = named.next().ok_or_else(|| {
        format!("\"{name}\" is no part of the project with a model; give a part, or the text of a .model or .subckt")
    })?;
    fits(part.spice.as_ref(), element, pins).map_err(|e| format!("{name} {e} {}", y.designator))
}
/// The card, if a part with this element and this number of nodes can take it.
pub fn fits(
    model: Option<&cc_model::SpiceModel>,
    element: char,
    pins: usize,
) -> Result<String, String> {
    let card = model.and_then(|m| Some((m, m.card.clone().filter(|c| !c.trim().is_empty())?)));
    let (m, card) = card.ok_or("has no model to put into")?;
    if !m.element.eq_ignore_ascii_case(&element) || m.nodes.len() != pins {
        return Err("is another kind of part than".into());
    }
    Ok(card)
}

pub(super) fn cases(p: &Project, what: &str, steps: &[Step]) -> Result<Vec<Case>, String> {
    let target = target(p, what)?;
    let all = steps.iter().map(|s| case(p, &target, s));
    let mut all = all.collect::<Result<Vec<_>, _>>()?;
    // Curves and runs are told apart by their labels, which are rounded.
    let rounded: Vec<_> = all.iter().map(|c| (c.label.clone(), c.at)).collect();
    for c in &mut all {
        let clash = |x: &(String, Option<f64>)| x.0 == c.label && x.1 != c.at;
        if let Some(v) = c.at.filter(|_| rounded.iter().any(clash)) {
            let name = c.label.split(" = ").next().unwrap_or_default();
            c.label = match target {
                Target::Temperature => format!("{v} °C"),
                _ => format!("{name} = {v}"),
            };
        }
    }
    // Two different models of the same name.
    let mut n = 1;
    for i in 1..all.len() {
        let (before, rest) = all.split_at_mut(i);
        if let Some(c) = rest.first_mut()
            && before
                .iter()
                .any(|x| x.label == c.label && x.cards != c.cards)
        {
            n += 1;
            c.label += &format!(" ({n})");
        }
    }
    Ok(all)
}
fn case(p: &Project, target: &Target, step: &Step) -> Result<Case, String> {
    let at = match step {
        Step::Number(v) => Some(*v),
        Step::Text(_) | Step::Model(..) => None,
    };
    Ok(match target {
        Target::Temperature => {
            let t = at.ok_or("Temperatures are numbers in °C")?;
            Case {
                label: format!("{t} °C"),
                at,
                temperature: at,
                ..Case::default()
            }
        }
        Target::Value(y, el, text) => {
            let d = &y.designator;
            let value = match step {
                Step::Text(t) | Step::Model(t, _) => t.clone(),
                Step::Number(v) if "VI".contains(*el) => with_dc(*el, text, *v)
                    .map_err(|e| format!("{d} cannot be swept with numbers: {e}"))?,
                Step::Number(v) => format!("{v:e}"),
            };
            let unit = match el {
                'R' => "Ω",
                'C' => "F",
                'L' => "H",
                'V' => "V",
                _ => "A",
            };
            let shown = at.map_or(value.clone(), |v| units::format_value(v, unit));
            Case {
                label: format!("{d} = {shown}"),
                at: at.or_else(|| units::parse_component(*el, &value).map(|v| v.0)),
                values: BTreeMap::from([(d.clone(), value)]),
                ..Case::default()
            }
        }
        Target::Model(y) => {
            let d = &y.designator;
            let (name, card) = match step {
                Step::Number(_) => {
                    return Err(format!(
                        "{d} has a model and no value; give the names of parts to compare, or sweep a parameter such as {d}.BF"
                    ));
                }
                Step::Model(name, card) => (name.clone(), card.clone()),
                Step::Text(t) if t.trim_start().starts_with('.') => {
                    let first = t.split_whitespace().nth(1).unwrap_or_default();
                    (first.to_string(), t.clone())
                }
                Step::Text(t) => (t.clone(), other(p, y, t.trim())?),
            };
            let lines = check::clean(&card, false).map_err(|e| format!("{d}: {e}"))?;
            if let Some(l) = loose(&lines) {
                return Err(format!(
                    "{name}: the line \"{l}\" is no part of a model and would join the circuit; remove it or put it into a \
                     .subckt"
                ));
            }
            Case {
                label: format!("{d} = {name}"),
                cards: BTreeMap::from([(d.clone(), card)]),
                ..Case::default()
            }
        }
        Target::Parameter(y, card, path) => {
            let value = match step {
                Step::Number(v) => format!("{v:e}"),
                Step::Text(t) | Step::Model(t, _) => {
                    let v = number(t).ok_or_else(|| format!("\"{t}\" is not a number"))?;
                    format!("{v:e}")
                }
            };
            let d = &y.designator;
            let at = value.parse().ok();
            Case {
                label: format!(
                    "{d}.{path} = {}",
                    units::format_value(at.unwrap_or(f64::NAN), "")
                ),
                at,
                cards: BTreeMap::from([(
                    d.clone(),
                    with(card, path, &value).map_err(|e| format!("{d}: {e}"))?,
                )]),
                parameters: path
                    .rsplit('.')
                    .next()
                    .map(str::to_lowercase)
                    .into_iter()
                    .collect(),
                ..Case::default()
            }
        }
    })
}
/// Both changes at the same time; each with what it varies and its step.
pub(super) fn both(
    p: &Project,
    (a_what, a_step, a): (&str, &Step, &Case),
    (b_what, b_step, b): (&str, &Step, &Case),
) -> Result<Case, String> {
    let mut out = a.clone();
    out.label = format!("{}, {}", a.label, b.label);
    out.values.extend(b.values.clone());
    out.cards.extend(b.cards.clone());
    out.temperature = b.temperature.or(a.temperature);
    out.parameters.extend(b.parameters.iter().cloned());
    // Both change the model of one part: a parameter goes into the card that the other one gives.
    for (d, card) in &a.cards {
        let Some(other) = b.cards.get(d) else {
            continue;
        };
        let (base, what, step) = match (target(p, a_what)?, target(p, b_what)?) {
            (Target::Parameter(_, own, x), Target::Parameter(_, _, y)) => {
                let lines = check::clean(own, false)?;
                let key = |path: &str| path.rsplit('.').next().map(str::to_lowercase);
                if find(&lines, &x)?.0 == find(&lines, &y)?.0 && key(&x) == key(&y) {
                    return Err(format!(
                        "{a_what} and {b_what} are the same parameter; vary two different ones"
                    ));
                }
                (card, b_what, b_step)
            }
            (_, Target::Parameter(..)) => (card, b_what, b_step),
            _ => (other, a_what, a_step),
        };
        if let Target::Parameter(y, _, path) = target(p, what)? {
            let c = case(p, &Target::Parameter(y, base, path), step)?;
            out.cards.extend(c.cards);
        }
    }
    Ok(out)
}
/// The project with the values and models of a case.
pub(super) fn changed(p: &Project, case: &Case) -> Project {
    let mut p = p.clone();
    let mut parts = Vec::new();
    for y in p.sheets.values_mut().flat_map(|q| q.symbols.values_mut()) {
        if let Some(v) = case.values.get(&y.designator) {
            y.spice_override = Some(v.clone());
        }
        let Some(card) = case.cards.get(&y.designator) else {
            continue;
        };
        if let Some(mut part) = p.parts.get(&y.part).cloned() {
            if let Some(m) = &mut part.spice {
                m.card = Some(card.clone());
            }
            let free = |n: &u128| {
                !p.parts.contains_key(&PartId(*n))
                    && !parts.iter().any(|q: &(PartId, _)| q.0.0 == *n)
            };
            let id = PartId((1..).find(free).unwrap_or_default());
            parts.push((id, part));
            // The name of the old model may stand there.
            (y.part, y.spice_override) = (id, None);
        }
    }
    p.parts.extend(parts);
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_parameter_is_put_into_the_card() {
        let one = ".model QX NPN(IS=1e-15 bf = 100, vaf=100)";
        assert_eq!(
            with(one, "BF", "5e1").unwrap(),
            ".model QX NPN(IS=1e-15 bf =5e1, vaf=100)"
        );
        assert_eq!(
            with(one, "qx.RB", "3").unwrap(),
            ".model QX NPN(IS=1e-15 bf =100, vaf=100 RB=3)"
        );
        assert_eq!(with(".model D1 D", "is", "3").unwrap(), ".model D1 D is=3");
        let sub = ".subckt amp a b PARAMS: gain={2 * 5} f=1k\nD1 a b DX\n.model DX D(IS=1n)\n.model DY D(IS=1n N=2)\n.ends";
        assert!(with(sub, "gain", "7").unwrap().contains("gain=7 f=1k"));
        assert!(
            with(sub, "dx.is", "7")
                .unwrap()
                .contains("DX D(IS=7)\n.model DY D(IS=1n")
        );
        assert!(with(sub, "N", "7").unwrap().contains("N=7"));
        for (path, why) in [
            ("is", "DX.is"),
            ("rs", "DX.rs"),
            ("dz.is", "it has amp, DX, DY"),
            ("amp.x", "no parameter x"),
            ("a b", "not the name"),
            ("", "not the name"),
        ] {
            let e = with(sub, path, "1").unwrap_err();
            assert!(e.contains(why), "{path}: {e}");
        }
    }
}
