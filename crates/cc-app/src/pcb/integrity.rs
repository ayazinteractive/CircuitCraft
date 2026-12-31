//! Power and signal integrity in the right dock: what is asked, the figures, and their map over the board.
use super::*;
use cc_engine::{Access, CommandError};
use cc_ui::table::{Column, table};
use egui::{Mesh, Shape, Stroke, Ui, vec2};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

type Answer = Result<Value, CommandError>;
/// A pad with its volts or amperes.
#[derive(Clone, PartialEq)]
struct End {
    pad: String,
    load: bool,
    value: f64,
}
/// The sources and loads of a net as they are typed, before `pi.set` stores them.
#[derive(Clone, PartialEq)]
struct Draft {
    net: NetName,
    ends: Vec<End>,
    temperature: f64,
    rise: f64,
    max_drop: f64,
}
struct Job {
    base: Arc<Project>,
    power: bool,
    cancel: Cancel,
    rx: Receiver<Answer>,
}
/// Colored squares in board coordinates.
struct Layered {
    layer: LayerId,
    /// Two corners, volts lost, amperes per mm.
    cells: Vec<([Pt; 2], f64, f64)>,
}
struct Power {
    base: Arc<Project>,
    v: Value,
    map: Vec<Layered>,
    /// The scale ends here, for the drop in mV and for A/mm.
    most: [f64; 2],
}
#[derive(Default)]
pub struct Form {
    open: bool,
    /// Power, then signals.
    page: usize,
    draft: Option<Draft>,
    /// The pad to be added: which, what it is and its value.
    add: (usize, usize, Option<f64>),
    /// Drop or current density.
    shown: usize,
    job: Option<Job>,
    power: Option<Power>,
    signals: Option<(Arc<Project>, Value)>,
    failed: Option<(bool, String)>,
    /// The line that was clicked.
    row: Option<usize>,
}
pub fn is_open() -> bool {
    local(|l| l.integrity.open)
}
pub fn toggle() {
    local(|l| {
        l.integrity.open = !l.integrity.open;
        if let Some(j) = l.integrity.job.take() {
            j.cancel.cancel();
        }
    });
}
fn stored(p: &Project, net: &NetName) -> Draft {
    let b = p.board.as_ref();
    let own = p.integrity.power.iter().find(|x| x.net == *net);
    let ends = own.into_iter().flat_map(|x| {
        let both = x
            .sources
            .iter()
            .map(|t| (t, false))
            .chain(x.loads.iter().map(|t| (t, true)));
        both.filter_map(|(t, load)| {
            let f = b?.footprints.get(&t.footprint)?;
            Some(End {
                pad: format!("{}.{}", f.designator, t.pad),
                load,
                value: t.value,
            })
        })
    });
    Draft {
        net: net.clone(),
        ends: ends.collect(),
        temperature: own.map_or(40.0, |x| x.temperature),
        rise: own.map_or(10.0, |x| x.rise),
        max_drop: own.and_then(|x| x.max_drop).unwrap_or(0.0),
    }
}
fn pads(b: &Board, net: &NetName) -> Vec<String> {
    let all = b.footprints.values();
    let own = all.flat_map(|f| {
        f.nets
            .iter()
            .filter(|n| n.1 == net)
            .map(|n| format!("{}.{}", f.designator, n.0))
    });
    let mut v: Vec<String> = own.collect();
    v.sort();
    v
}
impl Form {
    fn start(
        &mut self,
        ctx: &egui::Context,
        s: &mut AppState,
        power: bool,
        cmds: Vec<(String, Value)>,
    ) {
        let (tx, rx) = channel();
        let (cancel, mut copy, wake) = (Cancel::default(), s.session.clone(), ctx.clone());
        let access = Access {
            cancel: cancel.clone(),
            ..Default::default()
        };
        self.failed = None;
        self.row = None;
        self.job = Some(Job {
            base: s.session.project().clone(),
            power,
            cancel,
            rx,
        });
        std::thread::spawn(move || {
            let mut out = Ok(Value::Null);
            for (id, p) in cmds {
                out = copy.execute_with(&id, &p, &access);
                if out.is_err() {
                    break;
                }
            }
            let _ = tx.send(out);
            wake.request_repaint();
        });
    }
    fn poll(&mut self, s: &mut AppState) {
        let Some(j) = &self.job else { return };
        let got = match j.rx.try_recv() {
            Err(TryRecvError::Empty) => {
                if !Arc::ptr_eq(&j.base, s.session.project()) {
                    j.cancel.cancel();
                }
                return;
            }
            Err(TryRecvError::Disconnected) => None,
            Ok(v) => Some(v),
        };
        let Some(j) = self.job.take() else { return };
        match got {
            Some(Ok(v)) if j.power => {
                let p = Power::new(j.base, v);
                // The map is on the layers of this net.
                if let Some(l) = p
                    .map
                    .first()
                    .filter(|_| !p.map.iter().any(|m| m.layer == s.board.active))
                {
                    s.board.active = l.layer;
                }
                self.power = Some(p);
            }
            Some(Ok(v)) => self.signals = Some((j.base, v)),
            Some(Err(e)) if e.code == "cancelled" => {}
            Some(Err(e)) => self.failed = Some((j.power, e.message)),
            None => {
                self.failed = Some((
                    j.power,
                    "The check stopped unexpectedly. Run it again.".into(),
                ))
            }
        }
    }
}
impl Power {
    fn new(base: Arc<Project>, mut v: Value) -> Self {
        let net = &mut v["nets"][0];
        let feed = net["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["volts"].as_f64());
        let feed = feed.fold(f64::NEG_INFINITY, f64::max);
        let raw = net["map"].take();
        let map: Vec<Layered> = raw
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let lines = |k: &str| serde_json::from_value::<Vec<i64>>(m[k].clone()).ok();
                let (columns, rows) = (lines("columns")?, lines("rows")?);
                let corner = |i: usize, j: usize| Some(Pt::new(*columns.get(i)?, *rows.get(j)?));
                let one = |c: &Value| {
                    let (i, j) = (c[0].as_u64()? as usize, c[1].as_u64()? as usize);
                    let ends = [corner(i, j)?, corner(i + 1, j + 1)?];
                    Some((ends, (feed - c[2].as_f64()?).abs(), c[3].as_f64()?))
                };
                let cells = m["cells"].as_array()?.iter().filter_map(one).collect();
                let layer = serde_json::from_value(m["layer"].clone()).ok()?;
                Some(Layered { layer, cells })
            })
            .collect();
        let all = || map.iter().flat_map(|m| &m.cells);
        let drop = all().map(|c| c.1).fold(0.0, f64::max);
        // The few cells at the edge of a pad would take the whole scale.
        let mut dense: Vec<f64> = all().map(|c| c.2).collect();
        dense.sort_by(f64::total_cmp);
        let dense = dense.get(dense.len() * 99 / 100).copied().unwrap_or(0.0);
        Power {
            base,
            v,
            map,
            most: [drop * 1e3, dense],
        }
    }
}
/// From little to much.
fn heat(share: f64) -> Color32 {
    let t = Tokens::dark();
    let s = share.clamp(0.0, 1.0) as f32 * 2.0;
    if s < 1.0 {
        t.accent.lerp_to_gamma(t.warning, s)
    } else {
        t.warning.lerp_to_gamma(t.error, s - 1.0)
    }
}
fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}
fn figure(v: f64) -> String {
    match v.abs() {
        x if x >= 100.0 => format!("{v:.0}"),
        x if x >= 10.0 => format!("{v:.1}"),
        x if x >= 0.1 || x == 0.0 => format!("{v:.2}"),
        _ => format!("{v:.3}"),
    }
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn place(v: &Value) -> Option<Pt> {
    serde_json::from_value(v["at"].clone()).ok()
}
fn col(title: &str, share: f32, number: bool) -> Column<'_> {
    Column {
        title,
        share,
        number,
    }
}

/// The right dock while it is open.
pub fn show(ui: &mut Ui, s: &mut AppState, b: Option<&Board>) {
    let mut f = local(|l| std::mem::take(&mut l.integrity));
    f.poll(s);
    let mut page = f.page;
    dock::tabs(ui, &["Power", "Signals"], &mut page);
    if page != f.page {
        (f.page, f.row) = (page, None);
    }
    egui::ScrollArea::vertical()
        .id_salt(("integrity", page))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            match b {
                None => _ = dock::empty(ui, "There is no board yet.", None),
                Some(b) if f.page == 0 => power(ui, s, b, &mut f),
                Some(_) => signals(ui, s, &mut f),
            }
            dock::section(ui, "Done", |ui| {
                if forms::push_button(ui, "Back to properties", false) {
                    f.open = false;
                }
            });
        });
    local(|l| l.integrity = f);
}
/// The button, or what runs now with a way to stop it. `true`: start.
fn main_button(ui: &mut Ui, f: &Form, text: &str, power: bool, ready: bool) -> bool {
    let mut start = false;
    if let Some(j) = &f.job {
        shell::progress(
            ui,
            if j.power {
                "Solving with ngspice…"
            } else {
                "Checking the signals…"
            },
        );
        if forms::push_button(ui, "Stop", false) {
            j.cancel.cancel();
        }
    } else {
        ui.add_enabled_ui(ready, |ui| start = forms::push_button(ui, text, true));
    }
    if let Some((_, e)) = f.failed.as_ref().filter(|e| e.0 == power) {
        dock::note(ui, Tone::Error, e);
    }
    start
}
fn power(ui: &mut Ui, s: &mut AppState, b: &Board, f: &mut Form) {
    let p = s.session.project().clone();
    // The nets that were set, then the others.
    let mut nets: Vec<NetName> = p.integrity.power.iter().map(|x| x.net.clone()).collect();
    let others: BTreeSet<&NetName> = b
        .footprints
        .values()
        .flat_map(|f| f.nets.values())
        .collect();
    nets.extend(
        others
            .into_iter()
            .filter(|n| !p.integrity.power.iter().any(|x| x.net == **n))
            .cloned(),
    );
    if nets.is_empty() {
        dock::empty(ui, "No pad on the board belongs to a net.", None);
        return;
    }
    let first = selected_net(s).filter(|n| nets.contains(n) && p.integrity.power.is_empty());
    let first = first.unwrap_or_else(|| nets[0].clone());
    let mut d = f
        .draft
        .take()
        .filter(|d| nets.contains(&d.net))
        .unwrap_or_else(|| stored(&p, &first));
    let own = pads(b, &d.net);
    dock::section(ui, "Sources and loads", |ui| {
        let labels: Vec<&str> = nets.iter().map(net_label).collect();
        let mut i = nets.iter().position(|n| *n == d.net).unwrap_or(0);
        if forms::choice_row(ui, "Net", &labels, &mut i) {
            d = stored(&p, &nets[i]);
            f.add = Default::default();
        }
        let mut gone = None;
        for (i, e) in d.ends.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.allocate_ui(vec2(ui.available_width() - 40.0, Tokens::CONTROL), |ui| {
                    let mut v = Some(e.value);
                    forms::number_row(ui, &e.pad, &mut v, if e.load { "A" } else { "V" });
                    e.value = v.unwrap_or(e.value);
                });
                if forms::icon_push(ui, "delete", &format!("Remove {}", e.pad)) {
                    gone = Some(i);
                }
            });
        }
        if let Some(i) = gone {
            d.ends.remove(i);
        }
        let free: Vec<&str> = own
            .iter()
            .map(String::as_str)
            .filter(|n| !d.ends.iter().any(|e| e.pad == *n))
            .collect();
        if free.is_empty() {
            return;
        }
        if d.ends.is_empty() {
            dock::note(
                ui,
                Tone::Plain,
                "Add the pad where the current comes from, then the pads that take it. For the way back do the same with the ground net, with sources of 0 V.",
            );
        }
        f.add.0 = f.add.0.min(free.len() - 1);
        forms::choice_row(ui, "Pad", &free, &mut f.add.0);
        if d.ends.is_empty() {
            f.add.1 = 0;
        }
        forms::segmented_row(ui, "Is a", &["Source", "Load"], &mut f.add.1);
        let load = f.add.1 == 1;
        let volts = if d.net.0 == "0" { 0.0 } else { 5.0 };
        let mut v = Some(f.add.2.unwrap_or(if load { 0.1 } else { volts }));
        if forms::number_row(
            ui,
            if load { "Current" } else { "Voltage" },
            &mut v,
            if load { "A" } else { "V" },
        ) {
            f.add.2 = v;
        }
        if forms::push_button(ui, if load { "Add load" } else { "Add source" }, false) {
            d.ends.push(End {
                pad: free[f.add.0].into(),
                load,
                value: v.unwrap_or(0.0),
            });
            f.add = (0, 1, None);
        }
    });
    dock::section(ui, "Conditions", |ui| {
        for (label, value, unit) in [
            ("Copper", &mut d.temperature, "°C"),
            ("Allowed rise", &mut d.rise, "°C"),
            ("Allowed drop", &mut d.max_drop, "V"),
        ] {
            let mut v = Some(*value);
            forms::number_row(ui, label, &mut v, unit);
            *value = v.unwrap_or(*value);
        }
        let ready = d.ends.iter().any(|e| e.load) && d.ends.iter().any(|e| !e.load);
        if main_button(ui, f, "Solve", true, ready) {
            let of = |load: bool, k: &str| -> Vec<Value> {
                let v = d.ends.iter().filter(|e| e.load == load);
                v.map(|e| json!({"pad": e.pad, k: e.value})).collect()
            };
            let mut q = json!({"net": d.net, "sources": of(false, "volts"), "loads": of(true, "amps"), "temperature": d.temperature, "rise": d.rise});
            if d.max_drop > 0.0 {
                q["max_drop"] = json!(d.max_drop);
            }
            if let Some(x) = p.integrity.power.iter().find(|x| x.net == d.net) {
                q["plating"] = json!(x.plating);
            }
            if d == stored(&p, &d.net) || s.run("pi.set", q).is_some() {
                let q = json!({"net": d.net, "map": true, "limit": 1000});
                f.start(ui.ctx(), s, true, vec![("pi.drop".into(), q)]);
            }
        }
    });
    let net = d.net.clone();
    f.draft = Some(d);
    let now = s.session.project().clone();
    let Some(r) = f
        .power
        .as_ref()
        .filter(|r| r.v["nets"][0]["net"] == json!(net))
    else {
        return;
    };
    let v = &r.v["nets"][0];
    let mut go: Option<(Pt, Option<Item>)> = None;
    dock::section(ui, "Result", |ui| {
        if !Arc::ptr_eq(&r.base, &now) {
            dock::note(
                ui,
                Tone::Warning,
                "Stale: the project has changed since. Solve again.",
            );
        }
        let wrong = list(&r.v["findings"]);
        for x in wrong.iter().take(8) {
            dock::note(ui, Tone::Warning, x["message"].as_str().unwrap_or_default());
        }
        if wrong.is_empty() {
            dock::note(
                ui,
                Tone::Good,
                "Tracks, vias and the narrow places of pours stay below their limit.",
            );
        }
        forms::segmented_row(ui, "Map", &["Voltage", "Current"], &mut f.shown);
        scale(
            ui,
            r.most[f.shown],
            if f.shown == 0 { "mV lost" } else { "A/mm" },
        );
        forms::info_row(
            ui,
            "Lost in copper",
            &format!("{} mW", figure(number(&v["watts"]) * 1e3)),
        );
        forms::info_row(
            ui,
            "Mesh",
            &format!(
                "{} cells of {} mm",
                v["cells"],
                figure(number(&v["cell_mm"]))
            ),
        );
    });
    let blind = v["tracks_not_measured"].as_u64().unwrap_or(0);
    if blind > 0 {
        let text = format!("{blind} tracks shorter than a cell have no figure of their own.");
        dock::note(ui, Tone::Plain, &text);
    }
    dock::list_section(ui, "Loads", |ui| {
        let row = |x: &Value| {
            let error = format!("±{}", figure(number(&x["mesh_error_mv"])));
            vec![
                x["pad"].as_str().unwrap_or_default().into(),
                figure(number(&x["drop_mv"])),
                error,
                format!("{:.3}", number(&x["volts"])),
            ]
        };
        let rows: Vec<_> = list(&v["loads"]).iter().map(row).collect();
        let columns = [
            col("Pad", 1.4, false),
            col("mV", 1.0, true),
            col("Mesh", 1.1, true),
            col("V", 1.1, true),
        ];
        if let Some(i) = table(ui, "pi_loads", &columns, &rows, None) {
            go = place(&v["loads"][i]).map(|q| (q, None));
        }
    });
    for (title, id, key) in [
        ("Tracks", "pi_tracks", "width_mm"),
        ("Vias", "pi_vias", "hole_mm"),
        ("Pours and pads", "pi_necks", "width_mm"),
    ] {
        // The closest to their limit; the engine sorts them.
        let all = list(&v[&id[3..]]);
        let all = &all[..all.len().min(20)];
        if all.is_empty() {
            continue;
        }
        dock::list_section(ui, title, |ui| {
            let row = |x: &Value| {
                let (amps, limit) = (number(&x["amps"]), number(&x["limit"]));
                vec![
                    figure(number(&x[key])),
                    figure(amps),
                    figure(limit),
                    format!("{:.0}", 100.0 * amps / limit.max(1e-12)),
                ]
            };
            let rows: Vec<_> = all.iter().map(row).collect();
            let columns = [
                col("mm", 1.0, true),
                col("A", 1.0, true),
                col("Limit", 1.1, true),
                col("%", 0.9, true),
            ];
            if let Some(i) = table(ui, id, &columns, &rows, None) {
                go = place(&all[i])
                    .map(|q| (q, serde_json::from_value(all[i]["item"].clone()).ok()));
            }
        });
    }
    methods(ui, &r.v);
    if let Some((at, item)) = go {
        s.board.selected = item.into_iter().collect();
        reveal(s, at);
    }
}
fn scale(ui: &mut Ui, most: f64, unit: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), egui::Sense::hover());
    let mut m = Mesh::default();
    for i in 0..=20_u32 {
        let k = i as f32 / 20.0;
        let x = rect.left() + rect.width() * k;
        m.colored_vertex(egui::pos2(x, rect.top()), heat(f64::from(k)));
        m.colored_vertex(egui::pos2(x, rect.bottom()), heat(f64::from(k)));
        if i > 0 {
            m.add_triangle(2 * i - 2, 2 * i - 1, 2 * i);
            m.add_triangle(2 * i - 1, 2 * i, 2 * i + 1);
        }
    }
    ui.painter().add(Shape::mesh(m));
    forms::info_row(ui, "Scale", &format!("0 to {} {unit}", figure(most)));
}
fn methods(ui: &mut Ui, v: &Value) {
    dock::section(ui, "Method and limits", |ui| {
        let ink = Tokens::get(ui.ctx()).text_dim;
        for m in list(&v["method"]).iter().filter_map(Value::as_str) {
            ui.add(egui::Label::new(egui::RichText::new(m).size(Tokens::SMALL).color(ink)).wrap());
        }
    });
}
fn signals(ui: &mut Ui, s: &mut AppState, f: &mut Form) {
    let p = s.session.project().clone();
    dock::section(ui, "Check", |ui| {
        let mut rise = Some(p.integrity.rise_ns.unwrap_or(1.0) * 1e-9);
        if forms::number_row(ui, "Rise time", &mut rise, "s") {
            s.run("si.set", json!({"rise_ns": rise.map(|r| r * 1e9)}));
        }
        if main_button(ui, f, "Check signals", false, true) {
            f.start(
                ui.ctx(),
                s,
                false,
                vec![("si.report".into(), json!({"limit": 5000}))],
            );
        }
    });
    let now = s.session.project().clone();
    let Some((base, v)) = &f.signals else { return };
    let found = list(&v["findings"]);
    let mut go = None;
    dock::list_section(ui, "Findings", |ui| {
        if !Arc::ptr_eq(base, &now) {
            dock::note(
                ui,
                Tone::Warning,
                "Stale: the project has changed since. Check again.",
            );
        }
        if found.is_empty() {
            let long = v["long"].as_u64().unwrap_or(0);
            let text = format!(
                "Nothing found. {long} of {} nets are long for this rise time.",
                v["count"]
            );
            dock::note(ui, Tone::Good, &text);
            return;
        }
        for (i, x) in found.iter().enumerate().take(100) {
            let text = x["message"].as_str().unwrap_or_default();
            let r = ui.scope(|ui| dock::note(ui, Tone::Warning, text)).response;
            let r = r.interact(egui::Sense::click());
            let name = format!("Show: {text}");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                go = Some((place(x), x["subjects"][0].clone()));
                f.row = Some(i);
            }
        }
        if found.len() > 100 {
            dock::note(ui, Tone::Plain, &format!("{} more", found.len() - 100));
        }
    });
    let nets = list(&v["nets"]);
    dock::list_section(ui, "Nets", |ui| {
        let row = |x: &Value| {
            let ohms = match list(&x["ohms"]) {
                [a, b] if (number(b) - number(a)).abs() < 1.0 => format!("{:.0}", number(a)),
                [a, b] => format!("{:.0}–{:.0}", number(a), number(b)),
                _ => "–".into(),
            };
            let name = NetName(x["net"].as_str().unwrap_or_default().into());
            vec![
                net_label(&name).into(),
                figure(number(&x["length_mm"])),
                figure(number(&x["delay_ps"])),
                ohms,
            ]
        };
        let rows: Vec<_> = nets.iter().map(row).collect();
        let columns = [
            col("Net", 1.5, false),
            col("mm", 1.0, true),
            col("ps", 1.0, true),
            col("Ω", 1.1, true),
        ];
        let picked = selected_net(s).and_then(|n| nets.iter().position(|x| x["net"] == json!(n)));
        if let Some(i) = table(ui, "si_nets", &columns, &rows, picked) {
            go = Some((place(&nets[i]), json!({"Net": nets[i]["net"]})));
        }
        if let Some(x) = picked.map(|i| &nets[i]) {
            ui.add_space(Tokens::GAP);
            dock::rows(ui, |ui| detail(ui, x));
        }
    });
    let groups = list(&v["groups"]);
    if !groups.is_empty() {
        dock::list_section(ui, "Pairs and groups", |ui| {
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            let row = |x: &Value| {
                vec![
                    text(&x["name"]),
                    figure(number(&x["skew_ps"])),
                    x["differential_ohms"]
                        .as_f64()
                        .map_or("–".into(), |z| format!("{z:.0}")),
                ]
            };
            let rows: Vec<_> = groups.iter().map(row).collect();
            table(
                ui,
                "si_groups",
                &[
                    col("Name", 1.6, false),
                    col("Skew ps", 1.2, true),
                    col("Diff. Ω", 1.1, true),
                ],
                &rows,
                None,
            );
        });
    }
    methods(ui, v);
    if let Some((at, item)) = go {
        s.board.selected = serde_json::from_value(item).ok().into_iter().collect();
        if let Some(at) = at {
            reveal(s, at);
        }
    }
}
fn detail(ui: &mut Ui, x: &Value) {
    let text = |k: &str| x[k].as_str().unwrap_or_default();
    forms::info_row(
        ui,
        "Longest path",
        &format!("{} to {}", text("from"), text("to")),
    );
    forms::info_row(
        ui,
        "Layers, vias",
        &format!("{}, {}", x["layers"], x["vias"]),
    );
    for (label, key) in [("Branch", "stub_mm"), ("Without plane", "no_plane_mm")] {
        if number(&x[key]) > 0.0 {
            forms::info_row(ui, label, &format!("{} mm", figure(number(&x[key]))));
        }
    }
    let c = &x["crosstalk"];
    if let Some(net) = c["net"].as_str() {
        let net = NetName(net.into());
        forms::info_row(
            ui,
            "Crosstalk",
            &format!("{} %, {}", figure(number(&c["percent"])), net_label(&net)),
        );
    }
    if x["long"] == true {
        let hint = match list(&x["ohms"]) {
            [a, _] => format!(
                "Long: a series resistor of {:.0} Ω less the driver's output resistance, next to the driver",
                number(a)
            ),
            _ => "Long for this rise time".into(),
        };
        dock::note(ui, Tone::Plain, &hint);
    }
}

/// The map of the active layer, or the places of the findings. A result of an older board is not drawn.
pub fn overlay(ui: &Ui, s: &AppState, canvas: Rect) {
    let p = s.session.project();
    let view = s.board.view;
    let paint = ui.painter_at(canvas);
    local(|l| {
        let f = &l.integrity;
        if !f.open {
            return;
        }
        if f.page == 1 {
            let Some((_, v)) = f.signals.as_ref().filter(|x| Arc::ptr_eq(&x.0, p)) else {
                return;
            };
            for (i, at) in list(&v["findings"]).iter().map(place).enumerate() {
                let Some(at) = at else { continue };
                let r = if f.row == Some(i) { 12.0 } else { 7.0 };
                paint.circle_stroke(
                    view.to_screen(canvas, at),
                    r,
                    Stroke::new(2.0, Tokens::dark().warning),
                );
            }
            return;
        }
        let Some(r) = f.power.as_ref().filter(|r| Arc::ptr_eq(&r.base, p)) else {
            return;
        };
        let Some(m) = r.map.iter().find(|m| m.layer == s.board.active) else {
            return;
        };
        let mut mesh = Mesh::default();
        for (ends, drop, dense) in &m.cells {
            let rect = Rect::from_two_pos(
                view.to_screen(canvas, ends[0]),
                view.to_screen(canvas, ends[1]),
            );
            if rect.intersects(canvas) {
                let v = if f.shown == 0 { drop * 1e3 } else { *dense };
                mesh.add_colored_rect(
                    rect,
                    heat(v / r.most[f.shown].max(1e-12)).gamma_multiply(0.85),
                );
            }
        }
        paint.add(Shape::mesh(mesh));
    });
}
#[cfg(test)]
mod tests {
    use super::super::tests::hand::Hand;
    use super::*;
    use cc_engine::Session;
    fn wait(h: &mut Hand) {
        for _ in 0..4000 {
            h.wait(1);
            if local(|l| l.integrity.job.is_none()) {
                return h.wait(3);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the check did not finish");
    }
    #[test]
    fn sources_are_set_and_the_map_lies_on_the_board() {
        let mut s = AppState::new(Session::new(samples::divider()));
        s.run("route.auto", json!({}));
        s.run("pour.create", json!({"net": "0", "layer": 31}));
        s.run("pour.fill", json!({}));
        let mut h = Hand::pcb(s);
        h.settle();
        h.tab = 2;
        h.act("window.integrity");
        assert!(h.sees("Sources and loads"), "{}", h.all());
        h.act("drc.run");
        h.settle();
        // The ground net comes first; its way back is as good a net as any.
        h.press("Add source");
        h.press("Add load");
        h.press("Add load");
        h.press("Solve");
        wait(&mut h);
        h.shot("integrity_power");
        assert!(h.sees("Lost in copper"), "{}", h.all());
        let set = &h.s.session.project().integrity.power;
        assert_eq!(
            (set.len(), set[0].sources.len(), set[0].loads.len()),
            (1, 1, 2)
        );
        h.press("Current");
        h.shot("integrity_current");
        h.act("board.rotate");
        h.s.run("si.set", json!({"rise_ns": 0.05}));
        h.wait(2);
        assert!(
            h.sees("Stale: the project has changed since. Solve again."),
            "{}",
            h.all()
        );
        h.press("Signals");
        h.press("Check signals");
        wait(&mut h);
        h.shot("integrity_signals");
        assert!(h.sees("Nets") && h.sees("in"), "{}", h.all());
        toggle();
        h.wait(2);
        assert!(!h.sees("Check signals"));
    }
}
