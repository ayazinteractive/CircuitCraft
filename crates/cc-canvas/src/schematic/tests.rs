use super::geom::{joints, overlap, symbol_box};
use super::labels::{Ink, Label};
use super::*;
use egui::{Rect, pos2};
use std::collections::BTreeMap;
const G: i64 = GRID;
fn measure(t: &str, _: bool) -> egui::Vec2 {
    egui::vec2(t.len() as f32 * 0.6, 1.2)
}
fn sample() -> (Project, SheetId, SymbolId, WireId) {
    let (sid, yid, wid, pid) = (SheetId(1), SymbolId(2), WireId(3), PartId(4));
    let pin = |n: &str, x| Pin {
        unit: 0,
        hidden: false,
        number: n.into(),
        name: n.into(),
        at: Pt::new(x, 0),
        dir: Angle(0),
        kind: PinKind::Passive,
    };
    let part = Part {
        pins: vec![pin("1", -2 * G), pin("2", 2 * G)],
        ..Default::default()
    };
    let sym = Symbol {
        unit: 0,
        part: pid,
        designator: "R1".into(),
        at: Pt::new(0, 0),
        rot: Angle(90_000),
        mirror: false,
        fields: BTreeMap::new(),
        spice_override: None,
    };
    let wire = Wire {
        path: vec![Pt::new(0, 2 * G), Pt::new(10 * G, 2 * G)],
        from: None,
        to: None,
        net_name: None,
    };
    let mut sh = Sheet::default();
    sh.symbols.insert(yid, sym);
    sh.wires.insert(wid, wire);
    let mut p = Project::default();
    p.parts.insert(pid, part);
    p.sheets.insert(sid, sh);
    (p, sid, yid, wid)
}
#[test]
fn hits_rotated_symbol_wire_and_nothing() {
    let (p, s, y, w) = sample();
    let c = Scene::new(&p, s, &p.sheets[&s], &measure, None);
    let at = |x, y| hit(&p.sheets[&s], &c, s, Pt::new(x, y), G as f64 / 2.0);
    assert_eq!(at(0, -G), Some(Item::Symbol(s, y)));
    assert_eq!(at(6 * G, 2 * G + 100), Some(Item::Wire(s, w)));
    assert_eq!(at(6 * G, 6 * G), None);
}
#[test]
fn snaps_and_connects() {
    let (p, s, ..) = sample();
    let sh = &p.sheets[&s];
    assert_eq!(snap(Pt::new(G * 2 / 3, -G * 2 / 3)), Pt::new(G, -G));
    let near = snap_connect(&p, sh, Pt::new(300, -2 * G + 300), 1000.0);
    assert_eq!(near, Pt::new(0, -2 * G));
    assert!(connects(&p, sh, near));
    assert!(connects(&p, sh, Pt::new(5 * G, 2 * G)));
    assert!(!connects(&p, sh, Pt::new(5 * G, 3 * G)));
}
#[test]
fn l_path_and_dots() {
    let mut path = vec![Pt::new(0, 0)];
    geom::push_l(&mut path, Pt::new(G, G));
    geom::push_l(&mut path, Pt::new(G, G));
    assert_eq!(path, [Pt::new(0, 0), Pt::new(G, 0), Pt::new(G, G)]);
    let (mut p, s, ..) = sample();
    assert!(joints(&p, &p.sheets[&s]).0.is_empty());
    let t = Pt::new(5 * G, 2 * G);
    let w = Wire {
        path: vec![t, Pt::new(5 * G, 9 * G)],
        from: None,
        to: None,
        net_name: None,
    };
    if let Some(sh) = p.sheets.get_mut(&s) {
        sh.wires.insert(WireId(9), w);
    }
    assert_eq!(joints(&p, &p.sheets[&s]).0, [t]);
}

/// Each step is one frame: the pointer position and the primary button change, if any.
fn play(p: &Project, id: SheetId, s: &mut State, steps: &[(Pos2, Option<bool>)]) -> Vec<Event> {
    let ctx = egui::Context::default();
    let mut out = Vec::new();
    let idle = [(steps[0].0, None)];
    for (n, (pos, press)) in idle.iter().chain(steps).enumerate() {
        let mut events = vec![egui::Event::PointerMoved(*pos)];
        if let Some(pressed) = *press {
            events.push(egui::Event::PointerButton {
                pos: *pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
            time: Some(n as f64 * 0.05),
            events,
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| out.extend(show(ui, p, id, s)));
        full.textures_delta.clear();
    }
    out
}
#[test]
fn drag_emits_one_move_and_wire_ends_on_pin() {
    let (p, id, y, _) = sample();
    // 1 grid step = 12.7 px, the world origin is the screen center
    let at = |x: f32, y: f32| pos2(400.0 + x * 12.7, 300.0 + y * 12.7);
    let mut s = State {
        fitted: true,
        ..Default::default()
    };
    let ev = play(
        &p,
        id,
        &mut s,
        &[
            (at(0.0, 0.0), Some(true)),
            (at(2.0, 0.0), None),
            (at(4.0, 1.0), None),
            (at(4.0, 1.0), Some(false)),
        ],
    );
    let moved: Vec<_> = ev
        .iter()
        .filter(|e| matches!(e, Event::Moved { .. }))
        .collect();
    assert_eq!(
        moved,
        [&Event::Moved {
            symbol: y,
            to: Pt::new(4 * G, G)
        }]
    );

    let mut s = State {
        fitted: true,
        tool: "wire".into(),
        ..Default::default()
    };
    let ev = play(
        &p,
        id,
        &mut s,
        &[
            (at(-6.0, -5.0), Some(true)),
            (at(-6.0, -5.0), Some(false)),
            (at(0.0, -2.0), Some(true)),
            (at(0.0, -2.0), Some(false)),
        ],
    );
    let path = vec![
        Pt::new(-6 * G, -5 * G),
        Pt::new(0, -5 * G),
        Pt::new(0, -2 * G),
    ];
    assert_eq!(ev, [Event::WireDone(path)]);
    assert!(s.draft.is_empty());
}
const CLICK: [Option<bool>; 2] = [Some(true), Some(false)];
fn clicks(p: &Project, id: SheetId, s: &mut State, at: &[(f32, f32)]) -> Vec<Event> {
    let at = at
        .iter()
        .map(|q| pos2(400.0 + q.0 * 12.7, 300.0 + q.1 * 12.7));
    let steps: Vec<_> = at.flat_map(|q| CLICK.map(|c| (q, c))).collect();
    play(p, id, s, &steps)
}
fn tool(tool: &str) -> State {
    State {
        fitted: true,
        tool: tool.into(),
        ..Default::default()
    }
}
fn with_child() -> (Project, SheetId) {
    let (mut p, id, ..) = sample();
    p.sheets.insert(
        SheetId(7),
        Sheet {
            name: "Power".into(),
            ..Default::default()
        },
    );
    let child = SheetRef {
        repeat: 0,
        channel: None,
        sheet: SheetId(7),
        at: Pt::new(-20 * G, -10 * G),
        size: Pt::new(10 * G, 8 * G),
        ports: vec![("out".into(), Pt::new(-10 * G, -6 * G))],
    };
    p.sheets.get_mut(&id).unwrap().children.push(child);
    (p, id)
}
#[test]
fn a_dragged_sheet_box_emits_one_move() {
    let (mut p, id) = (Project::default(), SheetId(1));
    let g = 1_270_000;
    let sheet = Sheet {
        children: vec![SheetRef {
            repeat: 0,
            channel: None,
            sheet: SheetId(7),
            at: Pt::new(0, 0),
            size: Pt::new(8 * g, 8 * g),
            ports: vec![],
        }],
        ..Default::default()
    };
    (p.root, p.sheets) = (id, [(id, sheet)].into());
    let mut s = State {
        tool: "select".into(),
        fitted: true,
        view: View {
            center: (0.0, 0.0),
            scale: 1e-5,
        },
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let mut at = Vec::new();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let (a, b) = (egui::pos2(440.0, 340.0), egui::pos2(490.8, 340.0));
    for events in [
        vec![],
        vec![egui::Event::PointerMoved(a)],
        vec![button(a, true)],
        vec![egui::Event::PointerMoved(b)],
        vec![button(b, false)],
    ] {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| at.extend(show(ui, &p, id, &mut s)));
        out.textures_delta.clear();
    }
    let moves: Vec<_> = at
        .iter()
        .filter(|e| matches!(e, Event::SheetMoved { .. }))
        .collect();
    assert_eq!(
        moves,
        [&Event::SheetMoved {
            sheet: SheetId(7),
            to: Pt::new(4 * g, 0)
        }]
    );
}
#[test]
fn child_sheet_ports_and_no_connects() {
    let (p, id) = with_child();
    let port = Pt::new(-10 * G, -6 * G);
    assert!(connects(&p, &p.sheets[&id], port));
    let ev = clicks(&p, id, &mut tool("select"), &[(-15.0, -6.0); 2]);
    let select = Event::Select(Some(Item::Sheet(id, SheetId(7))));
    assert_eq!(ev, [select.clone(), select, Event::Enter(SheetId(7))]);
    assert_eq!(
        clicks(&p, id, &mut tool("port"), &[(-19.5, -5.1), (5.0, 5.0)]),
        [Event::Port {
            sheet: SheetId(7),
            at: Pt::new(-20 * G, -5 * G)
        }]
    );
    assert_eq!(
        clicks(&p, id, &mut tool("no_connect"), &[(0.1, -2.1)]),
        [Event::NoConnect(Pt::new(0, -2 * G))]
    );
    // The second corner may be up and to the left; a click on the same line is not a box.
    let at = [(8.0, 8.0), (8.0, 3.0), (3.0, 4.0)];
    assert_eq!(
        clicks(&p, id, &mut tool("sheet"), &at),
        [Event::Sheet {
            at: Pt::new(3 * G, 4 * G),
            size: Pt::new(5 * G, 4 * G)
        }]
    );
}
#[test]
fn attached_wires_follow_a_moved_symbol() {
    let p = samples::divider();
    let sheet = &p.sheets[&p.root];
    let items = [Item::Symbol(p.root, SymbolId(2))].into();
    let after = moved(&p, sheet, &items, Pt::new(0, -3 * G));
    let path = |s: &Sheet, n| s.wires[&WireId(n)].path.clone();
    assert_eq!(path(&after, 1).last(), Some(&Pt::new(2 * G, -7 * G)));
    assert_eq!(path(&after, 2).first(), Some(&Pt::new(6 * G, -7 * G)));
    assert_eq!(path(&after, 2).last(), path(sheet, 2).last());
    assert_eq!(path(&after, 3), path(sheet, 3));
}
/// The space every label needs, checked against wires, dots, symbol boxes and the other labels.
fn check_labels(p: &Project, id: SheetId, want: &[&str]) {
    let mut s = tool("select");
    play(p, id, &mut s, &[(pos2(1.0, 1.0), None)]);
    let c = s.scene.unwrap();
    let sheet = &p.sheets[&id];
    for t in want {
        assert!(c.labels.iter().any(|l| l.text == *t), "{t}: {:?}", c.labels);
    }
    for (i, l) in c.labels.iter().enumerate() {
        for w in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
            let w = bounds([w[0], w[1]]).unwrap();
            assert!(!overlap(l.area, w), "{} on a wire", l.text);
        }
        for q in &c.dots {
            let r = Pt::new(300_000, 300_000);
            assert!(!overlap(l.area, (*q - r, *q + r)), "{} on a dot", l.text);
        }
        if l.ink != Ink::Pin {
            for y in sheet.symbols.values() {
                assert!(!overlap(l.area, symbol_box(p, y)), "{} on a symbol", l.text);
            }
        }
        for m in &c.labels[..i] {
            assert!(!overlap(l.area, m.area), "{} on {}", l.text, m.text);
        }
    }
}
#[test]
fn labels_find_free_places() {
    let p = samples::divider();
    check_labels(&p, p.root, &["in", "out", "GND", "D1\n1N4148", "R2\n1k"]);
    let (p, id) = with_child();
    let mut s = tool("select");
    play(&p, id, &mut s, &[(pos2(1.0, 1.0), None)]);
    let c = s.scene.unwrap();
    assert!(
        ["out", "Power"]
            .iter()
            .all(|t| c.labels.iter().any(|l| l.text == *t))
    );

    for part in samples::parts().into_iter().filter(|q| q.pins.len() > 2) {
        let mut p = samples::divider();
        let root = p.root;
        let pins: Vec<_> = part.pins.iter().map(|n| n.name.clone()).collect();
        p.parts.insert(PartId(99), part);
        let mut y = p.sheets[&root].symbols[&SymbolId(2)].clone();
        (y.part, y.designator) = (PartId(99), "U1".into());
        for n in 1..=4 {
            (y.at, y.rot) = (Pt::new(20 * G * (n + 1), 0), Angle(90_000 * n as i32));
            let sheet = p.sheets.get_mut(&root).unwrap();
            sheet.symbols.insert(SymbolId(100 + n as u128), y.clone());
        }
        let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
        check_labels(&p, root, &pins);
    }
}
#[test]
fn scene_is_kept_until_something_changes() {
    let (mut p, id) = with_child();
    let c = Scene::new(&p, id, &p.sheets[&id], &measure, None);
    assert!(c.fresh(&p, &p.sheets[&id]));
    p.sheets.get_mut(&SheetId(7)).unwrap().name = "Supply".into();
    assert!(!c.fresh(&p, &p.sheets[&id]));
    let c = Scene::new(&p, id, &p.sheets[&id], &measure, None);
    p.parts.get_mut(&PartId(4)).unwrap().name = "X".into();
    assert!(!c.fresh(&p, &p.sheets[&id]));
}

#[test]
fn band_encloses_to_the_right_and_touches_to_the_left() {
    let (p, id, y, w) = sample();
    let c = Scene::new(&p, id, &p.sheets[&id], &measure, None);
    let all = |a: (i64, i64), b: (i64, i64)| {
        let pt = |q: (i64, i64)| Pt::new(q.0 * G, q.1 * G);
        banded(&p.sheets[&id], &c, id, pt(a), pt(b))
    };
    assert_eq!(all((-1, -3), (5, 3)), [Item::Symbol(id, y)]);
    let both = [Item::Symbol(id, y), Item::Wire(id, w)];
    assert_eq!(all((5, 3), (-1, -3)), both);
    assert_eq!(all((-1, -3), (11, 3)), both);
    // It crosses the wire without holding any of its points.
    assert_eq!(all((6, 4), (4, 1)), [Item::Wire(id, w)]);
    assert!(all((4, 1), (6, 4)).is_empty());
}
#[test]
fn a_group_is_dragged_and_a_band_selects() {
    let (p, id, y, w) = sample();
    let at = |x: f32, y: f32| pos2(400.0 + x * 12.7, 300.0 + y * 12.7);
    let drag = |s: &mut State, a, b| {
        let steps = [(a, Some(true)), (b, None), (b, None), (b, Some(false))];
        play(&p, id, s, &steps)
    };
    let both = vec![Item::Symbol(id, y), Item::Wire(id, w)];
    let mut s = tool("select");
    let ev = drag(&mut s, at(12.0, 6.0), at(-3.0, -4.0));
    assert_eq!(ev, [Event::SelectMany(both.clone())]);
    s.selected = both.clone();
    let ev = drag(&mut s, at(0.0, 0.0), at(3.0, 2.0));
    let by = Pt::new(3 * G, 2 * G);
    assert_eq!(ev, [Event::Shift { items: both, by }]);
}
#[test]
fn a_moved_group_keeps_the_wires_between_its_parts() {
    let p = samples::divider();
    let sheet = &p.sheets[&p.root];
    // R1 and R2: wire 2 runs between them, wire 1 comes from V1.
    let items = [2, 4].map(|n| Item::Symbol(p.root, SymbolId(n))).into();
    let by = Pt::new(5 * G, G);
    let after = moved(&p, sheet, &items, by);
    let old = &sheet.wires[&WireId(2)].path;
    let new: Vec<Pt> = old.iter().map(|q| *q + by).collect();
    assert_eq!(after.wires[&WireId(2)].path, new);
    assert_eq!(
        after.wires[&WireId(1)].path[0],
        sheet.wires[&WireId(1)].path[0]
    );
}
#[test]
fn open_pins_are_marked_until_connected() {
    let (mut p, id, ..) = sample();
    // One pin is on the wire's end, the other is open.
    let open = Pt::new(0, -2 * G);
    assert_eq!(joints(&p, &p.sheets[&id]).1, [open]);
    p.sheets.get_mut(&id).unwrap().no_connects.push(open);
    assert!(joints(&p, &p.sheets[&id]).1.is_empty());
}
#[test]
fn concave_bodies_are_cut_into_triangles() {
    let ring = [(0, 0), (4, 0), (4, 4), (2, 1), (0, 4)].map(|q| Pt::new(q.0, q.1));
    let area = |t: &[usize; 3]| cc_geom::cross(ring[t[0]], ring[t[1]], ring[t[2]]).abs();
    let all = draw::triangles(&ring);
    assert_eq!((all.len(), all.iter().map(area).sum::<i128>()), (3, 20));
    let back: Vec<Pt> = ring.into_iter().rev().collect();
    assert_eq!(draw::triangles(&back).len(), 3);
    assert!(draw::triangles(&ring[..2]).is_empty());
}
#[test]
fn lines_and_boxes_are_drawn_as_shapes() {
    let (p, id, ..) = sample();
    let (a, b) = (Pt::new(3 * G, 4 * G), Pt::new(8 * G, 8 * G));
    let at = [(3.0, 4.0), (8.0, 8.0)];
    let line = DrawingKind::Seg(Seg::Line { a, b });
    let mut s = tool("line");
    assert_eq!(clicks(&p, id, &mut s, &at), [Event::Shape(line)]);
    // The next line continues from there.
    assert_eq!(s.draft, [b]);
    let ev = clicks(&p, id, &mut tool("rectangle"), &at);
    assert!(matches!(&ev[..], [Event::Shape(DrawingKind::Poly(q))] if q.outer.len() == 4));
    let ev = clicks(&p, id, &mut tool("text"), &at[..1]);
    assert_eq!(ev, [Event::Text(a)]);
}
/// Run with `--release -- --ignored --nocapture`; prints ms per frame, tessellation included.
#[test]
#[ignore = "timing"]
fn frame_time_with_2000_symbols() {
    let mut p = samples::divider();
    let root = p.root;
    let sheet = p.sheets.get_mut(&root).unwrap();
    let (symbols, wires) = (sheet.symbols.clone(), sheet.wires.clone());
    for n in 0..400_u128 {
        let by = Pt::new((n as i64 % 20) * 24 * G, (n as i64 / 20) * 16 * G);
        for (k, y) in &symbols {
            let mut y = y.clone();
            y.at = y.at + by;
            sheet.symbols.insert(SymbolId(k.0 + 100 * n), y);
        }
        for (k, w) in &wires {
            let mut w = w.clone();
            w.path.iter_mut().for_each(|q| *q = *q + by);
            for end in [&mut w.from, &mut w.to].into_iter().flatten() {
                end.symbol.0 += 100 * n;
            }
            sheet.wires.insert(WireId(k.0 + 100 * n), w);
        }
    }
    assert_eq!(sheet.symbols.len(), 2000);
    let all = all_items(root, sheet);
    let ctx = egui::Context::default();
    let started = std::time::Instant::now();
    let mut time = 0.0;
    let mut run = |s: &mut State, events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1920.0, 1080.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| drop(show(ui, &p, root, s)));
        out.textures_delta.clear();
        ctx.tessellate(out.shapes, out.pixels_per_point).len()
    };
    let mut s = tool("select");
    s.fitted = false;
    run(&mut s, vec![]);
    println!(
        "first frame: {:.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    for (name, zoom, all) in [
        ("whole sheet", 1.0, vec![]),
        ("everything selected", 1.0, all),
        ("zoom 2, labels shown", 2.0, vec![]),
        ("zoom 8", 4.0, vec![]),
    ] {
        s.view.scale *= zoom;
        s.selected = all;
        run(&mut s, vec![]);
        let t = std::time::Instant::now();
        for i in 0..60 {
            s.view.center.0 += 3.0 / s.view.scale;
            let at = pos2(500.0 + i as f32 * 3.0, 500.0);
            run(&mut s, vec![egui::Event::PointerMoved(at)]);
        }
        println!(
            "pan, {name}: {:.2} ms",
            t.elapsed().as_secs_f64() * 1e3 / 60.0
        );
    }
}

/// A label stays where it is after its part is dropped, unless something is there.
#[test]
fn labels_stay_after_a_drop() {
    let mut p = samples::divider();
    let id = p.root;
    let sheet = p.sheets.get_mut(&id).unwrap();
    let k = *sheet
        .symbols
        .iter()
        .find(|x| x.1.designator == "R1")
        .unwrap()
        .0;
    let spot = |c: &Scene, p: &Project| {
        let own = |l: &&Label| l.owner == Item::Symbol(id, k);
        let l = c.labels.iter().find(own).unwrap();
        (l.at - p.sheets[&id].symbols[&k].at, l.anchor)
    };
    let far = p.sheets[&id].symbols[&k].at + Pt::new(80 * GRID, 0);
    // Alone it would sit below; here something is there, so it goes elsewhere and then stays.
    p.sheets
        .get_mut(&id)
        .unwrap()
        .symbols
        .get_mut(&k)
        .unwrap()
        .at = far;
    let alone = spot(&Scene::new(&p, id, &p.sheets[&id], &measure, None), &p);
    let blocked = Drawing {
        layer: LayerId(0),
        width: Nm(1),
        kind: DrawingKind::Circle {
            c: far + alone.0,
            r: Nm(GRID),
        },
    };
    let shapes = &mut p.sheets.get_mut(&id).unwrap().shapes;
    shapes.insert(ShapeId(9), blocked);
    let first = Scene::new(&p, id, &p.sheets[&id], &measure, None);
    let other = spot(&first, &p);
    assert_ne!(alone, other);
    for x in 1..20 {
        let sheet = p.sheets.get_mut(&id).unwrap();
        sheet.symbols.get_mut(&k).unwrap().at = far + Pt::new(20 * x * GRID, 0);
        let next = Scene::new(&p, id, &p.sheets[&id], &measure, Some(&first));
        assert_eq!(spot(&next, &p), other);
    }
}
