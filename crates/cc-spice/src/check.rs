//! What may be in a deck. An allow-list: ngspice has devices that load a library or read a file (XSPICE, OSDI) and
//! dot cards that run commands, so what is not known to be harmless is refused.

const MODELS: [&str; 24] = [
    "r", "c", "l", "d", "npn", "pnp", "lpnp", "njf", "pjf", "nmf", "pmf", "nhfet", "phfet", "nmos",
    "pmos", "vdmos", "vdmosn", "vdmosp", "sw", "csw", "vswitch", "iswitch", "ltra", "txl",
];
const DEFINITIONS: [&str; 11] = [
    ".subckt", ".ends", ".param", ".params", ".func", ".model", ".ic", ".nodeset", ".temp",
    ".options", ".option",
];
const ANALYSES: [&str; 4] = [".op", ".tran", ".ac", ".dc"];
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
    let lines = logical(text);
    match lines.iter().find(|l| !allowed(l, analyses)) {
        Some(l) => Err(format!("Deck has a line that is not allowed: {l}")),
        None => Ok(lines),
    }
}

/// `line` comes from [`logical`].
pub(crate) fn allowed(line: &str, analyses: bool) -> bool {
    // A "\\" at the end joins lines, a quoted text can be put in place of a word later, and "]" adds a parameter to
    // the XSPICE model that ngspice makes of a POLY.
    let odd = |c: char| !(c == '\t' || c == ' ' || c.is_ascii_graphic()) || "\\\"`[]".contains(c);
    let lower = line.to_ascii_lowercase();
    let mut names = lower.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    if line.contains(odd) || names.any(|w| w.ends_with("file")) {
        return false;
    }
    let (word, rest) = lower.split_once([' ', '\t']).unwrap_or((&lower, ""));
    match word {
        ".model" => model(rest),
        ".options" | ".option" => options(rest),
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
