//! Noise, transfer function, spectrum, sweeps, Monte Carlo and what a failure says.
use super::*;
use crate::study::{MonteCarlo, Report, Spread, Step, Study, monte_carlo, sweep};
use std::sync::atomic::{AtomicUsize, Ordering};

fn divider(v: &str, tolerance: &str) -> Project {
    let mut p = circuit(&[
        ("V", "V1", v, &[("1", "in"), ("2", "0")]),
        ("R", "R1", "1k", &[("1", "in"), ("2", "a/b+")]),
        ("R", "R2", "1k", &[("1", "a/b+"), ("2", "0")]),
    ]);
    for s in p.sheets.values_mut().flat_map(|s| s.symbols.values_mut()) {
        if s.designator.starts_with('R') {
            s.fields.insert("tolerance".into(), tolerance.into());
        }
    }
    p
}
fn measurement(kind: Measure, signal: &str) -> Measurement {
    Measurement {
        name: format!("{kind:?} of {signal}"),
        kind,
        signal: signal.into(),
        at: None,
        from: None,
        to: None,
    }
}
fn study<T>(p: &Project, a: &Analysis, m: &[Measurement], f: impl FnOnce(&Study) -> T) -> T {
    let progress = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let out = f(&Study {
        project: p,
        analysis: a,
        settings: Settings::default(),
        measure: m,
        signals: &["v(a/b+)".into()],
        cancel: &Cancel::default(),
        progress: &progress,
    });
    let [done, all] = progress.map(|p| p.load(Ordering::Relaxed));
    assert_eq!(done, all);
    out
}
const NOISE: fn(&str) -> Analysis = |source| Analysis::Noise {
    output: "A/B+".into(),
    source: source.into(),
    points_per_decade: 10,
    from_hz: 1.0,
    to_hz: 1e6,
};

#[test]
fn noise_of_a_divider() {
    // 500 Ω at 27 °C: sqrt(4 k T R). The source has no AC value.
    let r = solve(&divider("5", ""), &NOISE("V1"));
    let density = (4.0 * 1.380649e-23 * 300.15 * 500.0_f64).sqrt();
    assert_eq!((r.axis.as_str(), r.x.len()), ("noise", 61));
    near(r.vectors["onoise"][3], density, density * 1e-4);
    near(r.vectors["inoise"][3], density * 2.0, density * 1e-4);
    let f = |n: &str| r.figures[n].value;
    let total = density * 999_999_f64.sqrt();
    near(f("onoise_total"), total, total * 1e-3);
    near(f("noise(r1)"), total / 2_f64.sqrt(), total * 1e-3);
    assert_eq!(r.figures.len(), 4, "{:?}", r.figures);
    let m = measurement(Measure::Value, "onoise_total");
    near(
        measure::evaluate(&r, &m).unwrap().value,
        total,
        total * 1e-3,
    );
}
#[test]
fn transfer_function_of_a_divider() {
    let a = |output: &str, source: &str| Analysis::TransferFunction {
        output: output.into(),
        source: source.into(),
    };
    let p = divider("5", "");
    let r = solve(&p, &a("v(a/b+)", "v1"));
    let f = |n: &str| (r.figures[n].value, r.figures[n].unit.as_str());
    let close = |a: (f64, &str), b: (f64, &str)| {
        near(a.0, b.0, b.0 * 1e-6);
        assert_eq!(a.1, b.1);
    };
    close(f("gain"), (0.5, ""));
    close(f("input_impedance"), (2000.0, "Ω"));
    close(f("output_impedance"), (500.0, "Ω"));
    for (a, code) in [
        (a("none", "V1"), "spice.output"),
        (a("0", "V1"), "spice.output"),
        (a("in", "V9"), "spice.source"),
        (a("in\n.include /etc/passwd", "V1"), "spice.output"),
        (a("in", "V1\n.include /etc/passwd"), "spice.source"),
        (NOISE("V1 1 1\n.include x"), "spice.source"),
    ] {
        assert_eq!(deck(&p, &a).unwrap_err()[0].code, code);
    }
}
fn fft(window: &str) -> Analysis {
    Analysis::Fft {
        step: 2e-6,
        stop: 10e-3,
        start: 0.0,
        window: window.into(),
    }
}
#[test]
fn spectrum_of_a_square_wave() {
    let p = divider("PULSE(-1 1 0 1u 1u 499u 1m)", "");
    for window in crate::WINDOWS {
        let r = solve(&p, &fft(window));
        assert_eq!((r.axis.as_str(), r.x.len()), ("spectrum", 4097), "{window}");
        near(r.x[1], 100.0, 1e-6);
        // Harmonics of 4/π/k, halved by the divider.
        let first = measure::sample(&r.x, &r.vectors["v(a/b+)"], 1000.0).unwrap();
        near(first, 2.0 / std::f64::consts::PI, 2e-3);
        let odd: f64 = [3.0, 5.0, 7.0, 9.0].iter().map(|k: &f64| 1.0 / k / k).sum();
        let thd = measure::evaluate(&r, &measurement(Measure::Thd, "v(a/b+)")).unwrap();
        near(thd.value, odd.sqrt() * 100.0, 0.2);
        assert!(r.vectors.contains_key("i(r1.1)") && r.phase.is_empty());
    }
    // A constant part, however large, is no fundamental.
    for (dc, window) in [0, 1, 5, 50]
        .into_iter()
        .flat_map(|dc| crate::WINDOWS.map(|w| (dc, w)))
    {
        let sine = solve(&divider(&format!("SIN({dc} 1 1k)"), ""), &fft(window));
        let d = measure::distortion(&sine.x, &sine.vectors["v(a/b+)"], None, window).unwrap();
        let (thd, base) = (d.percent, d.base);
        assert_eq!((d.note, sine.window.as_str()), (None, window));
        assert!(
            thd < 0.05 && (base - 1000.0).abs() < 1.0,
            "{dc} {window}: {thd} {base}"
        );
    }
    assert_eq!(deck(&p, &fft("x")).unwrap_err()[0].code, "spice.fft");
}
#[test]
fn the_axis_of_a_spectrum_is_right_in_every_ngspice() {
    let (script, bin) = spectrum_script("none 0 1.5e-3 5e-4").unwrap();
    assert!(script.contains("linearize") && (bin - 500.0).abs() < 1e-9);
    // As ngspice 45 writes it for 8192 samples: one interval short.
    let mut x: Vec<f64> = (0..4097)
        .map(|i| f64::from(i) * 100.0 * 8192.0 / 8191.0)
        .collect();
    spectrum_axis(&mut x, 100.0);
    assert!((x[1] - 100.0).abs() < 1e-9 && (x[4096] - 409_600.0).abs() < 1e-6);
    // Something else is not ours to correct.
    let mut other = vec![0.0, 70.0, 140.0];
    spectrum_axis(&mut other, 100.0);
    assert_eq!(other, [0.0, 70.0, 140.0]);
}
#[test]
fn only_our_own_requests_reach_the_command_script() {
    let run = |request: &str| {
        let d = format!("t\n{SPECTRUM}{request}\nV1 a 0 1\nR1 a 0 1\n.tran 1u 1m\n.end\n");
        crate::run(&d, &Cancel::default())
    };
    for bad in [
        "hanning 0 1e-3",
        "hanning 0 1e-3 1e-6 5",
        "hanning 0 1e-3 nan",
        "shell 0 1e-3 1e-6",
        "hanning;shell 0 1e-3 1e-6",
        "hanning 0 1e-3 1e-6;shell",
        "",
    ] {
        assert!(run(bad).unwrap_err().contains("bad spectrum"), "{bad}");
    }
    assert!(run("hanning 0 9.99e-4 1e-6").is_ok());
    // A model cannot bring its own analysis or its own request.
    for card in [
        ".noise v(1) V1 dec 1 1 10",
        ".tf v(1) V1",
        ".four 1k v(1)",
        ".meas tran x max v(1)",
        ".save all",
        ".print tran v(1)",
    ] {
        assert!(check::clean(card, false).is_err(), "{card}");
    }
    for card in [
        ".four 1k v(1)",
        ".meas tran x max v(1)",
        ".plot v(1)",
        ".sens v(1)",
    ] {
        assert!(check::clean(card, true).is_err(), "{card}");
    }
    let hidden = check::clean(&format!("{SPECTRUM}none 0 1 1\n.param a=1"), false).unwrap();
    assert_eq!(hidden, [".param a=1"]);
    // The settings are numbers and a word of ours.
    let set = |s: &str| serde_json::from_str::<Settings>(s);
    assert!(set(r#"{"method": "gear\n.include x"}"#).is_err());
    assert!(set(r#"{"sourcepath": "x"}"#).is_err());
    let p = divider("5", "");
    for bad in [
        r#"{"reltol": 1}"#,
        r#"{"gmin": 0}"#,
        r#"{"temperature": -300}"#,
    ] {
        let e = deck_with(&p, &Analysis::Op, &set(bad).unwrap()).unwrap_err();
        assert_eq!(e[0].code, "spice.settings");
    }
    let all = r#"{"method": "gear", "reltol": 0.01, "gmin": 1e-10, "temperature": 85}"#;
    let d = deck_with(&p, &Analysis::Op, &set(all).unwrap()).unwrap();
    assert!(d.contains("method=gear") && d.contains(".temp 8.5e1"));
    assert!(crate::run(&d, &Cancel::default()).is_ok());
}

fn sample_sweep(p: &Project, what: &str, steps: &[Step]) -> Result<Report, String> {
    let m = [measurement(Measure::Value, "v(a/b+)")];
    study(p, &Analysis::Op, &m, |s| sweep(s, what, steps))
}
#[test]
fn sweeps_of_a_part_a_source_and_the_temperature() {
    let p = divider("DC 5 AC 1", "");
    let n = |v: &[f64]| v.iter().map(|v| Step::Number(*v)).collect::<Vec<_>>();
    let r = sample_sweep(&p, "r2", &n(&[1e3, 4e3, 0.0025])).unwrap();
    let got: Vec<f64> = r.runs.iter().map(|r| r.measures[0].unwrap()).collect();
    for (g, w) in got.iter().zip([2.5, 4.0, 5.0 * 0.0025 / 1000.0025]) {
        near(*g, w, 1e-6);
    }
    let m = &r.measurements[0];
    assert_eq!((m.unit.as_str(), m.count), ("V", 3));
    assert_eq!(m.max_run.as_deref(), Some("R2 = 4kΩ"));
    let r = sample_sweep(&p, "V1", &n(&[2.0, 8.0])).unwrap();
    near(r.runs[1].measures[0].unwrap(), 4.0, 1e-6);
    let r = sample_sweep(&p, "R1", &[Step::Text("3k".into())]).unwrap();
    near(r.runs[0].measures[0].unwrap(), 1.25, 1e-6);
    assert_eq!(r.runs[0].at, Some(3e3));
    // A diode-connected transistor is the thermometer.
    let q = circuit(&[
        ("I", "I1", "1m", &[("1", "0"), ("2", "a/b+")]),
        (
            "2N3904",
            "Q1",
            "",
            &[("1", "a/b+"), ("2", "0"), ("3", "a/b+")],
        ),
    ]);
    let r = sample_sweep(&q, "temperature", &n(&[0.0, 100.0])).unwrap();
    let v: Vec<f64> = r.runs.iter().map(|r| r.measures[0].unwrap()).collect();
    near((v[1] - v[0]) / 100.0, -1.8e-3, 0.6e-3);
    // What cannot be swept is said, and one failing run does not hide the others.
    assert!(
        sample_sweep(&q, "Q1", &n(&[1.0]))
            .unwrap_err()
            .contains("no value")
    );
    assert!(
        sample_sweep(&p, "R9", &n(&[1.0]))
            .unwrap_err()
            .contains("not a part")
    );
    let wave = divider("SIN(0 1 1k)", "");
    assert!(
        sample_sweep(&wave, "V1", &n(&[1.0]))
            .unwrap_err()
            .contains("waveform")
    );
    let steps = [
        Step::Number(1e3),
        Step::Text("1k\n.include /etc/passwd".into()),
    ];
    let r = sample_sweep(&p, "R1", &steps).unwrap();
    assert_eq!((r.failed, r.measurements[0].count), (1, 1));
    assert!(r.runs[1].error.as_ref().unwrap().contains("single line"));
}
#[test]
fn a_family_of_curves_keeps_its_peaks() {
    let p = divider("PULSE(0 10 500u 1n 1n 10n 1)", "");
    let a = Analysis::Transient {
        step: 1e-7,
        stop: 1e-3,
        start: 0.0,
    };
    let steps: Vec<Step> = (1..=40).map(|k| Step::Number(f64::from(k) * 1e3)).collect();
    let m = [measurement(Measure::Max, "v(a/b+)")];
    let r = study(&p, &a, &m, |s| sweep(s, "R2", &steps)).unwrap();
    assert_eq!(r.axis, "time");
    for run in &r.runs {
        let y = &run.vectors["v(a/b+)"];
        assert!(y.len() == run.x.len() && y.len() <= 10_100, "{}", y.len());
        let peak = y.iter().copied().fold(0.0, f64::max);
        near(peak, run.measures[0].unwrap(), 1e-9);
        assert!(run.x.windows(2).all(|w| w[0] < w[1]));
    }
}
#[test]
fn monte_carlo_of_a_divider() {
    let ask = |spread, seed, worst| MonteCarlo {
        runs: 60,
        seed,
        spread,
        defaults: BTreeMap::new(),
        worst,
    };
    let m = [
        measurement(Measure::Value, "v(a/b+)"),
        measurement(Measure::Value, "v(in)"),
    ];
    let go = |p: &Project, q: MonteCarlo| study(p, &Analysis::Op, &m, |s| monte_carlo(s, &q));
    let p = divider("5", "±3 %");
    let r = go(&p, ask(Spread::Gaussian, 7, true)).unwrap();
    assert_eq!(
        r.tolerances,
        BTreeMap::from([("R1".into(), 3.0), ("R2".into(), 3.0)])
    );
    let s = &r.measurements[0];
    assert_eq!((r.runs.len(), s.count), (61, 60));
    near(s.nominal.unwrap(), 2.5, 1e-6);
    // Each resistor has a deviation of 1 % and moves the output by a quarter of the input times that.
    near(s.sigma.unwrap(), 5.0 / 4.0 * 0.01 * 2_f64.sqrt(), 0.004);
    let w = s.worst.as_ref().unwrap();
    near(w.max.unwrap(), 5.0 * 1.03 / 2.0, 1e-6);
    near(w.min.unwrap(), 5.0 * 0.97 / 2.0, 1e-6);
    assert!(s.min.unwrap() > w.min.unwrap() && s.max.unwrap() < w.max.unwrap());
    assert_eq!(w.parts.len(), 2);
    assert_eq!(
        s.histogram.as_ref().unwrap().counts.iter().sum::<usize>(),
        60
    );
    // The input does not depend on the resistors.
    let fixed = &r.measurements[1];
    assert!(fixed.sigma.unwrap() < 1e-12 && fixed.histogram.is_none());
    // The seed decides everything.
    let again = go(&p, ask(Spread::Gaussian, 7, true)).unwrap();
    assert_eq!(again, r);
    let other = go(&p, ask(Spread::Uniform, 7, false)).unwrap();
    assert!(other.measurements[0].worst.is_none());
    let sigma = 5.0 / 4.0 * 0.03 / 3_f64.sqrt() * 2_f64.sqrt();
    near(other.measurements[0].sigma.unwrap(), sigma, 0.006);
    // Without a field the usual 1 % counts, and "0" is exact.
    assert_eq!(
        go(&divider("5", ""), ask(Spread::Uniform, 1, false))
            .unwrap()
            .tolerances["R1"],
        1.0
    );
    assert!(
        go(&divider("5", "0"), ask(Spread::Uniform, 1, false))
            .unwrap_err()
            .contains("tolerance")
    );
    assert!(
        go(&divider("5", "J"), ask(Spread::Uniform, 1, false))
            .unwrap_err()
            .contains("1%")
    );
}
#[test]
fn a_failure_names_the_parts_and_what_to_try() {
    let p = circuit(&[
        ("V", "V1", "5", &[("1", "a/b"), ("2", "0")]),
        ("V", "V2", "3", &[("1", "a/b"), ("2", "0")]),
        ("R", "R1", "1k", &[("1", "a/b"), ("2", "0")]),
    ]);
    let e = run(&deck(&p, &Analysis::Op).unwrap(), &Cancel::default()).unwrap_err();
    let hint = e
        .lines()
        .find(|l| l.starts_with("hint: "))
        .unwrap_or_else(|| panic!("{e}"));
    assert!(
        hint.contains("V1") && hint.contains("V2") && hint.contains("loop"),
        "{hint}"
    );
    let deck = "* cc:vector v(a_b) + v(A/b)\n* cc:vector i(vpin.q1.2) + i(Q1.3)\n";
    let hint = |log: &str| trouble::explain(log, deck);
    let h = hint("doAnalyses: TRAN:  Timestep too small; time = 1e-6, timestep = 1e-18: trouble with node \"a_b\"").unwrap();
    assert!(h.contains("net A/b") && h.contains("gear"), "{h}");
    let h = hint("singular matrix:  check node pin.q1.2").unwrap();
    assert!(h.contains("Q1 (pin 3)") && h.contains("DC path"), "{h}");
    let h = hint(
        "OP:  Timestep too small; trouble with qx-instance q1\nLast Node Voltages\nx.q1.b nan nan",
    )
    .unwrap();
    assert!(h.contains("at Q1, inside Q1."), "{h}");
    assert_eq!(hint("Note: Transient op finished successfully"), None);
}
