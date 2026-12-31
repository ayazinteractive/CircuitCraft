use super::*;
use crate::Session;
use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

const KICAD: &str = "/Applications/KiCad/KiCad.app/Contents";
/// `None` with a note when KiCad is not installed.
fn cli(args: &[&str]) -> Option<()> {
    let program = format!("{KICAD}/MacOS/kicad-cli");
    if !Path::new(&program).exists() {
        eprintln!("skipped: no kicad-cli");
        return None;
    }
    let out = Command::new(program).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {text}");
    Some(())
}
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-import-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../cc-kicad/src/tests")
}
fn open(path: &Path) -> (Session, Value) {
    let mut s = Session::new(Project::default());
    let out = s
        .execute("project.import_kicad", &json!({"path": path}))
        .unwrap();
    (s, out)
}
type Groups = BTreeSet<BTreeSet<String>>;
/// Which pins KiCad joins.
fn kicad_nets(path: &Path) -> Option<Groups> {
    let out = scratch("net").join(format!("{}.net", path.file_stem()?.to_str()?));
    cli(&[
        "sch",
        "export",
        "netlist",
        "-o",
        out.to_str()?,
        path.to_str()?,
    ])?;
    let text = std::fs::read_to_string(out).unwrap();
    let nets = text.split_once("(nets").map_or("", |x| x.1);
    let word = |s: &str, key: &str| {
        let s = s.split_once(&format!("({key} \""))?.1;
        Some(s.split('"').next()?.to_string())
    };
    let net = |s: &str| -> BTreeSet<String> {
        let nodes = s.split("(node").skip(1);
        nodes
            .map(|n| format!("{}.{}", word(n, "ref").unwrap(), word(n, "pin").unwrap()))
            .collect()
    };
    Some(
        nets.split("(net\n")
            .skip(1)
            .map(net)
            .filter(|n| !n.is_empty())
            .collect(),
    )
}
fn our_nets(p: &Project) -> Groups {
    let symbols: BTreeMap<_, _> = p.sheets.values().flat_map(|s| &s.symbols).collect();
    let pins = |n: cc_net::Net| -> BTreeSet<String> {
        let all = n.pins.iter().map(|(_, r)| (symbols[&r.symbol], &r.pin));
        let real = all.filter(|(y, _)| !y.designator.starts_with('#'));
        real.map(|(y, pin)| format!("{}.{pin}", y.designator))
            .collect()
    };
    cc_net::extract(p)
        .0
        .into_iter()
        .map(pins)
        .filter(|n| !n.is_empty())
        .collect()
}
/// Every file with this extension below a folder.
fn files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            out.extend(files(&path, extension));
        } else if path.extension().is_some_and(|x| x == extension) {
            out.push(path);
        }
    }
    out.sort();
    out
}
#[test]
fn nets_match_kicad() {
    // Written by hand and checked with KiCad 10; "<name>.nets" holds what it found.
    let dir = fixtures().join("import");
    let mut count = 0;
    for path in files(&dir, "nets") {
        let text = std::fs::read_to_string(&path).unwrap();
        let line = |l: &str| l.split(' ').map(String::from).collect::<BTreeSet<_>>();
        let want: Groups = text.lines().map(line).collect();
        let sheet = path.with_extension("kicad_sch");
        let (s, reply) = open(&sheet);
        let ours = our_nets(s.project());
        let only = |a: &Groups, b: &Groups| a.difference(b).cloned().collect::<Vec<_>>();
        let diff = (only(&want, &ours), only(&ours, &want));
        assert_eq!(diff, (vec![], vec![]), "{} {reply}", path.display());
        if let Some(now) = kicad_nets(&sheet) {
            assert_eq!(
                now,
                want,
                "KiCad finds other nets than before in {}",
                path.display()
            );
        }
        saves(s.project());
        count += 1;
    }
    assert_eq!(count, 4);
}
/// A project from outside must open again after it is saved.
fn saves(p: &Project) {
    let dir = scratch(&format!("save-{:?}", std::thread::current().id()));
    io::save(p, &dir).unwrap();
    let back = io::load(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((&back.sheets, &back.parts), (&p.sheets, &p.parts));
}
#[test]
fn installed_templates_come_back_the_same() {
    let dir = Path::new(KICAD).join("SharedSupport/template");
    let mut all = files(&dir, "kicad_pro");
    all.retain(|f| f.with_extension("kicad_pcb").exists());
    if cfg!(debug_assertions) {
        all = all.into_iter().step_by(5).collect();
    }
    let mut total = (0, 0, 0);
    for path in &all {
        let sheet = path.with_extension("kicad_sch");
        let (Some(theirs), (mut s, _)) = (kicad_nets(&sheet), open(path)) else {
            return;
        };
        assert_eq!(our_nets(s.project()), theirs, "{}", path.display());
        saves(s.project());
        let changes = s
            .execute("board.update_from_schematic", &json!({}))
            .unwrap();
        println!("{} {changes}", path.display());
        let (a, b, _) = round_trip(&path.with_extension("kicad_pcb"));
        let (before, mut after) = (drc(&a).unwrap(), drc(&b).unwrap());
        // Designators stand where this program puts them.
        let silk = |d: &BTreeMap<String, usize>| d.get("silk_edge_clearance").copied();
        after.remove("silk_edge_clearance");
        after.extend(silk(&before).map(|n| ("silk_edge_clearance".to_string(), n)));
        assert_eq!(before, after, "{}", path.display());
        total.0 += theirs.len();
        total.1 += theirs.iter().map(BTreeSet::len).sum::<usize>();
        total.2 += before.values().sum::<usize>();
    }
    println!(
        "{} projects, {} nets, {} pins, {} findings of the rule check",
        all.len(),
        total.0,
        total.1,
        total.2
    );
}
/// Violations by type; `None` without KiCad.
fn drc(board: &Path) -> Option<BTreeMap<String, usize>> {
    let out = board.with_extension("json");
    cli(&[
        "pcb",
        "drc",
        "--format",
        "json",
        "--severity-all",
        "-o",
        out.to_str()?,
        board.to_str()?,
    ])?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
    let mut count = BTreeMap::new();
    for key in ["violations", "unconnected_items"] {
        for x in v[key].as_array().unwrap() {
            *count
                .entry(x["type"].as_str().unwrap().to_string())
                .or_default() += 1;
        }
    }
    Some(count)
}
/// The board before and after a trip through the model, in a folder of its own.
fn round_trip(path: &Path) -> (PathBuf, PathBuf, Value) {
    let dir = scratch("board");
    let name = path.file_stem().unwrap().to_str().unwrap();
    let (a, b) = (
        dir.join(format!("{name}-a.kicad_pcb")),
        dir.join(format!("{name}-b.kicad_pcb")),
    );
    std::fs::copy(path, &a).unwrap();
    let rules = path.with_extension("kicad_pro");
    if rules.exists() {
        std::fs::copy(&rules, a.with_extension("kicad_pro")).unwrap();
        std::fs::copy(&rules, b.with_extension("kicad_pro")).unwrap();
    }
    let (s, reply) = open(path);
    std::fs::write(&b, cc_kicad::write_pcb(s.project()).unwrap()).unwrap();
    (a, b, reply)
}
#[test]
fn teardrops_may_overlap() {
    let zone = |x: f64, priority| Zone {
        net: Some(NetName("in".into())),
        layers: vec![F_CU],
        outline: vec![
            Pt::mm(x, 20.0),
            Pt::mm(x + 4.0, 20.0),
            Pt::mm(x + 2.0, 24.0),
        ],
        priority,
        keepout: false,
        fill: BTreeMap::new(),
        filled_at: None,
    };
    let found = |priority| {
        let mut p = samples::divider();
        let b = p.board.as_mut().unwrap();
        b.zones = BTreeMap::from([
            (ZoneId(1), zone(10.0, priority)),
            (ZoneId(2), zone(12.0, priority)),
        ]);
        let path = scratch("teardrop").join(format!("{priority}.kicad_pcb"));
        std::fs::write(&path, cc_kicad::write_pcb(&p).unwrap()).unwrap();
        drc(&path).map(|d| d.get("zones_intersect").copied().unwrap_or(0))
    };
    // As plain zones they are an error, so the check does see them.
    let (Some(plain), Some(drops)) = (found(0), found(cc_drc::TEARDROP)) else {
        return;
    };
    assert_eq!((plain, drops), (1, 0));
}
#[test]
fn units_stay_where_they_were_drawn() {
    let (mut s, reply) = open(&fixtures().join("import/e.kicad_sch"));
    let p = s.project().clone();
    let place = |d: &str| -> Vec<(u8, SheetId, Pt)> {
        let on = p
            .sheets
            .iter()
            .flat_map(|(k, s)| s.symbols.values().map(move |y| (*k, y)));
        let own = on.filter(|(_, y)| y.designator == d);
        let mut out: Vec<_> = own.map(|(k, y)| (y.unit, k, y.at)).collect();
        out.sort();
        out
    };
    let u1 = place("U1");
    assert_eq!(
        u1.iter().map(|x| x.0).collect::<Vec<_>>(),
        [1, 2, 3],
        "{reply}"
    );
    assert_eq!(
        (u1[1].2, u1[2].2),
        (Pt::mm(101.6, 152.4), Pt::mm(152.4, 152.4))
    );
    let u2 = place("U2");
    assert!(u2.iter().any(|x| x.1 != u2[0].1), "on two sheets: {u2:?}");
    let moved = reply["warnings"].to_string();
    assert!(!moved.contains("moved"), "{moved}");
    // Both are one component each.
    let v = s
        .execute("board.update_from_schematic", &json!({}))
        .unwrap();
    let ids: BTreeSet<_> = p
        .symbols()
        .filter(|x| x.1.designator == "U2")
        .map(|x| p.leads()[&x.0])
        .collect();
    assert_eq!(ids.len(), 1, "{v}");
}
/// A sheet with the installed LM358 whose units A and B stand at the two places, and more items.
fn two_units(dir: &Path, more: &str) -> Option<PathBuf> {
    let library = Path::new(KICAD).join("SharedSupport/symbols/Amplifier_Operational.kicad_sym");
    let Ok(text) = std::fs::read_to_string(library) else {
        eprintln!("skipped: no KiCad symbols");
        return None;
    };
    // The entries stand one tab deep; LM358 is an alias of LM2904.
    let entry = |name: &str| {
        let start = text.find(&format!("\t(symbol \"{name}\"")).unwrap();
        let end = start + text[start..].find("\n\t)\n").unwrap() + 3;
        text[start..end].to_string()
    };
    let own = entry("LM2904").replacen("\"LM2904\"", "\"Amplifier_Operational:LM2904\"", 1);
    let unit = |n: u8, y: f64| {
        format!(
            r#"(symbol (lib_id "Amplifier_Operational:LM2904") (at 101.6 {y} 0) (unit {n}) (uuid u{n}) (property "Reference" "U1" (at 0 0 0)) (property "Value" "LM2904" (at 0 0 0))
 (instances (project "a" (path "/aa" (reference "U1") (unit {n})))))"#
        )
    };
    let path = dir.join("a.kicad_sch");
    let sheet = format!(
        "(kicad_sch (version 20240101) (uuid aa) (paper \"A4\") (lib_symbols {own}) {} {} {more})",
        unit(1, 50.8),
        unit(2, 101.6)
    );
    std::fs::write(&path, sheet).unwrap();
    Some(path)
}
#[test]
fn wires_follow_the_unit_they_end_on() {
    let dir = scratch("unit");
    // The output of unit B; unit A has its own at the same place of the symbol.
    let wire = "(wire (pts (xy 109.22 101.6) (xy 120.65 101.6)) (uuid w)) (label \"OUT\" (at 120.65 101.6 0) (uuid l))";
    let Some(path) = two_units(&dir, wire) else {
        return;
    };
    let (mut s, reply) = open(&path);
    std::fs::remove_dir_all(dir).unwrap();
    let joined = |p: &Project| {
        let nets = cc_net::extract(p).0;
        let out = nets.into_iter().find(|n| n.name.0 == "OUT").unwrap();
        out.pins.into_iter().map(|p| p.1.pin).collect::<Vec<_>>()
    };
    assert_eq!(joined(s.project()), ["7"], "{reply}");
    let p = s.project().clone();
    let (id, y) = p.symbols().find(|x| x.1.unit == 2).unwrap();
    let to = y.at + Pt::mm(0.0, 5.08);
    s.execute("schematic.move", &json!({"id": id, "to": to}))
        .unwrap();
    assert_eq!(joined(s.project()), ["7"]);
}
#[test]
fn nets_that_are_not_named_are_counted() {
    let dir = scratch("names");
    let path = dir.join("a.kicad_sch");
    let line = |i: i32| {
        let y = 20.32 + 5.08 * f64::from(i);
        format!(
            "(wire (pts (xy 50.8 {y}) (xy 76.2 {y})) (uuid w{i})) (label \"A{i}\" (at 50.8 {y} 0) (uuid a{i})) (label \"B{i}\" (at 76.2 {y} 0) (uuid b{i}))"
        )
    };
    let warnings = |n: i32| {
        let lines: String = (0..n).map(line).collect();
        std::fs::write(
            &path,
            format!("(kicad_sch (version 20240101) (uuid aa) {lines})"),
        )
        .unwrap();
        let all = open(&path).1["warnings"].clone();
        let all = all.as_array().unwrap().iter();
        all.map(|w| w.as_str().unwrap().to_string())
            .filter(|w| w.contains("more than one name"))
            .collect::<Vec<_>>()
    };
    assert_eq!(warnings(20).len(), 20);
    let many = warnings(30);
    assert!(
        many.len() == 21 && many[20].starts_with("10 more nets"),
        "{many:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
