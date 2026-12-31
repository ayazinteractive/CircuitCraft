//! Opens a KiCad project: schematic, board and the rules of the project file.
use crate::sexp::S;
use crate::{dru, pcb, sch};
use cc_model::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// What the importer needs from outside.
pub struct Host<'a> {
    /// The text of a file, `None` if it does not exist.
    pub read: &'a dyn Fn(&Path) -> Result<Option<String>, String>,
    /// A library footprint by "Library:Name".
    pub footprint: &'a dyn Fn(&str) -> Option<Footprint>,
    /// The nets as `cc_net` finds them, which this crate cannot see.
    pub nets: &'a dyn Fn(&Project) -> Vec<NetPins>,
}
pub struct NetPins {
    pub name: String,
    /// The name was made up: neither a label nor a power symbol gave it.
    pub automatic: bool,
    pub pins: Vec<(SymbolId, String)>,
    pub wires: Vec<WireId>,
}
#[derive(Debug)]
pub struct Import {
    pub project: Project,
    /// Everything that was left out or changed, each kind once with a count and an example.
    pub warnings: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Log(BTreeMap<String, (usize, String)>);
impl Log {
    pub fn note(&mut self, what: &str, whom: &str) {
        let short = |s: &str| s.chars().take(200).collect::<String>().replace('\n', " ");
        // Hostile files could make a kind of warning for every item.
        let what = if self.0.len() < 200 {
            short(what)
        } else {
            "more warnings".into()
        };
        self.0.entry(what).or_insert_with(|| (0, short(whom))).0 += 1;
    }
    /// Notes every entry of `s` that is not in `known`.
    pub fn rest(&mut self, kind: &str, s: &S, known: &[&str], whom: &str) {
        for i in s.items().iter().skip(1) {
            if !i.head().is_empty() && !known.contains(&i.head()) {
                self.note(
                    &format!("{kind} setting ({}) is not imported", i.head()),
                    whom,
                );
            }
        }
    }
    fn lines(self) -> Vec<String> {
        let line = |(what, (n, whom)): (String, (usize, String))| match (n, whom.as_str()) {
            (1, "") => what,
            (1, w) => format!("{what}: {w}"),
            (n, "") => format!("{what} ({n} times)"),
            (n, w) => format!("{what} ({n} times, first: {w})"),
        };
        self.0.into_iter().map(line).collect()
    }
}
/// Names are stored with "{slash}" and the like for characters that KiCad gives a meaning.
pub fn clean(name: &str) -> String {
    if !name.contains('{') {
        return name.into();
    }
    let marks = [
        ("{slash}", "/"),
        ("{backslash}", "\\"),
        ("{dblquote}", "\""),
        ("{quote}", "'"),
        ("{lt}", "<"),
        ("{gt}", ">"),
        ("{colon}", ":"),
        ("{bar}", "|"),
        ("{space}", " "),
        ("{tab}", " "),
        ("{return}", " "),
        ("{brace}", "{"),
    ];
    let all = marks.iter();
    all.fold(name.to_string(), |n, (from, to)| n.replace(from, to))
}
/// The opposite of `clean` for the name of a symbol: KiCad reads no library that has one of these characters in it.
pub fn escape(name: &str) -> String {
    let mark = |c| match c {
        '{' => "{brace}",
        '/' => "{slash}",
        '\\' => "{backslash}",
        '"' => "{dblquote}",
        '<' => "{lt}",
        '>' => "{gt}",
        ':' => "{colon}",
        _ => "",
    };
    let mut out = String::new();
    for c in name.chars() {
        match mark(c) {
            "" => out.push(c),
            m => out += m,
        }
    }
    out
}
/// Replaces the text variables of the project; what KiCad works out itself stays as written.
pub(crate) fn expand(s: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((head, tail)) = rest.split_once("${") {
        out.push_str(head);
        match tail.split_once('}') {
            Some((name, after)) if vars.contains_key(name) => {
                out.push_str(&vars[name]);
                rest = after;
            }
            _ => {
                out.push_str("${");
                rest = tail;
            }
        }
    }
    out + rest
}

/// Opens a `.kicad_pro` with its schematic and board, or one `.kicad_sch` or `.kicad_pcb` alone.
pub fn import(path: &Path, host: &Host) -> Result<Import, String> {
    let kind = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if !matches!(kind, "kicad_pro" | "kicad_sch" | "kicad_pcb") {
        return Err("choose a .kicad_pro, .kicad_sch or .kicad_pcb file".into());
    }
    let mut log = Log::default();
    let read = |extension: &str| (host.read)(&path.with_extension(extension));
    let settings = match read("kicad_pro") {
        Ok(Some(t)) => match serde_json::from_str::<Value>(&t) {
            Ok(v) => v,
            Err(e) if kind == "kicad_pro" => return Err(format!("{}: {e}", path.display())),
            Err(e) => {
                log.note(
                    "project file cannot be read, its rules are missing",
                    &e.to_string(),
                );
                Value::Null
            }
        },
        Ok(None) if kind == "kicad_pro" => {
            return Err(format!("{} does not exist", path.display()));
        }
        Ok(None) => {
            log.note(
                "no project file beside it, net classes and rules are missing",
                "",
            );
            Value::Null
        }
        Err(e) if kind == "kicad_pro" => return Err(e),
        Err(e) => {
            log.note("project file cannot be read, its rules are missing", &e);
            Value::Null
        }
    };
    let vars: BTreeMap<String, String> = settings["text_variables"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect();
    let board_text = if kind == "kicad_sch" {
        None
    } else {
        read("kicad_pcb")?
    };
    let mut board = match &board_text {
        Some(t) => Some(pcb::read(t, &vars, &mut log)?),
        None => None,
    };
    let sheet = path.with_extension("kicad_sch");
    let files = if kind != "kicad_pcb" && (kind == "kicad_sch" || (host.read)(&sheet)?.is_some()) {
        sch::load(&sheet, host, &mut log)?
    } else {
        Vec::new()
    };
    if kind == "kicad_pcb" && board.is_none() {
        return Err(format!("{} does not exist", path.display()));
    }
    if board.is_none() && files.is_empty() {
        return Err("the project has neither a schematic nor a board".into());
    }
    let mut project = Project::default();
    let mut symbols = HashMap::new();
    let mut flags = Vec::new();
    if files.is_empty() {
        let root = SheetId::new();
        let sheet = Sheet {
            name: "Main".into(),
            ..Sheet::default()
        };
        project = Project {
            format: io::FORMAT,
            root,
            sheets: BTreeMap::from([(root, sheet)]),
            ..project
        };
    } else {
        let placed = board.iter().flat_map(|b| {
            let link = b.links.iter();
            link.filter_map(|(id, path)| Some((path.as_str(), b.board.footprints.get(id)?)))
        });
        let mut known = sch::OnBoard {
            by_path: HashMap::new(),
            by_name: HashMap::new(),
        };
        for (path, f) in placed {
            known.by_path.entry(path).or_insert(&f.footprint);
            known.by_name.entry(&f.designator).or_insert(&f.footprint);
        }
        let read = sch::read(&files, host, &vars, &known, &mut log)?;
        (project, symbols, flags) = (read.project, read.symbols, read.flags);
        log.note("in the schematic, colors, line styles, fonts and the places of field texts are not kept", "");
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled");
    project.name = stem.into();
    let nets = (host.nets)(&project);
    let mut raw: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(b) = &mut board {
        if project.info.is_empty() {
            project.info = std::mem::take(&mut b.info);
        }
        link(b, &project, &symbols, &mut log);
        not_fitted(b, &mut project, &mut log);
        if !files.is_empty() {
            raw = rename(&mut b.board, &nets, &mut log);
        }
        log.note(
            "on the board, fonts, line styles, and the places of designators and values are not kept",
            "",
        );
    }
    let areas = board.as_mut().map(|b| std::mem::take(&mut b.areas));
    let areas = areas.unwrap_or_default();
    project.board = board.map(|b| b.board);
    let names = rules(&mut project, &settings, &nets, &raw, &flags, &mut log);
    let used = match read("kicad_dru") {
        Ok(Some(t)) => dru::read_rules(&t, &mut project, &areas, &names, &mut log),
        Ok(None) => BTreeSet::new(),
        Err(e) => {
            log.note("custom rules (.kicad_dru) cannot be read", &e);
            BTreeSet::new()
        }
    };
    if let Some(b) = &mut project.board {
        let left = areas.into_iter().enumerate();
        for (_, a) in left.filter(|(i, a)| a.free && !used.contains(i)) {
            pcb::unused_area(b, a.ring, &mut log);
        }
    }
    for other in ["kicad_pcb", "kicad_sch"] {
        if kind != "kicad_pro" && kind != other && read(other).is_ok_and(|t| t.is_some()) {
            log.note(
                "not opened; open the .kicad_pro file for both",
                &format!("{stem}.{other}"),
            );
        }
    }
    Ok(Import {
        project,
        warnings: log.lines(),
    })
}

/// Ties footprints to symbols: by the ids KiCad stores, then by designator.
fn link(b: &mut pcb::Read, p: &Project, symbols: &HashMap<String, SymbolId>, log: &mut Log) {
    let mut used: HashSet<SymbolId> = HashSet::new();
    for (id, path) in &b.links {
        if let Some(f) = b.board.footprints.get_mut(id)
            && let Some(s) = symbols.get(path)
        {
            if used.insert(*s) {
                f.symbol = Some(*s);
                f.value.clear();
            } else {
                log.note(
                    "second footprint of the same symbol, not linked",
                    &f.designator,
                );
            }
        }
    }
    let mut names: HashMap<&str, SymbolId> = HashMap::new();
    let leads = p.leads();
    for (id, y) in p.sheets.values().flat_map(|s| &s.symbols) {
        if leads.get(id) == Some(id) && !used.contains(id) && !y.designator.starts_with('#') {
            names.insert(&y.designator, *id);
        }
    }
    let schematic = p.sheets.values().any(|s| !s.symbols.is_empty());
    for f in b
        .board
        .footprints
        .values_mut()
        .filter(|f| f.symbol.is_none())
    {
        f.symbol = names.remove(f.designator.as_str());
        // A mounting hole or a logo has no symbol on purpose.
        if schematic && f.symbol.is_none() && f.nets.values().any(|n| !n.0.is_empty()) {
            log.note("footprint has no symbol in the schematic", &f.designator);
        }
    }
}

/// "Not fitted" is kept on the symbol; a part without one keeps it itself.
fn not_fitted(b: &mut pcb::Read, p: &mut Project, log: &mut Log) {
    for id in &b.absent {
        let Some(f) = b.board.footprints.get_mut(id) else {
            continue;
        };
        let mut all = p.sheets.values_mut().flat_map(|s| &mut s.symbols);
        match all.find(|(id, _)| Some(**id) == f.symbol) {
            None => f.not_fitted = true,
            Some((_, y)) if y.fields.get("dnp").is_some_and(|v| v == "yes") => {}
            Some((_, y)) => {
                y.fields.insert("dnp".into(), "yes".into());
                log.note(
                    "not fitted on the board but fitted in the schematic, taken as not fitted",
                    &f.designator,
                );
            }
        }
    }
}

/// Gives the nets of the board the names of the schematic. Returns the board's own names for each.
fn rename(b: &mut Board, nets: &[NetPins], log: &mut Log) -> BTreeMap<String, Vec<String>> {
    let mut net_of: HashMap<(SymbolId, &str), usize> = HashMap::new();
    for (i, n) in nets.iter().enumerate() {
        for (s, pin) in &n.pins {
            net_of.entry((*s, pin.as_str())).or_insert(i);
        }
    }
    let mut votes: BTreeMap<(&str, usize), usize> = BTreeMap::new();
    for f in b.footprints.values() {
        for (pad, raw) in &f.nets {
            if let Some(net) = f.symbol.and_then(|s| net_of.get(&(s, pad.as_str()))) {
                *votes.entry((raw.0.as_str(), *net)).or_default() += 1;
            }
        }
    }
    let mut order: Vec<_> = votes.iter().collect();
    order.sort_by_key(|((raw, net), n)| (std::cmp::Reverse(**n), *raw, *net));
    let mut to: HashMap<String, String> = HashMap::new();
    let mut taken: HashSet<usize> = HashSet::new();
    let mut changed: BTreeSet<&str> = BTreeSet::new();
    for ((raw, net), _) in order {
        if to.contains_key(*raw) || taken.contains(net) {
            changed.insert(raw);
            continue;
        }
        taken.insert(*net);
        to.insert(raw.to_string(), nets[*net].name.clone());
    }
    for raw in changed {
        log.note(
            "net differs between board and schematic, update the board",
            raw,
        );
    }
    let mut names: HashSet<String> = nets.iter().map(|n| n.name.clone()).collect();
    let mut new = |raw: &str| {
        // A net without pads: by its name, if the schematic has that and no other net of the board took it.
        let plain = match raw.strip_prefix('/').unwrap_or(raw) {
            "GND" => "0",
            n => n,
        };
        let at = nets.iter().position(|n| n.name == plain);
        if at.is_some_and(|i| taken.insert(i)) {
            return plain.to_string();
        }
        let mut name = raw.to_string();
        let mut k = 1;
        while !names.insert(name.clone()) {
            k += 1;
            name = format!("{raw}_{k}");
        }
        name
    };
    let mut fix = |n: &mut NetName| {
        if !n.0.is_empty() {
            let name = to.entry(n.0.clone()).or_insert_with(|| new(&n.0));
            n.0.clone_from(name);
        }
    };
    b.footprints
        .values_mut()
        .flat_map(|f| f.nets.values_mut())
        .for_each(&mut fix);
    b.tracks
        .values_mut()
        .filter_map(|t| t.net.as_mut())
        .for_each(&mut fix);
    b.vias
        .values_mut()
        .filter_map(|v| v.net.as_mut())
        .for_each(&mut fix);
    b.zones
        .values_mut()
        .filter_map(|z| z.net.as_mut())
        .for_each(&mut fix);
    // KiCad leaves a pin that is alone out of the board, the model gives it a net.
    for f in b.footprints.values_mut() {
        let Some(s) = f.symbol else { continue };
        for pad in &f.footprint.pads {
            if let Some(net) = net_of.get(&(s, pad.number.as_str())).map(|i| &nets[*i])
                && net.pins.len() == 1
                && !f.nets.contains_key(&pad.number)
            {
                f.nets.insert(pad.number.clone(), NetName(net.name.clone()));
            }
        }
    }
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (raw, name) in to {
        out.entry(name).or_default().push(raw);
    }
    out
}

/// `*` and `?` as in file names.
pub(crate) fn matches(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    // reach[i]: the pattern so far fits the first i characters.
    let mut reach = vec![false; t.len() + 1];
    reach[0] = true;
    for c in p {
        if c == '*' {
            let first = reach.iter().position(|r| *r).unwrap_or(reach.len());
            reach.iter_mut().skip(first).for_each(|r| *r = true);
        } else {
            for i in (0..t.len()).rev() {
                reach[i + 1] = reach[i] && (c == '?' || c == t[i]);
            }
            reach[0] = false;
        }
    }
    reach.last() == Some(&true)
}
/// Net classes and board rules of the project file. Returns every name each net goes by.
fn rules(
    p: &mut Project,
    settings: &Value,
    nets: &[NetPins],
    raw: &BTreeMap<String, Vec<String>>,
    flags: &[(SheetId, Pt, String)],
    log: &mut Log,
) -> BTreeMap<String, Vec<String>> {
    let mm = |v: &Value| v.as_f64().filter(|v| *v > 0.0 && *v < 1e4).map(Nm::mm);
    let board = &settings["board"]["design_settings"]["rules"];
    let least = |k: &str| mm(&board[k]);
    // Every name a net goes by: here, on the board and in KiCad's schematic.
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let on_board = p.board.iter().flat_map(|b| {
        let pads = b.footprints.values().flat_map(|f| f.nets.values());
        let tracks = b.tracks.values().filter_map(|t| t.net.as_ref());
        pads.chain(tracks)
            .chain(b.vias.values().filter_map(|v| v.net.as_ref()))
            .chain(b.zones.values().filter_map(|z| z.net.as_ref()))
            .map(|n| n.0.clone())
    });
    for n in nets
        .iter()
        .map(|n| n.name.clone())
        .chain(on_board)
        .filter(|n| !n.is_empty())
    {
        names.entry(n).or_default();
    }
    for (n, all) in &mut names {
        all.extend([n.clone(), format!("/{n}")]);
        all.extend(raw.get(n).into_iter().flatten().cloned());
        if n == "0" {
            all.push("GND".into());
        }
    }
    let mut members: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let net_settings = &settings["net_settings"];
    let given = net_settings["netclass_assignments"].as_object();
    for (net, class) in given.into_iter().flatten() {
        let list = class
            .as_array()
            .map_or(std::slice::from_ref(class), Vec::as_slice);
        for class in list.iter().filter_map(Value::as_str) {
            let hits = names.iter().filter(|(_, all)| all.contains(&clean(net)));
            members
                .entry(class.into())
                .or_default()
                .extend(hits.map(|h| h.0.clone()));
        }
    }
    for q in net_settings["netclass_patterns"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let (Some(pattern), Some(class)) = (q["pattern"].as_str(), q["netclass"].as_str()) else {
            continue;
        };
        let pattern = clean(pattern);
        if pattern.contains(['|', '(', '^', '$', '\\']) {
            log.note(
                "net class pattern looks like a regular expression; only * and ? are understood",
                &pattern,
            );
        }
        let hits = names
            .iter()
            .filter(|(_, all)| all.iter().any(|n| matches(&pattern, n)));
        members
            .entry(class.into())
            .or_default()
            .extend(hits.map(|h| h.0.clone()));
    }
    for (sheet, at, class) in flags {
        let wires = p.sheets.get(sheet).into_iter().flat_map(|s| &s.wires);
        let on = |w: &Wire| {
            w.path.contains(at)
                || w.path
                    .windows(2)
                    .any(|s| cc_geom::strictly_inside(*at, s[0], s[1]))
        };
        let hit = wires
            .filter(|(_, w)| on(w))
            .find_map(|(id, _)| nets.iter().find(|n| n.wires.contains(id)));
        match hit {
            Some(n) => {
                members
                    .entry(class.clone())
                    .or_default()
                    .insert(n.name.clone());
            }
            None => log.note("net class mark is not on a wire", class),
        }
    }
    let limits = |c: &Value, whole: bool| {
        let get = |k: &str| mm(&c[k]);
        let floor = |v: Option<Nm>, k| v.map(|v| least(k).map_or(v, |m| v.max(m)));
        // For the whole board one via size is both the usual and the smallest one here: vias the rules allow must not
        // become errors.
        let mut via = get("via_diameter").zip(get("via_drill"));
        if let (Some((size, drill)), Some(b), true) = (&mut via, &p.board, whole) {
            for v in b.vias.values() {
                let allowed = |v: Nm, k| least(k).is_none_or(|m| v >= m);
                if allowed(v.size, "min_via_diameter")
                    && allowed(v.drill, "min_through_hole_diameter")
                {
                    (*size, *drill) = ((*size).min(v.size), (*drill).min(v.drill));
                }
            }
        }
        if let Some((size, drill)) = &mut via {
            *drill = floor(Some(*drill), "min_through_hole_diameter").unwrap_or(*drill);
            let ring = least("min_via_annular_width").unwrap_or(Nm(1));
            *size = floor(Some(*size), "min_via_diameter").unwrap_or(*size);
            // Only where the board asks for a hole as large as the via.
            if *size <= *drill {
                *size = *drill + ring + ring;
            }
        }
        let width = get("track_width").map(|w| {
            let min = least("min_track_width").unwrap_or(Nm(1));
            (min, w.max(min), Nm::mm(100.0).max(min))
        });
        Limits {
            clearance: floor(get("clearance"), "min_clearance"),
            width,
            via,
            annular: None,
            pair_gap: get("diff_pair_gap"),
            length: None,
            mask: None,
        }
    };
    let mut classes = Vec::new();
    let mut base = None;
    for c in net_settings["classes"].as_array().into_iter().flatten() {
        let name = c["name"].as_str().unwrap_or("").to_string();
        if name == "Default" {
            base = Some(limits(c, true));
        } else if !name.is_empty() {
            classes.push((name, c));
        }
    }
    // The first one wins in both programs.
    classes.sort_by_key(|(_, c)| c["priority"].as_i64().unwrap_or(0));
    let mut had: HashSet<String> = HashSet::new();
    let mut made = Vec::new();
    for (name, c) in classes {
        let mut nets = members.remove(&name).unwrap_or_default();
        nets.retain(|n| {
            let new = had.insert(n.clone());
            if !new {
                log.note("net is in several classes, only the first counts", n);
            }
            new
        });
        made.push(NetClass {
            limits: limits(c, false),
            soft_width: c["track_width"].is_number(),
            soft_via: c["via_diameter"].is_number(),
            nets: nets.into_iter().map(NetName).collect(),
            name,
            vias: Default::default(),
        });
    }
    members.remove("Default");
    for (class, _) in members.iter().filter(|m| !m.1.is_empty()) {
        log.note("net class is used but not defined", class);
    }
    if let Some(mut limits) = base {
        limits.annular = least("min_via_annular_width");
        let rule = Rule {
            name: "Default".into(),
            scope: Scope::All,
            limits,
        };
        p.rules.insert(RuleId::new(), rule);
    }
    p.classes
        .extend(made.into_iter().map(|c| (ClassId::new(), c)));
    let kept = [
        "min_clearance",
        "min_track_width",
        "min_via_diameter",
        "min_via_annular_width",
        "min_through_hole_diameter",
    ];
    for (k, v) in board.as_object().into_iter().flatten() {
        if k.starts_with("min_")
            && !kept.contains(&k.as_str())
            && v.as_f64().is_some_and(|v| v > 0.0)
        {
            log.note("board limit is not imported", k);
        }
    }
    let ignored = settings["board"]["design_settings"]["drc_exclusions"].as_array();
    if ignored.is_some_and(|a| !a.is_empty()) {
        log.note(
            "excluded rule violations are not imported and will be reported again",
            "",
        );
    }
    names
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patterns_and_names() {
        assert!(matches("*SDA*", "/a/SDA1") && matches("/D?", "/D7") && matches("GND", "GND"));
        assert!(!matches("/D?", "/D10") && !matches("GND", "GNDA") && !matches("?", ""));
        assert_eq!(clean("A{slash}B~{X}"), "A/B~{X}");
        let vars = BTreeMap::from([("V".to_string(), "3".to_string())]);
        assert_eq!(expand("${V}.${W} ${", &vars), "3.${W} ${");
    }
}
