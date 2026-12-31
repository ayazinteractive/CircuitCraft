//! What may be in a deck. An allow-list: ngspice has devices that load a library or read a file (XSPICE, OSDI) and
//! dot cards that run commands, so what is not known to be harmless is refused.

use crate::laplace;

const MODELS: [&str; 24] = [
    "r", "c", "l", "d", "npn", "pnp", "lpnp", "njf", "pjf", "nmf", "pmf", "nhfet", "phfet", "nmos",
    "pmos", "vdmos", "vdmosn", "vdmosp", "sw", "csw", "vswitch", "iswitch", "ltra", "txl",
];
const DEFINITIONS: [&str; 12] = [
    ".subckt", ".ends", ".global", ".param", ".params", ".func", ".model", ".ic", ".nodeset",
    ".temp", ".options", ".option",
];
const ANALYSES: [&str; 6] = [".op", ".tran", ".ac", ".dc", ".noise", ".tf"];
/// Tolerances and solver settings. Others are variables of the simulator, such as its search path.
const OPTIONS: [&str; 38] = [
    "abstol",
    "reltol",
    "vntol",
    "chgtol",
    "trtol",
    "pivtol",
    "pivrel",
    "gmin",
    "gminsteps",
    "srcsteps",
    "gshunt",
    "rshunt",
    "cshunt",
    "itl1",
    "itl2",
    "itl3",
    "itl4",
    "itl5",
    "itl6",
    "method",
    "maxord",
    "temp",
    "tnom",
    "scale",
    "defl",
    "defw",
    "defad",
    "defas",
    "bypass",
    "noopiter",
    "sparse",
    "klu",
    "ramptime",
    "convstep",
    "convabsstep",
    "minbreak",
    "xmu",
    "numdgt",
];

/// Lines without comments, with continuations joined.
pub(crate) fn logical(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or_default();
        let line = line.split("//").next().unwrap_or_default();
        // "$G_DPWR" is a global node of PSpice, not a comment.
        let comment = line
            .match_indices('$')
            .map(|(i, _)| i)
            .find(|i| line[..*i].ends_with([' ', '\t']) && !line[*i..].starts_with("$G_"));
        let line = line[..comment.unwrap_or(line.len())].trim_matches([' ', '\t', '\r']);
        if line.is_empty() || line.starts_with(['*', '$']) {
            continue;
        }
        match (line.strip_prefix('+'), out.last_mut()) {
            (Some(more), Some(last)) => {
                last.push(' ');
                last.push_str(more.trim_matches([' ', '\t']));
            }
            (Some(_), None) => {}
            (None, _) => out.push(line.into()),
        }
    }
    out
}

/// The text as it is given to ngspice: one card a line and no comments, so ngspice reads exactly what was checked.
pub(crate) fn clean(text: &str, analyses: bool) -> Result<Vec<String>, String> {
    // "*# word" is a command in ngspice, "*####" is decoration.
    let command = text.lines().map(str::trim).find(|l| {
        let word = l.strip_prefix("*#").map(str::trim_start);
        word.is_some_and(|w| w.starts_with(char::is_alphabetic))
    });
    if let Some(l) = command {
        return Err(format!("Deck has a line that is not allowed: {l}"));
    }
    let check = |l: &str| {
        card(l, analyses).ok_or_else(|| {
            let why = if temper(&l.to_ascii_lowercase()) {
                " (a node or model called \"temper\" crashes the simulator; rename it)"
            } else {
                ""
            };
            format!("Deck has a line that is not allowed{why}: {l}")
        })
    };
    let mut out = Vec::new();
    for l in logical(text) {
        let l = check(&l)?;
        match laplace::expand(&l)? {
            // What is made of it passes the same check.
            Some(cards) => {
                for c in cards {
                    out.push(check(&c)?);
                }
            }
            None => out.push(l),
        }
    }
    Ok(out)
}

/// A line from [`logical`] as ngspice gets it: the result is what is checked. `None` when it is not allowed.
pub(crate) fn card(line: &str, analyses: bool) -> Option<String> {
    let line = line.replace(['µ', 'μ'], "u");
    let line = if line
        .get(..6)
        .is_some_and(|w| w.eq_ignore_ascii_case(".model"))
    {
        native_model(&line)?
    } else {
        line
    };
    allowed(&line, analyses).then_some(line)
}

/// The type word of a `.model` line and where it starts.
fn model_type(line: &str) -> Option<(usize, &str)> {
    let mut at = 0;
    let mut words = line.split([' ', '\t']).map(|w| {
        at += w.len() + 1;
        (at - w.len() - 1, w)
    });
    let mut words = words.by_ref().filter(|w| !w.1.is_empty()).skip(2);
    let mut kind = words.next()?;
    if kind
        .1
        .get(..4)
        .is_some_and(|a| a.eq_ignore_ascii_case("ako:"))
    {
        kind = words.next()?;
    }
    Some((kind.0, kind.1.split('(').next()?))
}
/// Does the parameter only describe the part (LTspice)? None of them is an input of ngspice.
fn is_metadata(kind: &str, key: &str) -> bool {
    let ratings: &[&str] = match kind {
        "d" => &["vpk", "ipk", "iave", "irms", "diss"],
        "npn" | "pnp" | "lpnp" => &["vceo", "icrating"],
        "nmos" | "pmos" | "vdmos" => &["vds", "ron", "qg"],
        _ => &[],
    };
    matches!(key, "mfg" | "mfr" | "manufacturer" | "vendor" | "type") || ratings.contains(&key)
}
/// Without metadata, and RES, CAP and IND of PSpice as R, C and L. Their parameter of the same letter multiplies the
/// value, which ngspice does not do: only 1 can be left out.
fn native_model(line: &str) -> Option<String> {
    let Some((at, word)) = model_type(line) else {
        return Some(line.into());
    };
    let kind = word.to_ascii_lowercase();
    let passive = match kind.as_str() {
        "res" => "r",
        "cap" => "c",
        "ind" => "l",
        _ => "",
    };
    let mut out = line[..at].to_string();
    out += if passive.is_empty() { word } else { passive };
    let mut rest = &line[at + word.len()..];
    while let Some((left, right)) = rest.split_once('=') {
        let head = left.trim_end();
        let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let before = head.trim_end_matches(name);
        let key = head[before.len()..].to_ascii_lowercase();
        let right = right.trim_start();
        let end = match right.strip_prefix('"') {
            // No end: the quote stays and the line is refused.
            Some(quoted) => quoted.find('"').map_or(0, |i| i + 2),
            None => right.find([' ', '\t', ',', ')']).unwrap_or(right.len()),
        };
        let multiplier = !passive.is_empty() && key == passive;
        if multiplier && right[..end].parse() != Ok(1.0) {
            return None;
        }
        if end > 0 && (multiplier || is_metadata(&kind, &key)) {
            out += before;
            rest = &right[end..];
        } else {
            out += left;
            out.push('=');
            rest = right;
        }
    }
    out += rest;
    Some(out)
}

/// Can no device take a word of this line as the parameter that names a file ("file", "input_file", "wavefile")? A node
/// may be called "profile". ngspice reads "=" as a space, so sources are safe only where their nodes are.
fn no_file(line: &str, first: &str) -> bool {
    let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut end = 0;
    line.split(|c| !name(c)).all(|w| {
        let start = end;
        end += w.len() + 1;
        if !w.ends_with("file") {
            return true;
        }
        let before = &line[..start];
        let after = &line[start + w.len()..];
        let is_node = before.ends_with([' ', '\t'])
            && after.starts_with([' ', '\t'])
            && before.chars().all(|c| name(c) || " \t.".contains(c))
            && before.split_ascii_whitespace().count() < 3;
        w != "file"
            && !after.trim_start().starts_with('=')
            && !matches!(first, ".model" | ".option" | ".options")
            && (start == 0 || is_node || !first.starts_with(['v', 'i']))
    })
}

/// Is "temper" the name of a node or a model in this line? As one, ngspice writes past its memory; in an expression it
/// is the temperature.
fn temper(line: &str) -> bool {
    let is = |w: &str| w == "temper";
    let split = |c: char| c.is_ascii_whitespace() || "(),=".contains(c);
    let words = |text: &str| -> Vec<String> {
        let all = text.split(split).filter(|w| !w.is_empty());
        all.map(String::from).collect()
    };
    // v(temper) and v(a, temper), also in an expression.
    let tight = line.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    let tight = tight.replace(" (", "(");
    let voltage = tight.match_indices("v(").any(|(i, _)| {
        let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let inner = tight[i + 2..].split(')').next().unwrap_or_default();
        !tight[..i].ends_with(name) && inner.split(',').any(|w| is(w.trim()))
    });
    let word = line.split(split).next().unwrap_or_default();
    if word.starts_with('.') && !matches!(word, ".subckt" | ".global") {
        return false;
    }
    // What comes before the first value, and in any case two nodes: ngspice reads "=" as a space there.
    let end = line.find(['=', '{', '\'']);
    let mut head = words(&line[..end.unwrap_or(line.len())]);
    if end.is_some_and(|i| line[i..].starts_with('=')) {
        // The name of a parameter.
        head.pop();
    }
    let mut first = words(line).into_iter().skip(1).take(2);
    voltage || head.iter().skip(1).any(|w| is(w)) || first.any(|w| is(&w))
}

/// `line` is ASCII, or refused.
fn allowed(line: &str, analyses: bool) -> bool {
    // A "\\" at the end joins lines, a quoted text can be put in place of a word later, and "]" adds a parameter to
    // the XSPICE model that ngspice makes of a POLY.
    let odd = |c: char| !(c == '\t' || c == ' ' || c.is_ascii_graphic()) || "\\\"`[]".contains(c);
    let lower = line.to_ascii_lowercase();
    let (word, rest) = lower.split_once([' ', '\t']).unwrap_or((&lower, ""));
    if line.contains(odd) || !no_file(&lower, word) || temper(&lower) {
        return false;
    }
    match word {
        ".model" => model(rest),
        ".options" | ".option" => options(rest),
        ".global" => rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " \t_$.+-".contains(c)),
        w if w.starts_with('.') => DEFINITIONS.contains(&w) || (analyses && ANALYSES.contains(&w)),
        // a: XSPICE, n: OSDI, u: digital parts of PSpice, which become XSPICE devices.
        w => w.starts_with(|c: char| c.is_ascii_lowercase() && !"anu".contains(c)),
    }
}
/// "name type(...)" or "name ako:other type(...)".
fn model(rest: &str) -> bool {
    let mut words = rest.split_ascii_whitespace();
    let plain = |w: &&str| !w.contains(|c| "(){}[]=,'%".contains(c));
    let name = words.next().filter(plain);
    let mut kind = words.next();
    if kind.is_some_and(|k| k.starts_with("ako:")) {
        kind = kind.filter(plain).and_then(|_| words.next());
    }
    let kind = kind.and_then(|k| k.split('(').next());
    name.is_some() && kind.is_some_and(|k| MODELS.contains(&k))
}
fn options(rest: &str) -> bool {
    let rest = rest.replace('=', " = ").replace(',', " ");
    let mut value = false;
    let mut seen = false;
    rest.split_ascii_whitespace().all(|w| {
        if w == "=" {
            value = seen;
            return std::mem::take(&mut seen);
        }
        if std::mem::take(&mut value) {
            return w
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c));
        }
        seen = true;
        OPTIONS.contains(&w)
    })
}
