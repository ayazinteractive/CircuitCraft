use super::*;
use cc_engine::Session;
use egui::{Event as Input, Pos2, RawInput};

const SYMBOLS: &str = r##"(kicad_symbol_lib (version 20220914) (generator test)
 (symbol "OP1" (property "Reference" "U") (property "Value" "OP1") (property "Footprint" "Pack:SO-2")
  (property "Datasheet" "https://example.com/op1.pdf") (property "Description" "Dual operational amplifier")
  (property "ki_keywords" "dual opamp") (property "ki_fp_filters" "SO*")
  (symbol "OP1_1_1" (pin input line (at -5.08 0 0) (length 2.54) (name "IN") (number "1"))
   (pin output line (at 5.08 0 180) (length 2.54) (name "OUT") (number "2"))))
 (symbol "Conn" (property "Reference" "J") (property "Value" "Conn") (property "Footprint" "")
  (property "Datasheet" "") (property "Description" "Two pin connector")
  (symbol "Conn_1_1" (pin passive line (at -5.08 0 0) (length 2.54) (name "A") (number "1")))))"##;
const FOOTPRINT: &str = r#"(footprint "NAME" (layer "F.Cu")
 (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu")) (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu")))"#;

/// An index over a small folder of our own files. `None` while the library crate cannot read them.
fn index(name: &str) -> Option<cc_library::Index> {
    let dir = std::env::temp_dir().join(format!("cc-parts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Pack.pretty")).unwrap();
    std::fs::write(dir.join("Demo.kicad_sym"), SYMBOLS).unwrap();
    for f in ["SO-2", "SO-3", "TO-9"] {
        let path = dir.join(format!("Pack.pretty/{f}.kicad_mod"));
        std::fs::write(path, FOOTPRINT.replace("NAME", f)).unwrap();
    }
    let folders = cc_library::Folders {
        symbols: vec![dir.clone()],
        footprints: vec![dir.clone()],
    };
    let index = cc_library::Index::open(&folders, &dir.join("cache"), &Cancel::default()).unwrap();
    // Single parts are read later, so the caller removes the folder.
    (!index.entries.is_empty()).then_some(index)
}
fn request(query: &str, family: Option<Family>) -> find::Request {
    find::Request {
        query: query.into(),
        family,
        only: None,
        scope: Scope::All,
        ready: 0,
        revision: 0,
    }
}
fn names(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.name.as_str()).collect()
}
#[test]
fn installed_parts_are_found_loaded_and_get_another_footprint() {
    let index = index("load").expect("the index reads the test folder");
    let p = samples::divider();
    // Without the parts that come with the program.
    let find = |q: &str, f| {
        let mut all = find::rows(&request(q, f), &p, &[], Some(&index));
        all.retain(|r| !cc_library::is_own(&r.id));
        all
    };
    assert_eq!(names(&find("dual", None)), ["OP1"]);
    assert_eq!(names(&find("", Some(Family::OpAmp))), ["OPAMP", "OP1"]);
    assert_eq!(names(&find("", Some(Family::Connector))), ["Conn"]);
    let row = find("dual", None).remove(0);
    assert_eq!(
        (row.id.as_str(), row.library.as_str(), row.pins),
        ("Demo:OP1", "Demo", 2)
    );
    let x = find::load_from(Some(&index), &row, &p, None).unwrap();
    assert_eq!(x.footprint, "Pack:SO-2");
    assert_eq!(x.part.footprint.as_ref().unwrap().pads.len(), 2);
    assert_eq!(x.fits, ["Pack:SO-2", "Pack:SO-3"]);
    assert!(web(&x.datasheet));
    let x = find::load_from(Some(&index), &row, &p, Some("Pack:TO-9")).unwrap();
    assert_eq!(
        (x.part.footprint.unwrap().name, x.footprint),
        ("Pack:TO-9".into(), "Pack:TO-9".into())
    );
    assert!(find::load_from(Some(&index), &row, &p, Some("Pack:none")).is_err());
    let dir = std::env::temp_dir().join(format!("cc-parts-load-{}", std::process::id()));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn a_real_op_amp_is_loaded_with_a_chosen_footprint() {
    let folders = cc_library::Folders::detect();
    if folders.symbols.is_empty() {
        println!("skipped: no installed libraries");
        return;
    }
    let cache = std::env::temp_dir().join(format!("cc-parts-real-{}", std::process::id()));
    let index = cc_library::Index::open(&folders, &cache, &Cancel::default()).unwrap();
    let _ = std::fs::remove_file(&cache);
    let _ = std::fs::remove_dir_all(&cache);
    let p = Project::default();
    let rows = find::rows(
        &request("lm358", Some(Family::OpAmp)),
        &p,
        &[],
        Some(&index),
    );
    let row = rows.iter().find(|r| r.name == "LM358").unwrap();
    let fits = find::load_from(Some(&index), row, &p, None).unwrap().fits;
    let x = find::load_from(Some(&index), row, &p, Some(&fits[0])).unwrap();
    assert_eq!(x.part.pins.len(), 8);
    assert!(x.part.footprint.unwrap().pads.len() >= 8);
}
#[test]
fn recent_parts_come_first_only_without_a_query() {
    let p = Project::default();
    let recent = ["OPAMP".to_string(), "LED".into()];
    let all = find::rows(&request("", None), &p, &recent, None);
    assert_eq!(names(&all)[..2], ["OPAMP", "LED"]);
    assert_eq!(all.len(), samples::parts().len());
    let r = find::rows(&request("resistor", None), &p, &recent, None);
    assert_eq!(names(&r), ["R"]);
    let some = find::Request {
        only: Some(vec!["LED".into()]),
        ..request("", None)
    };
    assert_eq!(names(&find::rows(&some, &p, &[], None)), ["LED"]);
    let pins = find::rows(&request("pins:3", None), &p, &[], None);
    assert!(pins.iter().all(|r| r.pins == 3) && names(&pins).contains(&"2N3904"));
    let power = find::rows(&request("", Some(Family::Power)), &p, &[], None);
    assert_eq!(names(&power), ["GND", "VCC"]);
}
#[test]
fn a_name_beats_a_word_in_the_description() {
    let mut p = Project::default();
    let all = samples::parts();
    for (i, name) in ["V", "1N4148"].iter().enumerate() {
        let part = all.iter().find(|x| x.name == *name).unwrap().clone();
        p.parts.insert(PartId(i as u128 + 1), part);
    }
    // "Voltage source" has an r in it.
    let first = |q: &str| find::rows(&request(q, None), &p, &[], None)[0].name.clone();
    assert_eq!([first("r"), first("2n39")], ["R", "2N3904"]);
    assert_eq!(first("diode"), "1N4148", "what the project has already");
}
#[test]
fn only_the_newest_answer_counts() {
    let ctx = egui::Context::default();
    let mut x = Latest::default();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    x.ask(&ctx, move || {
        let _ = rx.recv();
        1
    });
    x.ask(&ctx, || 2);
    let _ = tx.send(());
    let got = wait(|| x.poll());
    assert_eq!((got, x.busy()), (2, false));
}
fn wait<T>(mut f: impl FnMut() -> Option<T>) -> T {
    for _ in 0..500 {
        if let Some(x) = f() {
            return x;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("no answer");
}
fn frame(ctx: &egui::Context, s: &mut AppState, events: Vec<Input>) -> Option<Event> {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 620.0))),
        events,
        focused: true,
        ..Default::default()
    };
    let mut out = None;
    let mut run = ctx.run_ui(input, |ui| out = show(ui, s).or(out.take()));
    run.textures_delta.clear();
    out
}
fn settle(ctx: &egui::Context, s: &mut AppState) {
    frame(ctx, s, vec![]);
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        frame(ctx, s, vec![]);
        if !s.parts.search.busy() && !s.parts.loader.busy() {
            break;
        }
    }
    frame(ctx, s, vec![]);
}
fn key(key: Key) -> Vec<Input> {
    vec![Input::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]
}
fn click(ctx: &egui::Context, s: &mut AppState, pos: Pos2) -> Option<Event> {
    let button = |pressed| Input::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let a = frame(ctx, s, vec![Input::PointerMoved(pos), button(true)]);
    let b = frame(ctx, s, vec![button(false)]);
    a.or(b)
}
#[test]
fn typing_arrows_and_enter_place_a_part() {
    let ctx = egui::Context::default();
    let mut s = AppState::new(Session::new(Project::default()));
    settle(&ctx, &mut s);
    assert!(s.parts.selected.is_none());
    let field = s.parts.field.unwrap().center();
    click(&ctx, &mut s, field);
    frame(&ctx, &mut s, vec![Input::Text("transistor".into())]);
    settle(&ctx, &mut s);
    assert_eq!(names(&s.parts.rows)[..2], ["2N3904", "MMBT3904"]);
    assert_eq!(s.parts.selected.as_ref().unwrap().name, "2N3904");
    frame(&ctx, &mut s, key(Key::ArrowDown));
    settle(&ctx, &mut s);
    let shown = s.parts.preview.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(shown.part.name, "MMBT3904");
    let place = |part: &str| Event::Place {
        part: part.into(),
        footprint: None,
    };
    assert_eq!(
        frame(&ctx, &mut s, key(Key::Enter)),
        Some(place("CircuitCraft:MMBT3904"))
    );
    assert!(ctx.text_edit_focused(), "the search keeps the keyboard");
    s.parts.query.clear();
    settle(&ctx, &mut s);
    assert_eq!(s.parts.rows[0].name, "MMBT3904", "the last used part leads");
}
#[test]
fn double_click_places_and_other_keys_are_left_alone() {
    let ctx = egui::Context::default();
    let mut s = AppState::new(Session::new(Project::default()));
    settle(&ctx, &mut s);
    assert_eq!(frame(&ctx, &mut s, key(Key::Enter)), None);
    let field = s.parts.field.unwrap();
    let row = pos2(60.0, field.bottom() + 150.0);
    click(&ctx, &mut s, row);
    let picked = s.parts.selected.clone().unwrap();
    let got = click(&ctx, &mut s, row);
    assert!(matches!(got, Some(Event::Place { part, .. }) if part == picked.id));
}
#[test]
fn counts_are_grouped() {
    assert_eq!(
        [0, 999, 1000, 22318].map(thousands),
        ["0", "999", "1,000", "22,318"]
    );
}
