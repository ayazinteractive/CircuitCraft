use super::*;
use cc_model::samples;
use cc_spice::expr::number;
use egui::{Event, PointerButton, Pos2};
use serde_json::json;

fn state() -> AppState {
    AppState::new(cc_engine::Session::new(samples::divider()))
}
fn frame(ctx: &egui::Context, s: &mut AppState, events: Vec<Event>) -> String {
    fn walk(shape: &egui::Shape, out: &mut String) {
        match shape {
            egui::Shape::Vec(list) => list.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => {
                out.push_str(t.galley.text());
                out.push('\n');
            }
            _ => {}
        }
    }
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 640.0))),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| show(ui, s));
    out.textures_delta.clear();
    let mut text = String::new();
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut text));
    text
}
fn click(ctx: &egui::Context, s: &mut AppState, pos: Pos2) {
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, s, vec![Event::PointerMoved(pos)]);
    frame(ctx, s, vec![button(true)]);
    frame(ctx, s, vec![button(false)]);
}
fn transient() -> Value {
    json!({"axis": "time", "x": [0.0, 1e-3, 2e-3],
        "vectors": {"v(in)": [0.0, 5.0, 5.0], "v(out)": [0.0, 2.0, 4.0],
            "i(r1.1)": [0.0, 0.003, 0.001], "i(r1.2)": [0.0, -0.003, -0.001]}, "phase": {}})
}
fn finish_now(s: &mut AppState, v: &Value) {
    let revision = s.session.revision();
    finish(s, v, revision);
}

#[test]
fn numbers_and_form() {
    assert_eq!(number("1meg"), Some(1e6));
    assert_eq!(number("5m"), Some(0.005));
    assert_eq!(number("abc"), None);
    let form = |kind| Form {
        kind,
        ..Default::default()
    };
    assert!([0, 1, 2, 6].iter().all(|k| form(*k).analysis().is_ok()));
    assert!(form(3).analysis().unwrap_err().contains("source"));
    assert!(form(4).analysis().unwrap_err().contains("output"));
    let bad = Form {
        tran: ["0", "1", "0"].map(Into::into),
        ..Default::default()
    };
    assert!(bad.analysis().is_err());
}
#[test]
fn every_state_draws() {
    let mut s = state();
    let ctx = egui::Context::default();
    assert!(frame(&ctx, &mut s, vec![]).contains("No results yet"));
    let results = [
        json!({"axis": "op", "x": [0.0], "vectors": {"v(a)": [1.0]}, "phase": {}}),
        json!({"axis": "time", "x": [0.0, 1.0], "vectors": {"v(a)": [0.0, null]}, "phase": {}}),
        json!({"axis": "frequency", "x": [1.0, 1000.0], "vectors": {"v(a)": [1.0, 0.1]}, "phase": {"v(a)": [0.0, -90.0]}}),
        json!({"axis": "v-sweep", "x": [5.0, 0.0], "vectors": {"v(a)": [1.0, 0.0]}, "phase": {}}),
        json!({"axis": "time", "x": [], "vectors": {}, "phase": {}}),
    ];
    for r in results {
        finish_now(&mut s, &r);
        assert!(!frame(&ctx, &mut s, vec![]).contains("Out of date"));
        for id in ["sim.fit", "sim.decibel", "sim.reference", "sim.schematic"] {
            assert!(action(&mut s, id), "{id}");
            frame(&ctx, &mut s, vec![]);
        }
        s.sim.revision = 99;
        assert!(frame(&ctx, &mut s, vec![]).contains("Out of date"));
    }
    for b in tabs(&s)
        .iter()
        .flat_map(|t| &t.sections)
        .flat_map(|x| &x.buttons)
    {
        assert!(
            cc_look::icons::names().contains(&b.icon.as_str()),
            "{}",
            b.icon
        );
    }
    assert!(!action(&mut s, "edit.undo"));
}
#[test]
fn falling_sweep_is_turned_around() {
    let d = parse(&json!({"axis": "v", "x": [5.0, 0.0], "vectors": {"v(a)": [1.0, 0.0]}}));
    assert_eq!(
        (d.x, d.vectors["v(a)"].clone()),
        (vec![0.0, 5.0], vec![0.0, 1.0])
    );
}
#[test]
fn signals_go_to_plots_by_unit_and_keep_their_color() {
    let mut s = state();
    finish_now(&mut s, &transient());
    assert_eq!(s.sim.panes.len(), 1);
    let color = s.sim.colors.0["v(out)"];
    s.sim.toggle("i(r1.1)");
    assert_eq!(s.sim.panes[1].names, ["i(r1.1)"]);
    s.sim.toggle("v(in)");
    assert_eq!(s.sim.panes[0].names, ["v(out)"]);
    s.sim.new_plot("v(in)");
    assert_eq!((s.sim.panes.len(), s.sim.colors.0["v(out)"]), (3, color));
    let used: std::collections::BTreeSet<_> = s.sim.colors.0.values().collect();
    assert_eq!(used.len(), 3);
    // The next run of the same kind keeps the plots; a signal that is gone disappears.
    let mut next = transient();
    next["vectors"].as_object_mut().unwrap().remove("i(r1.1)");
    finish_now(&mut s, &next);
    assert_eq!(s.sim.panes.len(), 2);
    // Another kind starts with the same signals.
    let ac = json!({"axis": "frequency", "x": [1.0, 10.0], "vectors": {"v(in)": [1.0, 1.0],
        "v(out)": [1.0, 0.5], "v(x)": [1.0, 1.0]}, "phase": {"v(in)": [0.0, 0.0], "v(out)": [0.0, -45.0], "v(x)": [0.0, 0.0]}});
    finish_now(&mut s, &ac);
    let mut names: Vec<_> = s.sim.panes.iter().flat_map(|p| p.names.clone()).collect();
    names.sort();
    assert_eq!(names, ["ph(v(in))", "ph(v(out))", "v(in)", "v(out)"]);
}
#[test]
fn expressions_become_traces_or_explain_themselves() {
    let mut s = state();
    finish_now(&mut s, &transient());
    s.sim.draft = "v(in)-v(out)".into();
    s.sim.add_expression();
    assert!(s.sim.problem.is_none() && s.sim.draft.is_empty());
    let q = s.sim.signal("v(in)-v(out)").unwrap();
    assert_eq!(q.y(s.sim.data.as_ref().unwrap()), [0.0, 3.0, 1.0]);
    assert!(s.sim.shown("v(in)-v(out)") && s.sim.panes.len() == 1);
    for bad in ["v(nowhere)", "v(in", "v(in)-v(out)"] {
        s.sim.draft = bad.into();
        s.sim.add_expression();
        assert!(s.sim.problem.is_some(), "{bad}");
        assert_eq!(s.sim.exprs.len(), 1);
    }
    s.sim.remove_expression("v(in)-v(out)");
    assert!(!s.sim.shown("v(in)-v(out)") && s.sim.signal("v(in)-v(out)").is_none());
}
#[test]
fn clicks_on_the_schematic_probe_voltages_and_currents() {
    let ctx = egui::Context::default();
    let mut s = state();
    finish_now(&mut s, &transient());
    s.sim.toggle("v(out)");
    frame(&ctx, &mut s, vec![]);
    let before = s.session.revision();
    let at = |s: &AppState, x: i64, y: i64| {
        const G: f64 = 1_270_000.0;
        let (view, rect) = s.sim.strip.place();
        view.to_screen(
            rect,
            cc_model::Pt::new((x as f64 * G) as i64, (y as f64 * G) as i64),
        )
    };
    // The middle of the wire to the right of the junction, then the pin of R1.
    let wire = at(&s, 12, -4);
    click(&ctx, &mut s, wire);
    assert!(s.sim.shown("v(out)"));
    let pin = at(&s, 2, -4);
    click(&ctx, &mut s, pin);
    assert!(s.sim.shown("i(r1.1)"));
    click(&ctx, &mut s, wire);
    assert!(!s.sim.shown("v(out)"));
    // Dragging a part does nothing here.
    assert_eq!(s.session.revision(), before);
}
#[test]
fn playback_runs_and_stops_when_the_project_changes() {
    let ctx = egui::Context::default();
    let mut s = state();
    finish_now(&mut s, &transient());
    frame(&ctx, &mut s, vec![]);
    s.sim.strip.playing = true;
    s.sim.strip.at = Some(0.0);
    for _ in 0..3 {
        frame(&ctx, &mut s, vec![]);
    }
    let at = s.sim.strip.at.unwrap();
    assert!(at > 0.0 && at < 2e-3, "{at}");
    s.run(
        "board.outline",
        json!({"width": 60_000_000, "height": 50_000_000}),
    );
    frame(&ctx, &mut s, vec![]);
    assert!(!s.sim.strip.playing);
}
#[test]
fn a_failed_run_is_explained_in_the_log() {
    let ctx = egui::Context::default();
    let mut s = state();
    s.sim.waiting = true;
    s.notice =
        Some("ngspice failed (exit status: 1)\nWarning: singular matrix:  check node x".into());
    let text = frame(&ctx, &mut s, vec![]);
    assert!(text.contains("DC path to ground"), "{text}");
    assert!(s.sim.failure && s.notice.as_ref().unwrap().contains("log"));
    // A part without a model and an AC run without a source are said, too.
    let ac = json!({"axis": "frequency", "x": [1.0, 10.0], "vectors": {"v(in)": [0.0, 0.0]}, "phase": {"v(in)": [0.0, 0.0]}});
    finish_now(&mut s, &ac);
    assert!(!s.sim.failure && s.sim.log.iter().any(|e| e.text.contains("AC amplitude")));
}
#[test]
fn csv_is_not_overwritten_by_one_click() {
    let dir = std::env::temp_dir().join(format!("cc-sim-{}", std::process::id()));
    let file = dir.join("a/run.csv");
    let mut s = state();
    finish_now(&mut s, &transient());
    s.sim.csv = Some(file.to_string_lossy().into_owned());
    s.sim.axis.view = Some((0.5e-3, 2e-3));
    assert!(write_csv(&mut s.sim).unwrap().contains("2 rows"));
    let first = std::fs::read_to_string(&file).unwrap();
    assert!(first.starts_with("time (s),v(in) (V),v(out) (V)\n"));
    s.sim.axis.view = None;
    assert!(write_csv(&mut s.sim).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), first);
    assert!(write_csv(&mut s.sim).unwrap().contains("3 rows"));
    s.sim.csv = Some("run.csv".into());
    assert!(write_csv(&mut s.sim).unwrap_err().contains("full path"));
    std::fs::remove_dir_all(dir).unwrap();
}
/// Never silent, even without ngspice: either a result or a notice.
#[test]
fn run_gives_data_or_notice() {
    let ctx = egui::Context::default();
    let mut s = state();
    assert!(action(&mut s, "sim.run"));
    while s.work.is_some() {
        s.poll_work();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    frame(&ctx, &mut s, vec![]);
    println!("{:?} {}", s.notice, s.sim.signals.len());
    assert!(s.sim.data.is_some() != s.sim.failure && !s.sim.waiting);
}
/// A user at the workspace: runs, zooms, sets cursors and probes. With `PCB_PICTURES=<folder>` it writes pictures.
#[test]
fn session_zoom_cursors_and_probe() {
    let mut s = state();
    let y = |k: f64| -> Vec<f64> { (0..=100).map(|i| (f64::from(i) * 0.2).sin() * k).collect() };
    let x: Vec<f64> = (0..=100).map(|i| f64::from(i) * 1e-4).collect();
    let run = json!({"axis": "time", "x": x, "phase": {}, "vectors": {"v(in)": y(5.0), "v(out)": y(1.0),
        "i(r1.1)": y(0.01), "i(r1.2)": y(-0.01)}});
    finish_now(&mut s, &run);
    let mut h = crate::pcb::tests::hand::Hand::new(s, tabs, action, show, "sim.run");
    h.shot("sim-run");
    h.go(pos2(500.0, 520.0));
    h.wheel(200.0);
    let (a, b) = h.s.sim.axis.view.expect("zoomed in");
    assert!(b - a < 6e-3, "{a} {b}");
    h.s.sim.side = 1;
    h.click_at(pos2(450.0, 520.0));
    h.hold(egui::Modifiers::SHIFT);
    h.click_at(pos2(650.0, 520.0));
    h.hold(egui::Modifiers::NONE);
    assert!(h.sees("Difference (dx)") && h.sees("visible range"));
    let was = h.s.sim.axis.cursors[0].unwrap();
    h.down_and_up(pos2(450.0, 520.0), pos2(550.0, 520.0));
    let now = h.s.sim.axis.cursors[0].unwrap();
    assert!(now > was, "{was} {now}");
    h.shot("sim-cursors");
    // The strip shows what a click does and no hint of the schematic's own tools.
    let (view, rect) = h.s.sim.strip.place();
    let at = |x: i64, y: i64| view.to_screen(rect, cc_model::Pt::new(x * 1_270_000, y * 1_270_000));
    h.go(at(12, -4));
    h.wait(60);
    assert!(
        h.sees("Click to remove it") && !h.sees("Click to place"),
        "{}",
        h.all()
    );
    h.click_at(at(12, -4));
    assert!(!h.s.sim.shown("v(out)"));
    // It can be dragged, and a double click brings the whole sheet back.
    let free = pos2(rect.left() + 30.0, rect.top() + 30.0);
    h.down_and_up(free, free + vec2(120.0, 20.0));
    assert_ne!(h.s.sim.strip.place().0.center, view.center);
    h.wait(30);
    h.down_and_up(free, free);
    h.down_and_up(free, free);
    h.wait(3);
    assert_eq!(h.s.sim.strip.place().0, view);
    h.shot("sim-probe");
}
#[test]
fn an_ac_run_without_a_source_says_so_in_the_middle() {
    let ctx = egui::Context::default();
    let mut s = state();
    let ac = json!({"axis": "frequency", "x": [1.0, 10.0], "vectors": {"v(in)": [0.0, 0.0]}, "phase": {"v(in)": [0.0, 0.0]}});
    finish_now(&mut s, &ac);
    let text = frame(&ctx, &mut s, vec![]);
    assert!(
        !text.contains("No values in this range") && text.contains(NO_AC),
        "{text}"
    );
    assert_eq!(si(1e-19, "A"), "0 A");
}

/// Runs what the form says and waits for the result.
fn run_now(s: &mut AppState) {
    assert!(action(s, "sim.run"));
    while s.work.is_some() {
        s.poll_work();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
/// Every analysis and every kind of repetition, as a user sees it. With `PCB_PICTURES=<folder>` it writes pictures.
#[test]
fn every_analysis_and_repetition_from_the_form() {
    if cc_spice::version().is_none() {
        return;
    }
    let mut s = state();
    let source = form::parts(s.session.project(), "V")[0].clone();
    let ids: Vec<_> = {
        let all = s.session.project().sheets.values();
        let all = all.flat_map(|q| &q.symbols);
        all.filter(|y| y.1.designator == source)
            .map(|y| *y.0)
            .collect()
    };
    let value = json!({"value": "DC 5 AC 1 SIN(5 1 1k)"});
    s.run("schematic.set_fields", json!({"ids": ids, "fields": value}));
    s.run(
        "measure.set",
        json!({"name": "Top", "kind": "max", "signal": "v(out)"}),
    );
    s.run(
        "measure.set",
        json!({"name": "THD", "kind": "thd", "signal": "v(out)"}),
    );
    s.run(
        "measure.set",
        json!({"name": "Gain", "kind": "gain", "signal": "v(out)"}),
    );
    let part = form::parts(s.session.project(), "R")[0].clone();
    let mut h = crate::pcb::tests::hand::Hand::new(s, tabs, action, show, "sim.run");
    for (kind, (_, name)) in KINDS.iter().enumerate() {
        for repeat in 0..3 {
            let s = &mut h.s;
            s.sim.form.kind = kind;
            s.sim.form.repeat = repeat;
            s.sim.form.output = "out".into();
            s.sim.form.vary[0].what.clone_from(&part);
            s.sim.form.vary[0].range = ["1k", "10k", "10"].map(Into::into);
            s.sim.form.tran = ["2u", "3m", "0"].map(Into::into);
            s.sim.form.random[0] = "15".into();
            s.sim.form.fft = ["5u", "5m", "0"].map(Into::into);
            s.sim.side = usize::from(repeat == 0);
            run_now(s);
            h.wait(3);
            let sim = &h.s.sim;
            let at = format!("{name}, {repeat}: {:?} {:?}", h.s.notice, sim.log);
            assert!(!sim.failure && sim.data.is_some(), "{at}");
            assert_eq!(sim.family.is_some(), repeat > 0, "{at}");
            if let Some(f) = &sim.family {
                assert_eq!(f.runs.len(), [0, 10, 16][repeat], "{at}");
                assert!(!f.measures.is_empty() && f.measures.iter().all(|m| m.count > 0));
                assert!(h.sees("Statistics"), "{at}");
            }
            h.shot(&format!("study-{kind}-{repeat}"));
            if (kind, repeat) == (2, 2) {
                Tokens::light().apply(&h.ctx);
                h.wait(3);
                h.shot("study-light");
                Tokens::dark().apply(&h.ctx);
            }
        }
    }
}
#[test]
fn the_form_of_a_source_changes_its_value() {
    let mut s = state();
    s.sim.source = form::parts(s.session.project(), "V")[0].clone();
    let name = s.sim.source.clone();
    let ids: Vec<_> = {
        let all = s.session.project().sheets.values();
        let all = all.flat_map(|q| &q.symbols);
        all.filter(|y| y.1.designator == name)
            .map(|y| *y.0)
            .collect()
    };
    let mut h = crate::pcb::tests::hand::Hand::new(s, tabs, action, show, "sim.run");
    for (i, text) in ["PULSE(0 5 0 1u 1u 500u 1m)", "PWL(0 0 1m 5)", "{x}", "5"]
        .iter()
        .enumerate()
    {
        let fields = json!({"value": text});
        h.s.run(
            "schematic.set_fields",
            json!({"ids": ids, "fields": fields}),
        );
        h.wait(3);
        assert!(h.sees("Source value"));
        assert_eq!(h.sees("edited as text"), i == 2, "{}", h.all());
        assert_eq!(h.sees("Rise time"), i == 0);
        h.shot(&format!("source-{i}"));
    }
}

#[test]
fn the_form_and_the_project_have_the_same_analysis() {
    use cc_model::{Analysis, AnalysisId};
    let ctx = egui::Context::default();
    let with = |a: Option<Analysis>| {
        let mut p = samples::divider();
        p.analyses = a.map(|a| (AnalysisId(1), a)).into_iter().collect();
        AppState::new(cc_engine::Session::new(p))
    };
    let stored = |s: &AppState| s.session.project().analyses.values().next().cloned();
    let (output, source) = ("out".to_string(), "V1".to_string());
    let all = [
        Analysis::Op,
        Analysis::Transient {
            step: 2e-3,
            stop: 3.0,
            start: 1.0 / 3.0,
        },
        Analysis::Ac {
            points_per_decade: 50,
            from_hz: 10.0,
            to_hz: 1.23456789e5,
        },
        Analysis::DcSweep {
            source: source.clone(),
            from: -1.0,
            to: 1.0,
            step: 0.1,
        },
        Analysis::Noise {
            output: output.clone(),
            source: source.clone(),
            points_per_decade: 7,
            from_hz: 0.1,
            to_hz: 1e9,
        },
        Analysis::TransferFunction { output, source },
        Analysis::Fft {
            step: 1e-6,
            stop: 1e-2,
            start: 0.0,
            window: "flattop".into(),
        },
    ];
    for (kind, a) in all.into_iter().enumerate() {
        let mut s = with(Some(a.clone()));
        for _ in 0..3 {
            frame(&ctx, &mut s, vec![]);
        }
        assert_eq!((s.sim.form.kind, s.sim.form.analysis()), (kind, Ok(a)));
        assert_eq!(s.session.undo_depth(), 0);
    }
    // What the user sets is stored once and can be undone; the form follows.
    let mut s = with(None);
    frame(&ctx, &mut s, vec![]);
    assert_eq!((stored(&s), s.session.undo_depth()), (None, 0));
    action(&mut s, "sim.ac");
    frame(&ctx, &mut s, vec![]);
    frame(&ctx, &mut s, vec![]);
    assert!(matches!(stored(&s), Some(Analysis::Ac { .. })) && s.session.undo_depth() == 1);
    s.run("edit.undo", json!({}));
    frame(&ctx, &mut s, vec![]);
    assert_eq!((s.sim.form.kind, stored(&s)), (1, None));
    // What cannot be shown is said, stays, and is not run as something else.
    let fft = |window: &str| Analysis::Fft {
        step: 1e-6,
        stop: 1e-2,
        start: 0.0,
        window: window.into(),
    };
    let sweep = |source: &str| Analysis::DcSweep {
        source: source.into(),
        from: 0.0,
        to: 1.0,
        step: 0.1,
    };
    for a in [fft("kaiser"), sweep("")] {
        let mut s = with(Some(a.clone()));
        frame(&ctx, &mut s, vec![]);
        assert!(s.sim.form.problem.is_some());
        run(&mut s);
        assert!(s.work.is_none() && s.notice.as_ref().unwrap().contains("cannot be used"));
        assert_eq!((stored(&s), s.session.undo_depth()), (Some(a), 0));
        action(&mut s, "sim.op");
        frame(&ctx, &mut s, vec![]);
        assert_eq!(
            (stored(&s), s.sim.form.problem.clone()),
            (Some(Analysis::Op), None)
        );
    }
    let mut s = with(Some(sweep("V9")));
    assert!(frame(&ctx, &mut s, vec![]).contains("V9 is not in the schematic"));
    assert_eq!(stored(&s), Some(sweep("V9")));
}
/// The files of the start page.
const EXAMPLES: [&str; 3] = [
    include_str!("../shell/examples/blinker.json"),
    include_str!("../shell/examples/filter.json"),
    include_str!("../shell/examples/board.json"),
];
fn example(n: usize, x: &str) -> AppState {
    let dir = std::env::temp_dir().join(format!(
        "cc-form-{n}-{}-{}",
        String::from(cc_model::SheetId::new()),
        std::process::id()
    ));
    let files: std::collections::BTreeMap<String, Value> = serde_json::from_str(x).unwrap();
    for (name, content) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content.to_string()).unwrap();
    }
    let mut s = state();
    s.run("project.open", json!({"path": dir}));
    std::fs::remove_dir_all(&dir).unwrap();
    s
}
/// What a new user does: open an example, press Run.
#[test]
fn the_examples_show_what_they_promise() {
    if cc_spice::version().is_none() {
        return;
    }
    for (n, x) in EXAMPLES.into_iter().enumerate() {
        let mut s = example(n, x);
        let before = s.session.revision();
        run_now(&mut s);
        assert_eq!(s.session.revision(), before);
        let d = s.sim.data.as_ref().unwrap();
        if n == 1 {
            let y = &d.vectors["v(out)"];
            let gain = |f| cc_spice::measure::sample(&d.x, y, f).unwrap();
            assert!((0.65..0.8).contains(&gain(1e3)) && gain(1e4) < 0.02);
        } else {
            let red = &d.vectors["v(red)"];
            let flips = red.windows(2).filter(|w| (w[0] < 1.5) != (w[1] < 1.5));
            assert!((4..40).contains(&flips.count()), "example {n}");
        }
    }
}

#[test]
fn a_range_starts_from_the_present_value() {
    let ctx = egui::Context::default();
    let mut s = state();
    s.sim.form.repeat = 1;
    let show = |s: &mut AppState, what: &str| {
        s.sim.form.vary[0].what = what.into();
        frame(&ctx, s, vec![]);
        let v = &s.sim.form.vary[0];
        let [a, b] = [0, 1].map(|i| number(&v.range[i]).unwrap());
        (a, b, v.log)
    };
    let r1 = cc_spice::study::present(s.session.project(), "R1").unwrap();
    let (a, b, log) = show(&mut s, "R1");
    assert!((a / r1 - 0.1).abs() < 1e-4 && (b / r1 - 10.0).abs() < 1e-3 && log);
    assert_eq!(show(&mut s, "Temperature"), (-40.0, 85.0, false));
    let (a, b, log) = show(&mut s, "V1");
    assert!(a == 0.0 && b > 0.0 && !log);
    // A range that the user typed stays.
    s.sim.form.vary[0].range[1] = "7".into();
    assert_eq!(show(&mut s, "Temperature"), (0.0, 7.0, false));
}
#[test]
fn saved_measurements_have_a_position() {
    let mut s = state();
    finish_now(&mut s, &transient());
    s.sim.side = 1;
    let mut h = crate::pcb::tests::hand::Hand::new(s, tabs, action, show, "sim.run");
    let save = |h: &mut crate::pcb::tests::hand::Hand| {
        h.go(pos2(1150.0, 400.0));
        h.wheel(-2000.0);
        h.wait(20);
        h.press("Save measurement");
    };
    h.s.sim.new_measure = saved::Draft::of("half", 0, "v(out)", ["1.5m", ""]);
    save(&mut h);
    h.s.sim.new_measure = saved::Draft::of("", 2, "v(out)", ["0", "1m"]);
    save(&mut h);
    let all = h.s.session.project().measurements.clone();
    assert_eq!((all[0].at, all[0].from), (Some(1.5e-3), None));
    assert_eq!((all[1].from, all[1].to), (Some(0.0), Some(1e-3)));
    assert_eq!(all[1].name, "Maximum of v(out) from 0 to 1m");
    h.wait(3);
    assert!(h.sees("3 V") && h.sees("2 V"), "{}", h.all());
    h.s.sim.new_measure = saved::Draft::of("x", 2, "v(out)", ["2m", "1m"]);
    save(&mut h);
    assert!(h.said.contains("greater"));
    assert_eq!(h.s.session.project().measurements.len(), 2);
}
/// Two values, a goal, an impedance, an eye, X-Y, power and the tables. Needs ngspice.
#[test]
fn the_newer_views_from_the_form() {
    if cc_spice::version().is_none() {
        return;
    }
    let mut s = state();
    let top = json!({"name": "Top", "kind": "max", "signal": "v(out)"});
    s.run("measure.set", top);
    let mut h = crate::pcb::tests::hand::Hand::new(s, tabs, action, show, "sim.run");
    h.wait(2);
    let done = |h: &mut crate::pcb::tests::hand::Hand, name: &str| {
        run_now(&mut h.s);
        h.wait(3);
        let sim = &h.s.sim;
        assert!(
            !sim.failure && sim.data.is_some(),
            "{name}: {:?} {:?}",
            h.s.notice,
            sim.log
        );
        h.shot(name);
    };
    let vary = |h: &mut crate::pcb::tests::hand::Hand, i: usize, what: &str, range: [&str; 3]| {
        h.s.sim.form.vary[i].what = what.into();
        h.wait(1);
        h.s.sim.form.vary[i].range = range.map(Into::into);
        h.s.sim.form.vary[i].log = false;
    };
    h.s.sim.form.kind = 0;
    h.s.sim.form.repeat = 1;
    h.s.sim.form.two = true;
    vary(&mut h, 0, "R1", ["1k", "5k", "9"]);
    vary(&mut h, 1, "V1", ["2", "10", "5"]);
    done(&mut h, "two-values");
    let f = h.s.sim.family.as_ref().unwrap();
    assert_eq!((f.runs.len(), h.s.sim.signals.len()), (45, 5));
    assert!(f.runs_csv().lines().count() == 46 && f.statistics_csv().contains("Top,V,45,"));
    assert!(f.curves_csv(&[]).is_err());
    h.s.sim.form.repeat = 3;
    h.s.sim.form.goal = "0.5".into();
    h.s.sim.form.measure = "Top".into();
    vary(&mut h, 0, "V1", ["0", "10", "9"]);
    done(&mut h, "goal");
    assert!(
        h.said.contains("gives") && h.s.sim.log.iter().any(|e| e.text.contains("gives")),
        "{:?}",
        h.said
    );
    h.s.sim.form.kind = 2;
    h.s.sim.form.repeat = 4;
    h.s.sim.form.output = "out".into();
    done(&mut h, "impedance");
    assert_eq!(h.s.sim.signal("z(out)").unwrap().unit, "dBΩ");
    assert!(h.s.sim.shown("z(out)"));
    // A square wave for the eye.
    let ids: Vec<_> = {
        let all =
            h.s.session
                .project()
                .sheets
                .values()
                .flat_map(|q| &q.symbols);
        all.filter(|y| y.1.designator == "V1")
            .map(|y| *y.0)
            .collect()
    };
    let value = json!({"value": "PULSE(0 5 0 20u 20u 80u 200u)"});
    h.s.run("schematic.set_fields", json!({"ids": ids, "fields": value}));
    h.s.sim.form.kind = 1;
    h.s.sim.form.repeat = 0;
    h.s.sim.form.tran = ["1u", "4m", "0"].map(Into::into);
    h.s.sim.side = 1;
    h.s.sim.view.kind = 2;
    h.s.sim.view.bit.clear();
    done(&mut h, "eye");
    assert!(
        h.sees("Eye height") && !h.s.sim.power.rows.is_empty(),
        "{}",
        h.all()
    );
    assert!((number(&h.s.sim.view.bit).unwrap() - 1e-4).abs() < 1e-6);
    assert!(!h.sees("closed"), "{}", h.all());
    h.s.sim.view.kind = 1;
    h.s.sim.view.x = "v(in)".into();
    h.wait(3);
    h.shot("xy");
}

/// A search keeps no curves, which is not the same as curves that are zero.
#[test]
fn a_search_in_an_ac_analysis_shows_its_own_curve() {
    if cc_spice::version().is_none() {
        return;
    }
    let mut s = example(1, EXAMPLES[1]);
    let corner = json!({"name": "corner", "kind": "upper_corner", "signal": "v(out)"});
    s.run("measure.set", corner);
    follow(&mut s);
    let f = &mut s.sim.form;
    (f.repeat, f.measure, f.goal) = (3, "corner".into(), "2k".into());
    f.vary[0].what = "C2".into();
    f.vary[0].range = ["1n", "100n", "10"].map(Into::into);
    f.vary[0].log = true;
    run_now(&mut s);
    let sim = &s.sim;
    assert!(!sim.log.iter().any(|e| e.text == NO_AC), "{:?}", sim.log);
    assert!(
        s.notice.as_ref().unwrap().contains("C2 = 4.0"),
        "{:?}",
        s.notice
    );
    assert!(sim.kind() == Some(Kind::Sweep) && sim.shown("corner"));
}
/// Only the request is looked at: nothing here reaches the clipboard of the computer.
#[test]
fn copy_picture_asks_for_one_picture() {
    let ctx = egui::Context::default();
    let mut s = state();
    finish_now(&mut s, &transient());
    frame(&ctx, &mut s, vec![]);
    let asked = |s: &mut AppState| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 640.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| show(ui, s));
        out.textures_delta.clear();
        let all = out.viewport_output.values().flat_map(|v| &v.commands);
        all.filter(|c| matches!(c, egui::ViewportCommand::Screenshot(_)))
            .count()
    };
    assert_eq!(asked(&mut s), 0);
    action(&mut s, "sim.picture");
    assert_eq!([asked(&mut s), asked(&mut s)], [1, 0]);
}
