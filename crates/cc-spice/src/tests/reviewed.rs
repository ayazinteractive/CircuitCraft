//! What an independent review found, with real ngspice.
use super::*;
use crate::study::{MonteCarlo, Report, Spread, Step, Study, monte_carlo, sweep};
use std::sync::atomic::AtomicUsize;

fn measurement(kind: Measure, signal: &str) -> Measurement {
    Measurement {
        name: "m".into(),
        kind,
        signal: signal.into(),
        at: None,
        from: None,
        to: None,
    }
}
fn ac(points_per_decade: u32) -> Analysis {
    Analysis::Ac {
        points_per_decade,
        from_hz: 10.0,
        to_hz: 1e5,
    }
}

#[test]
fn a_run_that_never_ends_is_stopped_before_it_fills_the_disk() {
    let started = std::time::Instant::now();
    let e = run(
        "t\nV1 a 0 SIN(0 1 1k)\nR1 a 0 1k\n.tran 1n 100 0 1n\n.end\n",
        &Cancel::default(),
    )
    .unwrap_err();
    // ngspice for Windows sees by itself that the memory is too small.
    let itself = cfg!(windows) && e.contains("memory required");
    assert!(
        itself || e.contains("results") && e.contains("connect"),
        "{e}"
    );
    assert!(started.elapsed() < Duration::from_secs(60));
    // Of a study not every run is tried.
    let p = samples::divider();
    let a = Analysis::Transient {
        step: 1e-9,
        stop: 1e-2,
        start: 0.0,
    };
    let progress = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let s = Study {
        project: &p,
        analysis: &a,
        settings: Settings::default(),
        measure: &[measurement(Measure::Max, "v(in)")],
        signals: &[],
        cancel: &Cancel::default(),
        progress: &progress,
    };
    let steps: Vec<Step> = (1..=100).map(|v| Step::Number(f64::from(v))).collect();
    let e = sweep(&s, "V1", &steps).unwrap_err();
    assert!(e.contains("results of one run"), "{e}");
    assert!(progress[0].load(std::sync::atomic::Ordering::Relaxed) < 20);
}

/// All names that real ngspice 47 was seen to handle in another way, out of 8383 words that stand in its program.
#[test]
fn nets_named_like_words_of_the_simulator() {
    let words = [
        "temper",
        "TIME",
        "Frequency",
        "onoise",
        "inoise",
        "onoise_spectrum",
        "inoise_spectrum",
        "onoise_total",
        "inoise_total",
        "onoise_total_r1",
        "onoise_x",
        "i-sweep",
        "v-sweep",
        "temp-sweep",
        "res-sweep",
        "speedcheck",
        "deltacheck",
        "lin-tstep",
        "lin-tstart",
        "lin-tstop",
        "probe_int_",
        "xprobe_int_1",
        "transfer_function",
        "gain",
        "all",
        "e",
        "pi",
        "hertz",
        "temp",
        "1k",
        "5",
    ];
    let source = "DC 4 AC 4 SIN(4 1 1k)";
    let nets: Vec<_> = words.iter().map(|w| [("1", *w), ("2", "0")]).collect();
    let feeds: Vec<_> = words.iter().map(|w| [("1", "in"), ("2", *w)]).collect();
    let names: Vec<_> = (0..words.len())
        .map(|i| [format!("R{i}a"), format!("R{i}b")])
        .collect();
    let mut rows: Vec<Row> = vec![("V", "V1", source, &[("1", "in"), ("2", "0")])];
    for i in 0..words.len() {
        rows.push(("R", &names[i][0], "1k", &feeds[i]));
        rows.push(("R", &names[i][1], "3k", &nets[i]));
    }
    let p = circuit(&rows);
    let fft = Analysis::Fft {
        step: 1e-5,
        stop: 1e-2,
        start: 0.0,
        window: "none".into(),
    };
    let sweep = Analysis::DcSweep {
        source: "V1".into(),
        from: 0.0,
        to: 4.0,
        step: 1.0,
    };
    let tran = Analysis::Transient {
        step: 1e-5,
        stop: 1e-3,
        start: 0.0,
    };
    for a in [Analysis::Op, tran, ac(3), sweep, fft] {
        let r = solve(&p, &a);
        for w in words {
            let v = r
                .vectors
                .get(&format!("v({})", w.to_lowercase()))
                .unwrap_or_else(|| panic!("{a:?} {w}"));
            for (v, input) in v.iter().zip(&r.vectors["v(in)"]) {
                near(*v, input * 0.75, 1e-6);
            }
        }
        assert!(
            r.vectors.keys().all(|k| !k.contains("net_")),
            "{:?}",
            r.vectors.keys()
        );
    }
    for w in words {
        let output = w.to_string();
        let a = Analysis::TransferFunction {
            output: output.clone(),
            source: "V1".into(),
        };
        near(solve(&p, &a).figures["gain"].value, 0.75, 1e-6);
        let a = Analysis::Noise {
            output,
            source: "V1".into(),
            points_per_decade: 1,
            from_hz: 1.0,
            to_hz: 10.0,
        };
        let r = solve(&p, &a);
        assert!(
            r.vectors["onoise"][0] > 0.0 && r.x.len() == 2 && r.x[0] == 1.0,
            "{w} {:?}",
            r.x
        );
    }
}
#[test]
fn temper_is_no_node_of_a_card() {
    for bad in [
        "R1 a temper 1k",
        "R1 a TEMPER 1k",
        "R1 a=temper 0 1k",
        "R1 (a,temper) 1k",
        "D1 a 0 temper",
        "X1 a temper s PARAMS: x=1",
        "E1 a 0 POLY(1) temper 0 0 1",
        "E1 a 0 temper 0 2",
        "B1 a 0 V=2*v(temper)",
        "B1 a 0 V=v(b, temper )",
        "B1 a 0 V=v (temper)",
        "S1 a 0 temper 0 sw",
        ".subckt s temper",
        ".subckt s a temper PARAMS: b=1",
        ".global temper",
        "R1 a\n+ temper 1k",
    ] {
        let e = check::clean(bad, false).unwrap_err();
        assert!(e.contains("rename it"), "{e}");
    }
    for good in [
        "R1 a b {1k*(1+0.001*(temper-27))}",
        "R1 a b R='temper*2'",
        "B1 a 0 V=limit(temper,0,1)*v(a)",
        "B1 a 0 V = 2 * temper",
        "X1 a b s PARAMS: temper=5",
        ".subckt s a b PARAMS: temper=3",
        ".param temper=5",
        ".param x={temper}",
        "R1 a tempers 1k",
        "D1 a xv.temper d",
    ] {
        assert!(check::clean(good, false).is_ok(), "{good}");
    }
}

fn monte(p: &Project, a: &Analysis, m: &[Measurement], usual: &[(char, f64)]) -> Report {
    let progress = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let ask = MonteCarlo {
        runs: 20,
        seed: 1,
        spread: Spread::Uniform,
        defaults: usual.iter().copied().collect(),
        worst: true,
    };
    let s = Study {
        project: p,
        analysis: a,
        settings: Settings::default(),
        measure: m,
        signals: &[],
        cancel: &Cancel::default(),
        progress: &progress,
    };
    monte_carlo(&s, &ask).unwrap()
}
#[test]
fn the_worst_case_near_a_peak() {
    // The power of a matched load is the highest at the nominal value: both ends of R2 lower it.
    let p = circuit(&[
        ("V", "V1", "2", &[("1", "in"), ("2", "0")]),
        ("R", "R1", "1k", &[("1", "in"), ("2", "out")]),
        ("R", "R2", "1k", &[("1", "out"), ("2", "0")]),
    ]);
    let power = measurement(Measure::Value, "v(out)*i(R2.1)");
    let volts = measurement(Measure::Value, "v(out)");
    let r = monte(&p, &Analysis::Op, &[power, volts], &[('R', 20.0)]);
    let at = |a: f64, b: f64| 4.0 * b / (a + b).powi(2);
    let w = r.measurements[0].worst.as_ref().unwrap();
    let (min, max) = (w.min.unwrap(), w.max.unwrap());
    // The source resistor alone goes one way: the best is at its lower end.
    assert!(
        max >= at(800.0, 1000.0) - 1e-9 && max <= at(800.0, 800.0) + 1e-9,
        "{max}"
    );
    assert!(min <= at(1200.0, 800.0) + 1e-9, "{min}");
    let m = &r.measurements[0];
    assert!(min <= m.min.unwrap() && max >= m.max.unwrap() && min < max);
    assert!(
        r.notes
            .iter()
            .any(|n| n.contains("not certain") && n.contains("R2")),
        "{:?}",
        r.notes
    );
    // A plain divider is certain.
    let w = r.measurements[1].worst.as_ref().unwrap();
    near(w.max.unwrap(), 2.0 * 0.6, 1e-6);
    near(w.min.unwrap(), 2.0 * 0.4, 1e-6);
    assert_eq!(r.notes.len(), 1, "{:?}", r.notes);
}
#[test]
fn a_tolerance_that_is_not_used_is_said() {
    let mut p = circuit(&[
        ("V", "V1", "5", &[("1", "in"), ("2", "0")]),
        ("R", "R1", "1k", &[("1", "in"), ("2", "b")]),
        ("2N3904", "Q1", "", &[("1", "b"), ("2", "0"), ("3", "b")]),
    ]);
    for s in p.sheets.values_mut().flat_map(|s| s.symbols.values_mut()) {
        if s.designator == "Q1" {
            s.fields.insert("tolerance".into(), "5%".into());
        }
    }
    let m = [measurement(Measure::Value, "v(b)")];
    let r = monte(&p, &Analysis::Op, &m, &[]);
    assert!(
        r.notes
            .iter()
            .any(|n| n.starts_with("Q1: its tolerance 5%")),
        "{:?}",
        r.notes
    );
}
#[test]
fn distortion_needs_enough_periods() {
    let p = circuit(&[
        ("V", "V1", "SIN(0 1 100)", &[("1", "a"), ("2", "0")]),
        ("R", "R1", "1k", &[("1", "a"), ("2", "0")]),
    ]);
    let thd = |window: &str, stop: f64| {
        let a = Analysis::Fft {
            step: 1e-5,
            stop,
            start: 0.0,
            window: window.into(),
        };
        let r = solve(&p, &a);
        assert!(r.log.iter().all(|l| !l.contains("lin-t")), "{:?}", r.log);
        measure::evaluate(&r, &measurement(Measure::Thd, "v(a)"))
    };
    for window in ["hanning", "hamming", "blackman", "flattop"] {
        let e = thd(window, 10e-3).unwrap_err();
        assert!(e.contains("periods") && e.contains(window), "{e}");
        let good = thd(window, 100e-3).unwrap();
        assert!(
            good.value < 0.05 && good.note.is_none(),
            "{window} {good:?}"
        );
        for stop in [52e-3, 55e-3, 57e-3] {
            if let Ok(f) = thd(window, stop) {
                assert!(f.value < 3.0 && f.note.is_some(), "{window} {stop} {f:?}");
            }
        }
    }
    // Whole periods need no window; others are said.
    let one = thd("none", 10e-3).unwrap();
    assert!(one.value < 0.05 && one.note.unwrap().contains("one period"));
    for stop in [20e-3, 50e-3] {
        let f = thd("none", stop).unwrap();
        assert!(f.value < 0.05 && f.note.is_none(), "{f:?}");
    }
    for stop in [23e-3, 45e-3, 101e-3] {
        let f = thd("none", stop).unwrap();
        assert!(
            f.note.is_some_and(|n| n.contains("whole periods")),
            "{stop}"
        );
    }
}
#[test]
fn the_bandwidth_of_a_resonance() {
    // 10 mH and 47 nF: 7341 Hz, between two samples; R over the impedance of 461 Ω is the quality.
    let mut p = circuit(&[
        ("I", "I1", "0 AC 1", &[("1", "0"), ("2", "a")]),
        ("L", "L1", "10m", &[("1", "a"), ("2", "0")]),
        ("C", "C1", "47n", &[("1", "a"), ("2", "0")]),
        ("R", "R1", "3k", &[("1", "a"), ("2", "0")]),
    ]);
    p.name = "tank".into();
    let want = 1.0 / (2.0 * std::f64::consts::PI * 3e3 * 47e-9);
    for n in [10, 20, 200] {
        let r = solve(&p, &ac(n));
        let get = |k| measure::evaluate(&r, &measurement(k, "v(a)")).unwrap();
        let (width, gain) = (get(Measure::Bandwidth), get(Measure::Gain));
        near(width.value, want, 0.005 * want);
        near(gain.value, 20.0 * 3e3_f64.log10(), 0.01);
        assert_eq!(width.note.is_some(), n < 200, "{n} {width:?}");
    }
}
#[test]
fn a_noisy_part_keeps_its_name() {
    let p = circuit(&[
        ("V", "V1", "5", &[("1", "in"), ("2", "0")]),
        ("R", "HEAT", "1k", &[("1", "in"), ("2", "a")]),
        ("R", "R2", "1k", &[("1", "a"), ("2", "0")]),
    ]);
    let a = Analysis::Noise {
        output: "a".into(),
        source: "V1".into(),
        points_per_decade: 5,
        from_hz: 1.0,
        to_hz: 1e3,
    };
    let r = solve(&p, &a);
    near(
        r.figures["noise(heat)"].value / r.figures["noise(r2)"].value,
        1.0,
        1e-6,
    );
    assert_eq!(r.figures.len(), 4, "{:?}", r.figures);
}
