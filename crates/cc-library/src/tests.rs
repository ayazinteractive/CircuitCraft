use super::*;
use std::time::Instant;

/// A new, empty folder of its own.
pub(crate) fn folder(name: &str) -> PathBuf {
    let name = format!("cc-library-{name}-{}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn symbol(name: &str, more: &str) -> String {
    format!(
        r#"(symbol "{name}" (property "Reference" "U") (property "Value" "{name}") {more}
 (symbol "{name}_1_1" (pin input line (at 0 0 0) (length 1) (name "A") (number "1"))
  (pin input line (at 0 5.08 0) (length 1) (name "B") (number "2"))))"#
    )
}
fn pads(n: usize) -> String {
    let pad = |i| format!(r#"(pad "{i}" smd rect (at {i} 0) (size 0.5 0.5) (layers "F.Cu"))"#);
    let pads: String = (1..=n).map(pad).collect();
    format!(r#"(footprint "x" {pads})"#)
}
/// A small library: (its folders, the folder to delete).
fn sample(name: &str) -> (Folders, PathBuf) {
    let dir = folder(name);
    let lib = dir.join("Pkg.pretty");
    std::fs::create_dir(&lib).unwrap();
    for (n, k) in [("SOT-2_A", 2), ("SOT-2_B", 2), ("SOT-3", 3), ("Own", 2)] {
        std::fs::write(lib.join(format!("{n}.kicad_mod")), pads(k)).unwrap();
    }
    let more = r#"(property "ki_fp_filters" "sot?2* Pkg:SOT-3") (property "Footprint" "Pkg:Own")
 (property "Description" "Fast amplifier") (property "ki_keywords" "opamp")"#;
    let child = r#"(symbol "Zeta" (extends "AMP1") (property "Value" "Zeta") (property "Footprint" "Pkg:Gone"))"#;
    let text = [
        "(kicad_symbol_lib",
        &symbol("AMP1", more),
        &symbol("AMP10", ""),
        child,
        ")",
    ];
    std::fs::write(dir.join("Lib.kicad_sym"), text.join("\n")).unwrap();
    let folders = Folders {
        symbols: vec![dir.clone()],
        footprints: vec![dir.clone()],
    };
    (folders, dir)
}
/// Without the parts that come with the program.
fn ids(v: Vec<&Entry>) -> Vec<&str> {
    let all = v.into_iter().map(|e| e.id.as_str());
    all.filter(|id| !is_own(id)).collect()
}
fn count(x: &Index) -> (usize, usize) {
    let own = own_parts();
    let (parts, prints) = (own.entries.len(), own.footprints.len());
    (x.entries.len() - parts, x.footprints.len() - prints)
}
#[test]
fn searches_and_loads_parts() {
    let (folders, dir) = sample("search");
    let x = Index::open(&folders, &dir.join("cache"), &Cancel::default()).unwrap();
    assert_eq!(ids(x.search("amp1", 9)), ["Lib:AMP1", "Lib:AMP10"]);
    assert_eq!(ids(x.search("AMP1 fast", 9)), ["Lib:AMP1"]);
    assert_eq!(ids(x.search("lib:amp1", 1)), ["Lib:AMP1"]);
    // Zeta inherits the description; its name does not match, so it is last.
    assert_eq!(ids(x.search("amplifier", 99)), ["Lib:AMP1", "Lib:Zeta"]);
    assert!(x.search("amp1 nothing", 9).is_empty());
    assert_eq!(
        (ids(x.search("", 999)).len(), x.search("", 2).len()),
        (3, 2)
    );
    let found = x.search_footprints("sot 3", 99);
    assert!(found.contains(&"Pkg:SOT-3") && !found.contains(&"Pkg:SOT-2_A"));
    // SOT-3 matches a filter but has three pads.
    let want = ["Pkg:Own", "Pkg:SOT-2_A", "Pkg:SOT-2_B"];
    assert_eq!(x.footprints_for("Lib:AMP1"), want);

    let p = x.part("Lib:Zeta", None).unwrap();
    assert_eq!((p.pins.len(), p.footprint.is_none()), (2, true));
    assert_eq!(p.fields["description"], "Fast amplifier");
    assert_eq!(
        (p.fields["value"].as_str(), p.fields["library"].as_str()),
        ("Zeta", "Lib:Zeta")
    );
    assert!(!p.fields.contains_key("footprint"));
    let p = x.part("Lib:AMP1", Some("Pkg:SOT-3")).unwrap();
    assert_eq!(p.footprint.unwrap().pads.len(), 3);
    assert_eq!(p.fields["footprint"], "Pkg:SOT-3");
    let own = x.part("Lib:AMP1", None).unwrap().footprint.unwrap();
    assert_eq!(own.name, "Pkg:Own");
    assert!(x.part("Lib:AMP1", Some("Pkg:Gone")).is_err());
    assert!(x.part("Lib:Nope", None).is_err());
    assert!(x.footprint("Pkg:../Pkg.pretty/Own").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn the_cache_follows_the_files() {
    let (folders, dir) = sample("cache");
    let cache = dir.join("sub/cache");
    let open = || Index::open(&folders, &cache, &Cancel::default()).unwrap();
    assert_eq!(count(&open()).0, 3);
    // An entry that only the cache can know shows where the second index came from.
    let text = std::fs::read_to_string(&cache).unwrap();
    std::fs::write(&cache, text.replace("Fast amplifier", "From cache")).unwrap();
    assert_eq!(open().entry("Lib:AMP1").unwrap().description, "From cache");
    std::fs::write(dir.join("Pkg.pretty/New.kicad_mod"), pads(1)).unwrap();
    let text = format!("(kicad_symbol_lib {})", symbol("ONE", ""));
    std::fs::write(dir.join("Lib.kicad_sym"), text).unwrap();
    std::fs::write(dir.join("Bad.kicad_sym"), "(oops").unwrap();
    let x = open();
    assert_eq!(count(&x), (1, 5));
    assert_eq!(x.problems.len(), 1, "{:?}", x.problems);
    std::fs::write(&cache, "{broken").unwrap();
    assert_eq!(count(&open()).0, 1);
    let stop = Cancel::default();
    stop.cancel();
    std::fs::remove_file(&cache).unwrap();
    assert!(Index::open(&folders, &cache, &stop).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn wildcards() {
    let is = |p: &str, t: &str| {
        let c = |s: &str| s.chars().collect::<Vec<_>>();
        matches(&c(p), &c(t))
    };
    assert!(is("soic*3.9x4.9mm*p1.27mm*", "soic-8_3.9x4.9mm_p1.27mm"));
    assert!(is("to-???*", "to-220-3") && is("*", "") && is("a*b*c", "aXbXbc"));
    assert!(!is("r_*", "cr_1") && !is("a?", "a") && !is("a*b", "abc"));
}
/// Prints the times; the limits are those of the brief and hold for release builds.
#[test]
fn the_installed_libraries_are_fast_enough() {
    let folders = Folders::detect();
    if folders.symbols.is_empty() {
        eprintln!("skipped: KiCad is not installed");
        return;
    }
    let dir = folder("speed");
    let cache = dir.join("cache.json");
    let mut times = Vec::new();
    let mut time = |what: &'static str, limit: f64, f: &mut dyn FnMut()| {
        let from = Instant::now();
        f();
        times.push((what, from.elapsed().as_secs_f64() * 1e3, limit));
    };
    let mut x = Index::default();
    let mut open = || x = Index::open(&folders, &cache, &Cancel::default()).unwrap();
    time("first build", 3000.0, &mut open);
    time("from cache", 150.0, &mut open);
    for q in ["lm358", "resistor", "stm32 lqfp 64", "zzz", "", "a e"] {
        time("search", 10.0, &mut || {
            x.search(q, 100);
        });
    }
    time("footprint search", 50.0, &mut || {
        x.search_footprints("soic 8", 100);
    });
    time("footprints of LM358", 500.0, &mut || {
        assert!(!x.footprints_for("Amplifier_Operational:LM358").is_empty());
    });
    time("footprints of a connector", 500.0, &mut || {
        x.footprints_for("Connector_Generic:Conn_01x04");
    });
    time("largest part", 500.0, &mut || {
        x.part("MCU_ST_STM32H7:STM32H743ZITx", None).unwrap();
    });
    println!(
        "{} symbols, {} footprints, {} problems",
        x.entries.len(),
        x.footprints.len(),
        x.problems.len()
    );
    for (what, ms, limit) in times {
        println!("{what}: {ms:.1} ms (limit {limit})");
        assert!(cfg!(debug_assertions) || ms < limit, "{what}: {ms} ms");
    }
    let first = ids(x.search("lm358", 9))[0];
    assert_eq!(first, "Amplifier_Operational:LM358");
    assert_eq!(x.search("Device:R", 1)[0].id, "Device:R");
    std::fs::remove_dir_all(dir).unwrap();
}
