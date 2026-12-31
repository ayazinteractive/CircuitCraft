mod check;
mod rules;
use crate::state::{AppState, Done};
use cc_canvas::board::Event;
use cc_look::tokens::{EdaTokens, Tokens};
use cc_model::*;
use cc_ui::shell::{Button, Section, Tab};
use cc_ui::{forms, shell, tree};
use egui::{Color32, Key, Rect};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;

/// What the tool area on the right shows when no form is open.
#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Rules,
    Findings,
}
struct Edit {
    id: FootprintId,
    base: Arc<Project>,
    x: String,
    y: String,
}
/// Temporary state of this view only; the UI runs on a single thread.
#[derive(Default)]
struct Local {
    check: check::Check,
    /// The project whose DRC the user asked for; its result is announced.
    announce: Option<Arc<Project>>,
    /// Why the last check gave no result.
    failed: Option<String>,
    nets: BTreeSet<NetName>,
    ground: Option<NetName>,
    panel: Option<Panel>,
    /// The selected row of the findings list.
    finding: Option<usize>,
    rule: Option<rules::Draft>,
    /// Target length as typed.
    length: String,
    /// The length the last `route.tune` reported, and the project it is true for.
    tuned: Option<(Arc<Project>, NetName, Nm)>,
    /// The export waiting for overwrite confirmation, and when that expires.
    confirm: Option<(String, std::time::Instant)>,
    edit: Option<Edit>,
    outline: Option<(String, String)>,
    closed: BTreeSet<String>,
}
thread_local! {
    static LOCAL: RefCell<Local> = RefCell::default();
}
fn local<R>(f: impl FnOnce(&mut Local) -> R) -> R {
    LOCAL.with(|l| f(&mut l.borrow_mut()))
}

pub fn tabs(s: &AppState) -> Vec<Tab> {
    let ready = s.session.project().board.is_some();
    let picked = !s.board.selected.is_empty();
    let placed = footprint(s).is_some();
    let routing = s.work.is_some();
    let b = |id: &str, label: &str, icon: &str, enabled: bool| Button {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        enabled: enabled && ready,
        active: id.strip_prefix("tool.") == Some(s.board.tool.as_str()),
    };
    let sec = |title: &str, buttons: Vec<Button>| Section {
        title: title.into(),
        buttons,
    };
    let tab = |title: &str, sections: Vec<Section>| Tab {
        title: title.into(),
        sections,
    };
    let panel = |id: &str, label: &str, icon: &str, p: Panel| Button {
        active: local(|l| l.panel) == Some(p),
        ..b(id, label, icon, true)
    };
    let mut outline = b("board.outline", "Outline", "outline", true);
    outline.enabled = true;
    vec![
        tab(
            "Layout",
            vec![
                sec(
                    "Edit",
                    vec![
                        b("tool.select", "Select", "select", true),
                        b("rotate", "Rotate", "rotate", placed),
                        b("flip", "Flip", "flip", placed),
                        b("delete", "Delete", "delete", picked),
                    ],
                ),
                sec("Board", vec![outline]),
            ],
        ),
        tab(
            "Route",
            vec![
                sec(
                    "Interactive",
                    vec![
                        b("tool.track", "Track", "track", true),
                        b("tool.pair", "Diff pair", "pair", true),
                        b("tool.tune", "Tune length", "tune", true),
                        b("tool.via", "Via", "via", true),
                    ],
                ),
                sec(
                    "Auto",
                    vec![
                        b("route.auto", "Autoroute", "autoroute", !routing),
                        b("route.unroute", "Unroute", "unroute", !routing),
                    ],
                ),
                sec(
                    "Copper",
                    vec![
                        b("pour.create", "Pour GND", "pour", true),
                        b("pour.fill", "Fill", "pour", true),
                    ],
                ),
            ],
        ),
        tab(
            "Check",
            vec![
                sec(
                    "Check",
                    vec![
                        b("drc.run", "Run DRC", "drc", true),
                        panel("panel.findings", "Findings", "search", Panel::Findings),
                    ],
                ),
                sec(
                    "Rules",
                    vec![panel("panel.rules", "Rules", "rule", Panel::Rules)],
                ),
            ],
        ),
        tab(
            "Output",
            vec![sec(
                "Export",
                vec![
                    b("export.gerber", "Gerber", "gerber", true),
                    b("export.bom", "BOM", "bom", true),
                    b("export.kicad_pcb", "KiCad", "kicad", true),
                ],
            )],
        ),
    ]
}

fn footprint(s: &AppState) -> Option<FootprintId> {
    s.board.selected.iter().find_map(|i| match i {
        Item::Footprint(id) | Item::Pad(id, _) => Some(*id),
        _ => None,
    })
}

/// Handles a ribbon button. true = handled.
pub fn action(s: &mut AppState, id: &str) -> bool {
    if let Some(tool) = id.strip_prefix("tool.") {
        if !["select", "track", "via", "pair", "tune"].contains(&tool) {
            return false;
        }
        if ["pair", "tune"].contains(&tool) {
            // Both have a form in the place of the panels.
            local(|l| (l.panel, l.outline) = (None, None));
        }
        s.board.tool = tool.into();
        s.board.draft.clear();
        return true;
    }
    match id {
        "rotate" | "flip" => {
            if let Some(f) = footprint(s) {
                s.run(&format!("board.{id}"), json!({"id": f}));
            }
        }
        "delete" => {
            if !s.board.selected.is_empty()
                && s.run("edit.delete", json!({"items": s.board.selected}))
                    .is_some()
            {
                s.board.selected.clear();
            }
        }
        "board.outline" => local(|l| l.outline = Some(("50".into(), "40".into()))),
        "panel.rules" => toggle(Panel::Rules),
        "panel.findings" => toggle(Panel::Findings),
        "route.auto" => {
            let cmds = vec![(id.to_string(), json!({}))];
            s.start("Routing…", cmds, false, Default::default(), Done::Route);
        }
        "route.unroute" | "pour.fill" => {
            s.run(id, json!({}));
        }
        "pour.create" => {
            let p = s.session.project().clone();
            // Without a current report the nets are extracted here, once per click.
            let net = local(|l| l.check.is_current(&p).then(|| l.ground.clone()))
                .unwrap_or_else(|| check::ground(&p))
                .unwrap_or_else(|| NetName("GND".into()));
            s.run(id, json!({"net": net, "layer": B_CU}));
        }
        "drc.run" => {
            if s.session.project().board.is_none() {
                s.notice = Some("There is no board to check yet".into());
                return true;
            }
            local(|l| {
                l.check.restart();
                l.announce = Some(s.session.project().clone());
            });
        }
        "export.gerber" | "export.bom" | "export.kicad_pcb" => {
            s.notice = Some(export(s, id).unwrap_or_else(|e| format!("Export failed: {e}")));
        }
        _ => return false,
    }
    true
}

fn toggle(p: Panel) {
    local(|l| {
        l.outline = None;
        l.panel = (l.panel != Some(p)).then_some(p);
    });
}

fn safe_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if n.trim().is_empty() {
        "board".into()
    } else {
        n.trim().into()
    }
}

const CONFIRM: std::time::Duration = std::time::Duration::from_secs(10);
fn export(s: &mut AppState, id: &str) -> Result<String, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set. Set it and restart the app.")?;
    let name = safe_name(&s.session.project().name);
    let dir = std::path::Path::new(&home)
        .join("Documents/CircuitCraft")
        .join(&name)
        .join("fab");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = match id {
        "export.gerber" => dir,
        "export.bom" => dir.join("bom.csv"),
        _ => dir.join(format!("{name}.kicad_pcb")),
    };
    let now = std::time::Instant::now();
    let overwrite = local(|l| l.confirm.take()).is_some_and(|(k, until)| k == id && now < until);
    let ask = || {
        local(|l| l.confirm = Some((id.into(), now + CONFIRM)));
        "the file already exists. Click again within 10 seconds to overwrite it.".to_string()
    };
    if id == "export.bom" && path.exists() && !overwrite {
        return Err(ask());
    }
    let params = if id == "export.bom" {
        json!({})
    } else {
        json!({"path": path, "overwrite": overwrite})
    };
    let v = s
        .session
        .execute(id, &params)
        .map_err(|e| if e.code == "exists" { ask() } else { e.message })?;
    if id == "export.bom" {
        let csv = v["csv"].as_str().ok_or("the BOM result has no csv")?;
        std::fs::write(&path, csv).map_err(|e| e.to_string())?;
    }
    Ok(format!("Exported: {}", path.display()))
}

/// Takes over a finished check. While one runs, the old results are not shown.
fn refresh(ctx: &egui::Context, s: &mut AppState) {
    let p = s.session.project().clone();
    let report = local(|l| l.check.poll(&s.session));
    if !local(|l| l.check.is_current(&p)) {
        s.board.findings.clear();
        s.board.rats = None;
        local(|l| (l.finding, l.failed) = (None, None));
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        return;
    }
    let Some(r) = report else { return };
    s.board.rats = Some(r.rats);
    let (found, failed) = match r.findings {
        Ok(f) => (f, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let asked = local(|l| {
        (l.nets, l.ground, l.failed) = (r.nets, r.ground, failed.clone());
        l.announce.take().is_some_and(|a| Arc::ptr_eq(&a, &p))
    });
    match failed {
        Some(e) => s.notice = Some(format!("DRC failed: {e}")),
        None if asked => s.notice = Some(format!("{} DRC findings", found.len())),
        None => {}
    }
    s.board.findings = found;
}

fn color(l: &Layer, e: &EdaTokens) -> Color32 {
    match (l.kind, l.id) {
        (_, F_CU) => e.f_cu,
        (_, B_CU) => e.b_cu,
        (LayerKind::Copper, id) => e.inner[id.0 as usize % e.inner.len()],
        (LayerKind::Silk, _) => e.silk,
        (LayerKind::Mask, _) => e.mask,
        (LayerKind::Edge, _) => e.edge,
        _ => e.symbol,
    }
}

fn rows(s: &AppState, b: &Board) -> Vec<tree::Row> {
    let mut out = Vec::new();
    local(|l| {
        let mut group = |id: &str, label: &str, items: Vec<tree::Row>| {
            let open = !l.closed.contains(id);
            out.push(tree::Row {
                id: id.into(),
                label: label.into(),
                icon: "folder".into(),
                depth: 0,
                open: Some(open),
                visible: None,
                selected: false,
            });
            if open {
                out.extend(items);
            }
        };
        let row = |id: String, label: &str, icon: &str, visible, selected| tree::Row {
            id,
            label: label.into(),
            icon: icon.into(),
            depth: 1,
            open: None,
            visible,
            selected,
        };
        group(
            "layers",
            "Layers",
            b.layers
                .iter()
                .filter(|y| y.kind != LayerKind::Dielectric)
                .map(|y| {
                    let shown = Some(!s.board.hidden.contains(&y.id));
                    let id = format!("layer:{}", y.id.0);
                    row(id, &y.name, "layer", shown, y.id == s.board.active)
                })
                .collect(),
        );
        group(
            "components",
            "Components",
            b.footprints
                .iter()
                .map(|(id, f)| {
                    let on = s.board.selected.contains(&Item::Footprint(*id));
                    row(
                        format!("part:{:032x}", id.0),
                        &f.designator,
                        "component",
                        None,
                        on,
                    )
                })
                .collect(),
        );
        group(
            "nets",
            "Nets",
            l.nets
                .iter()
                .map(|n| {
                    let on = s.board.selected.contains(&Item::Net(n.clone()));
                    row(format!("net:{}", n.0), &n.0, "net", None, on)
                })
                .collect(),
        );
    });
    out
}

fn browse(s: &mut AppState, b: &Board, e: tree::Event) {
    match e {
        tree::Event::Toggle(id) => local(|l| {
            if !l.closed.remove(&id) {
                l.closed.insert(id);
            }
        }),
        tree::Event::Eye(id) => {
            if let Some(n) = id.strip_prefix("layer:").and_then(|n| n.parse().ok())
                && !s.board.hidden.remove(&LayerId(n))
            {
                s.board.hidden.insert(LayerId(n));
            }
        }
        tree::Event::Select(id) => {
            if let Some(n) = id.strip_prefix("layer:").and_then(|n| n.parse().ok()) {
                if b.layers
                    .iter()
                    .any(|y| y.id.0 == n && y.kind == LayerKind::Copper)
                {
                    s.board.active = LayerId(n);
                }
            } else if let Some(h) = id.strip_prefix("part:") {
                if let Ok(h) = u128::from_str_radix(h, 16) {
                    s.board.selected = vec![Item::Footprint(FootprintId(h))];
                }
            } else if let Some(n) = id.strip_prefix("net:") {
                s.board.selected = vec![Item::Net(NetName(n.into()))];
            }
        }
    }
}

fn mm(t: &str) -> Option<Nm> {
    let v: f64 = t
        .trim()
        .trim_end_matches("mm")
        .trim()
        .replace(',', ".")
        .parse()
        .ok()?;
    (v.is_finite() && v.abs() <= 10_000.0).then(|| Nm::mm(v))
}

fn keys(ui: &egui::Ui, s: &mut AppState) {
    if ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    let hit = |k| ui.input(|i| i.key_pressed(k) && i.modifiers.is_none());
    // While drawing, Esc belongs to the canvas: it only clears the draft.
    if hit(Key::Escape) && s.board.draft.is_empty() {
        s.board.selected.clear();
        action(s, "tool.select");
        local(|l| (l.outline, l.panel) = (None, None));
    }
    for (id, act) in [
        ("board.rotate", "rotate"),
        ("board.flip", "flip"),
        ("route.via", "tool.via"),
        ("route.track", "tool.track"),
        ("edit.delete", "delete"),
    ] {
        if s.prefs.take(ui.ctx(), id) {
            action(s, act);
        }
    }
    // A key that a command above took is no longer in the input.
    if hit(Key::Backspace) {
        action(s, "delete");
    }
}

fn outline_panel(ui: &mut egui::Ui, s: &mut AppState) {
    let Some((mut w, mut h)) = local(|l| l.outline.clone()) else {
        return;
    };
    let act = forms::tool_panel(ui, "outline", "Board outline", |ui| {
        forms::text_row(ui, "Width mm", &mut w);
        forms::text_row(ui, "Height mm", &mut h);
    });
    let mut close = act == Some(forms::Action::Cancel);
    if matches!(act, Some(forms::Action::Apply | forms::Action::Done)) {
        match (mm(&w), mm(&h)) {
            (Some(x), Some(y)) if x.0 > 0 && y.0 > 0 => {
                let ok = s
                    .run("board.outline", json!({"width": x, "height": y}))
                    .is_some();
                s.board.fitted &= !ok;
                close = ok && act == Some(forms::Action::Done);
            }
            _ => s.notice = Some("Width and height must be positive numbers in mm".into()),
        }
    }
    local(|l| l.outline = (!close).then_some((w, h)));
}

fn part_panel(ui: &mut egui::Ui, s: &mut AppState, id: FootprintId, f: &Placed) {
    let base = s.session.project().clone();
    let mut edit = local(|l| l.edit.take())
        .filter(|e| e.id == id && Arc::ptr_eq(&e.base, &base))
        .unwrap_or_else(|| Edit {
            id,
            base,
            x: format!("{}", f.at.x.to_mm()),
            y: format!("{}", f.at.y.to_mm()),
        });
    let mut side = usize::from(f.back);
    let act = forms::tool_panel(ui, "component", &f.designator, |ui| {
        forms::info_row(ui, "Designator", &f.designator);
        forms::text_row(ui, "X mm", &mut edit.x);
        forms::text_row(ui, "Y mm", &mut edit.y);
        forms::info_row(ui, "Rotation", &format!("{}°", f64::from(f.rot.0) / 1000.0));
        forms::choice_row(ui, "Side", &["Top", "Bottom"], &mut side);
    });
    if side != usize::from(f.back) {
        s.run("board.flip", json!({"id": id}));
    }
    let mut ok = true;
    if matches!(act, Some(forms::Action::Apply | forms::Action::Done)) {
        match (mm(&edit.x), mm(&edit.y)) {
            (Some(x), Some(y)) if (Pt { x, y }) != f.at => {
                ok = s
                    .run("board.move", json!({"id": id, "to": Pt { x, y }}))
                    .is_some();
            }
            (Some(_), Some(_)) => {}
            _ => {
                ok = false;
                s.notice = Some("X and Y must be numbers in mm".into());
            }
        }
    }
    if act == Some(forms::Action::Cancel) || (ok && act == Some(forms::Action::Done)) {
        s.board.selected.clear();
    } else {
        local(|l| l.edit = Some(edit));
    }
}

/// The command behind a canvas event; `None` when it only selects.
fn command(e: &Event, push: bool) -> Option<(&'static str, Value)> {
    Some(match e {
        Event::Select(_) => return None,
        Event::Moved { footprint, to } => ("board.move", json!({"id": footprint, "to": to})),
        Event::TrackDone { layer, net, path } => {
            let mut p = json!({"layer": layer, "path": path});
            if let Some(n) = net {
                p["net"] = json!(n);
            }
            (if push { "route.push" } else { "route.track" }, p)
        }
        Event::PairDone { a, b, layer, path } => (
            "route.pair",
            json!({"a": a, "b": b, "layer": layer, "path": path}),
        ),
        Event::Via(at) => ("route.via", json!({"at": at})),
    })
}
fn apply(s: &mut AppState, e: Event) {
    if let Some((id, p)) = command(&e, s.prefs.push) {
        s.run(id, p);
    } else if let Event::Select(i) = e {
        s.board.selected = i.into_iter().collect();
    }
}

fn pair_panel(ui: &mut egui::Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    let pairs: Vec<_> = p
        .rules
        .values()
        .filter_map(|r| match &r.scope {
            Scope::Pair(a, b) => Some((r.name.as_str(), [a, b])),
            _ => None,
        })
        .collect();
    let mut names = vec!["Pick on the board"];
    names.extend(pairs.iter().map(|x| x.0));
    let was = pairs
        .iter()
        .position(|x| x.1.into_iter().eq(&s.board.nets))
        .map_or(0, |i| i + 1);
    let mut sel = was;
    let act = forms::tool_panel(ui, "pair", "Differential pair", |ui| {
        if !pairs.is_empty() {
            forms::choice_row(ui, "Pair rule", &names, &mut sel);
        }
        for (i, label) in ["Net 1", "Net 2"].into_iter().enumerate() {
            let net = s.board.nets.get(i).map_or("—", |n| n.0.as_str());
            forms::info_row(ui, label, net);
        }
        ui.label(if s.board.nets.len() < 2 {
            "Click a pad of each net."
        } else {
            "Click to draw the centre line. Double-click or Apply ends it, Esc clears it."
        });
    });
    if sel != was {
        s.board.draft.clear();
        s.board.nets = match sel.checked_sub(1).and_then(|i| pairs.get(i)) {
            Some((_, nets)) => nets.map(Clone::clone).to_vec(),
            None => Vec::new(),
        };
    }
    if matches!(act, Some(forms::Action::Apply | forms::Action::Done))
        && s.board.draft.len() > 1
        && let [a, b] = s.board.nets.as_slice()
    {
        let e = Event::PairDone {
            a: a.clone(),
            b: b.clone(),
            layer: s.board.active,
            path: std::mem::take(&mut s.board.draft),
        };
        apply(s, e);
    }
    if matches!(act, Some(forms::Action::Cancel | forms::Action::Done)) {
        action(s, "tool.select");
    }
}

fn tune_panel(ui: &mut egui::Ui, s: &mut AppState) {
    let net = s.board.selected.iter().find_map(|i| match i {
        Item::Net(n) => Some(n.clone()),
        _ => None,
    });
    let (mut text, tuned) = local(|l| (l.length.clone(), l.tuned.clone()));
    let now = tuned
        .filter(|(p, n, _)| Arc::ptr_eq(p, s.session.project()) && Some(n) == net.as_ref())
        .map_or_else(
            || "— (after Apply)".into(),
            |t| format!("{} mm", t.2.to_mm()),
        );
    let act = forms::tool_panel(ui, "tune", "Tune length", |ui| {
        let name = net.as_ref().map_or("Click a track or pad", |n| &n.0);
        forms::info_row(ui, "Net", name);
        forms::info_row(ui, "Length now", &now);
        forms::text_row(ui, "Target mm", &mut text);
    });
    let mut ok = true;
    if matches!(act, Some(forms::Action::Apply | forms::Action::Done)) {
        ok = tune(s, net, &text);
    }
    local(|l| l.length = text);
    if act == Some(forms::Action::Cancel) || (ok && act == Some(forms::Action::Done)) {
        action(s, "tool.select");
    }
}
fn tune(s: &mut AppState, net: Option<NetName>, text: &str) -> bool {
    let Some(net) = net else {
        s.notice = Some("Click a track or pad of the net first".into());
        return false;
    };
    let Some(target) = mm(text).filter(|t| t.0 > 0) else {
        s.notice = Some("The target length must be a positive number in mm".into());
        return false;
    };
    let Some(v) = s.run("route.tune", json!({"net": net, "length": target})) else {
        return false;
    };
    let base = s.session.project().clone();
    local(|l| l.tuned = v["length"].as_i64().map(|n| (base, net, Nm(n))));
    true
}

fn severity(f: &Finding) -> &'static str {
    match f.severity {
        Severity::Info => "Info",
        Severity::Warning => "Warning",
        Severity::Error => "Error",
    }
}
/// Selects what the finding is about and centres the view on it.
fn show_finding(s: &mut AppState, i: usize) {
    let Some(f) = s.board.findings.get(i) else {
        return;
    };
    let item = f.subjects.first().cloned();
    let board = s.session.project().board.as_ref();
    let at =
        f.at.or_else(|| cc_canvas::board::locate(board?, item.as_ref()?));
    s.board.selected = item.into_iter().collect();
    if let Some(at) = at {
        s.board.view.center = (at.x.0 as f64, at.y.0 as f64);
        s.board.fitted = true;
    }
    local(|l| l.finding = Some(i));
}
const LISTED: usize = 1000;
fn findings_panel(ui: &mut egui::Ui, s: &mut AppState) {
    let all = &s.board.findings;
    let (now, failed) = local(|l| (l.finding, l.failed.clone()));
    let title = if !local(|l| l.check.is_current(s.session.project())) {
        "DRC: checking…".into()
    } else if failed.is_some() {
        "DRC failed".into()
    } else {
        format!("DRC: {} findings", all.len())
    };
    let row = |id: String, label: String, selected| tree::Row {
        id,
        label,
        icon: "drc".into(),
        depth: 0,
        open: None,
        visible: None,
        selected,
    };
    let mut list: Vec<_> = all
        .iter()
        .take(LISTED)
        .enumerate()
        .map(|(i, f)| {
            let label = format!("{}: {}", severity(f), f.message);
            row(i.to_string(), label, now == Some(i))
        })
        .collect();
    list.extend(failed.map(|e| row(String::new(), e, false)));
    if all.len() > LISTED {
        let label = format!("{} more are not listed", all.len() - LISTED);
        list.push(row(String::new(), label, false));
    }
    let size = egui::vec2(ui.available_width(), ui.available_height() * 0.6);
    let hit = ui
        .allocate_ui(size, |ui| tree::browser(ui, &title, &list))
        .inner;
    if let Some(f) = now.and_then(|i| s.board.findings.get(i)) {
        let act = forms::tool_panel(ui, "drc", severity(f), |ui| {
            ui.label(&f.message);
            forms::info_row(ui, "Rule", &f.code);
            if let Some(at) = f.at {
                let at = format!("{}, {} mm", at.x.to_mm(), at.y.to_mm());
                forms::info_row(ui, "Position", &at);
            }
        });
        if act.is_some() {
            local(|l| l.finding = None);
        }
    }
    if let Some(tree::Event::Select(id)) = hit
        && let Ok(i) = id.parse()
    {
        show_finding(s, i);
    }
}

/// The canvas, Browser, tool panel and bottom strip.
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    keys(ui, s);
    refresh(ui.ctx(), s);
    s.board.hide_grid = !s.prefs.board_grid;
    let p = s.session.project().clone();
    let empty = Board::default();
    let b = p.board.as_ref().unwrap_or(&empty);
    let (t, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));

    let copper: Vec<_> = b
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper)
        .collect();
    let cells: Vec<_> = copper
        .iter()
        .map(|l| (l.name.clone(), Some(color(l, &eda))))
        .collect();
    let was = copper
        .iter()
        .position(|l| l.id == s.board.active)
        .unwrap_or(0);
    let mut sel = was;
    egui::Panel::bottom("pcb_layers")
        .frame(egui::Frame::NONE)
        .show(ui, |ui| shell::bottom_strip(ui, "Layers", &cells, &mut sel));
    if let Some(l) = copper.get(sel) {
        s.board.active = l.id;
    }

    let canvas: Rect = ui.available_rect_before_wrap();
    for e in cc_canvas::board::show(ui, &p, &mut s.board) {
        apply(s, e);
    }

    let list = rows(s, b);
    let picked = egui::Area::new(egui::Id::unique("pcb_browser"))
        .fixed_pos(canvas.min + egui::vec2(Tokens::GAP, Tokens::GAP))
        .show(ui.ctx(), |ui| {
            // Leaves room at the bottom of the canvas so it does not cover the navigation bar.
            ui.set_max_size(egui::vec2(230.0, (canvas.height() - 64.0).max(120.0)));
            tree::browser(ui, "Browser", &list)
        })
        .inner;
    if let Some(e) = picked {
        browse(s, b, e);
    }

    let (outlining, panel) = local(|l| (l.outline.is_some(), l.panel));
    let part = footprint(s).and_then(|id| b.footprints.get(&id).map(|f| (id, f)));
    let form = ["pair", "tune"].contains(&s.board.tool.as_str());
    if outlining || panel.is_some() || form || part.is_some() {
        egui::Area::new(egui::Id::unique("pcb_tool"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(canvas.right_top() + egui::vec2(-Tokens::GAP, Tokens::GAP))
            .show(ui.ctx(), |ui| {
                ui.set_max_size(egui::vec2(280.0, (canvas.height() - 64.0).max(120.0)));
                match (panel, part) {
                    _ if outlining => outline_panel(ui, s),
                    (Some(Panel::Rules), _) => rules::show(ui, s),
                    (Some(Panel::Findings), _) => findings_panel(ui, s),
                    _ if s.board.tool == "pair" => pair_panel(ui, s),
                    _ if form => tune_panel(ui, s),
                    (None, Some((id, f))) => part_panel(ui, s, id, f),
                    _ => {}
                }
            });
    }

    let nav = [
        ("zoom_in", "zoom_in", "Zoom in"),
        ("zoom_out", "zoom_out", "Zoom out"),
        ("fit", "fit", "Fit"),
    ];
    match shell::nav_bar(ui, canvas, &nav).as_deref() {
        Some("zoom_in") => s.board.view.zoom_at(canvas, canvas.center(), 1.25),
        Some("zoom_out") => s.board.view.zoom_at(canvas, canvas.center(), 0.8),
        Some("fit") => s.board.fitted = false,
        _ => {}
    }

    let tint = |n: usize, bad| if n == 0 { t.success } else { bad };
    let n = s.board.findings.len();
    let (current, failed) =
        local(|l| (l.check.is_current(s.session.project()), l.failed.is_some()));
    let pills = if p.board.is_none() {
        vec![("No board yet".to_string(), t.warning)]
    } else if !current {
        vec![
            ("DRC checking…".to_string(), t.text_dim),
            ("Unrouted checking…".to_string(), t.text_dim),
        ]
    } else if failed {
        vec![("DRC failed".to_string(), t.error)]
    } else {
        let unrouted = s.board.rats.as_ref().map_or(0, |r| r.len());
        vec![
            (format!("DRC {n}"), tint(n, t.error)),
            (format!("Unrouted {unrouted}"), tint(unrouted, t.warning)),
        ]
    };
    if shell::status_pills(ui, canvas, &pills) == Some(0) && p.board.is_some() {
        local(|l| (l.outline, l.panel) = (None, Some(Panel::Findings)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_engine::Session;
    #[test]
    fn parses_mm_and_cleans_names() {
        assert_eq!(mm("1,5 mm"), Some(Nm(1_500_000)));
        assert_eq!(mm("NaN"), None);
        assert_eq!(safe_name("../a/b"), "___a_b");
        assert_eq!(safe_name(""), "board");
    }
    #[test]
    fn sample_board_renders_and_routes() {
        let mut s = AppState::new(Session::new(samples::divider()));
        let ctx = egui::Context::default();
        for id in ["route.unroute", "drc.run", "pour.create", "route.auto"] {
            s.notice = None;
            assert!(action(&mut s, id));
            assert!(
                id == "drc.run" || s.notice.is_none(),
                "{id}: {:?}",
                s.notice
            );
        }
        for _ in 0..500 {
            if s.work.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            s.poll_work();
            let mut out = ctx.run_ui(Default::default(), |ui| show(ui, &mut s));
            out.textures_delta.clear();
        }
        assert!(s.work.is_none());
        let note = s.notice.clone().unwrap_or_default();
        assert!(note.starts_with("Routing finished"), "{note}");
    }
    fn frame(ctx: &egui::Context, s: &mut AppState) -> String {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| show(ui, s));
        out.textures_delta.clear();
        let text = |c: &egui::epaint::ClippedShape| match &c.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        };
        out.shapes
            .iter()
            .filter_map(text)
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn settle(ctx: &egui::Context, s: &mut AppState) -> String {
        for _ in 0..1000 {
            frame(ctx, s);
            if local(|l| l.check.is_current(s.session.project())) {
                return frame(ctx, s);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the check did not finish");
    }
    #[test]
    fn events_become_commands() {
        let (a, b) = (NetName("A".into()), NetName("B".into()));
        let path = vec![Pt::new(0, 0), Pt::new(5, 0)];
        let line = json!([{"x": 0, "y": 0}, {"x": 5, "y": 0}]);
        let track = Event::TrackDone {
            layer: B_CU,
            net: Some(a.clone()),
            path: path.clone(),
        };
        let want = json!({"layer": 31, "net": "A", "path": line});
        assert_eq!(command(&track, false), Some(("route.track", want.clone())));
        assert_eq!(command(&track, true), Some(("route.push", want)));
        let pair = Event::PairDone {
            a,
            b,
            layer: F_CU,
            path,
        };
        let want = json!({"a": "A", "b": "B", "layer": 0, "path": line});
        assert_eq!(command(&pair, true), Some(("route.pair", want)));
        assert_eq!(command(&Event::Select(None), true), None);
    }
    #[test]
    fn check_results_appear_and_go_stale() {
        let mut s = AppState::new(Session::new(samples::divider()));
        let ctx = egui::Context::default();
        settle(&ctx, &mut s);
        action(&mut s, "drc.run");
        // A board far smaller than its parts has findings.
        s.run(
            "board.outline",
            json!({"width": 1_000_000, "height": 1_000_000}),
        );
        action(&mut s, "drc.run");
        action(&mut s, "panel.findings");
        let text = settle(&ctx, &mut s);
        let n = s.board.findings.len();
        assert!(n > 0 && text.contains(&format!("DRC {n}")), "{text}");
        assert_eq!(s.notice, Some(format!("{n} DRC findings")));
        assert!(text.contains("Error: "), "{text}");
        show_finding(&mut s, 0);
        let f = s.board.findings[0].clone();
        assert_eq!(s.board.selected, f.subjects[..1]);
        let at = f.at.unwrap();
        assert_eq!(s.board.view.center, (at.x.0 as f64, at.y.0 as f64));
        assert!(frame(&ctx, &mut s).contains(&f.code));
        s.run("edit.undo", json!({}));
        assert!(frame(&ctx, &mut s).contains("DRC checking…"));
        assert!(s.board.findings.is_empty() && s.board.rats.is_none());
    }
    #[test]
    fn every_panel_draws() {
        let mut p = samples::divider();
        let net = |n: &str| NetName(n.into());
        for (i, scope) in [Scope::Pair(net("A"), net("B")), Scope::Area(vec![])]
            .into_iter()
            .enumerate()
        {
            let rule = Rule {
                name: format!("Rule {i}"),
                scope,
                limits: Default::default(),
            };
            p.rules.insert(RuleId(i as u128 + 100), rule);
        }
        let mut s = AppState::new(Session::new(p));
        let ctx = egui::Context::default();
        for (id, want) in [
            ("panel.rules", "Rule 0 (A / B)"),
            ("tool.pair", "Click a pad of each net."),
            ("tool.tune", "Target mm"),
        ] {
            assert!(action(&mut s, id));
            frame(&ctx, &mut s);
            let text = frame(&ctx, &mut s);
            assert!(text.contains(want), "{id}: {text}");
        }
        assert!(!tune(&mut s, Some(net("A")), "-3") && s.notice.is_some());
    }
    #[test]
    fn keys_follow_the_preferences() {
        let mut s = AppState::new(Session::new(samples::divider()));
        let ctx = egui::Context::default();
        let press = |s: &mut AppState, key| {
            s.board.tool = "select".into();
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| keys(ui, s)).textures_delta.clear();
            s.board.tool.clone()
        };
        assert_eq!(press(&mut s, Key::T), "track");
        s.prefs.shortcuts.insert("route.track".into(), "Q".into());
        assert_eq!(press(&mut s, Key::T), "select");
        assert_eq!(press(&mut s, Key::Q), "track");
        let id = *s
            .session
            .project()
            .board
            .as_ref()
            .unwrap()
            .footprints
            .keys()
            .next()
            .unwrap();
        s.board.selected = vec![Item::Footprint(id)];
        let rot = |s: &AppState| s.session.project().board.as_ref().unwrap().footprints[&id].rot;
        let before = rot(&s);
        press(&mut s, Key::R);
        assert_ne!(rot(&s), before);
    }
    #[test]
    fn hand_tools_work_with_the_real_commands() {
        let mut s = AppState::new(Session::new(samples::divider()));
        let tracks = |s: &AppState| s.session.project().board.as_ref().unwrap().tracks.len();
        let path = vec![Pt::mm(5.0, 22.0), Pt::mm(30.0, 22.0)];
        s.prefs.push = true;
        let track = Event::TrackDone {
            layer: F_CU,
            net: None,
            path: path.clone(),
        };
        apply(&mut s, track);
        assert!(tracks(&s) > 0, "{:?}", s.notice);
        s.run("edit.undo", json!({}));
        let pair = Event::PairDone {
            a: NetName("in".into()),
            b: NetName("out".into()),
            layer: B_CU,
            path,
        };
        apply(&mut s, pair);
        assert!(tracks(&s) >= 2, "{:?}", s.notice);
        let net = NetName("in".into());
        assert!(tune(&mut s, Some(net), "40"), "{:?}", s.notice);
        let length = local(|l| l.tuned.clone()).unwrap().2;
        assert!((length.0 - 40_000_000).abs() <= 100_000, "{length:?}");
    }
    /// Run with `--release -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing"]
    fn frame_time_with_20000_tracks() {
        let mut p = samples::divider();
        let b = p.board.as_mut().unwrap();
        for i in 0..20_000_u32 {
            let a = Pt::mm(f64::from(i % 200), f64::from(i / 200) * 2.0);
            let track = Track {
                net: Some(NetName(format!("N{}", i / 20))),
                layer: if i % 2 == 0 { F_CU } else { B_CU },
                width: Nm::mm(0.2),
                seg: Seg::Line {
                    a,
                    b: a + Pt::mm(0.9, 0.5),
                },
                locked: false,
            };
            b.tracks.insert(TrackId(u128::from(i)), track);
        }
        let mut s = AppState::new(Session::new(p));
        action(&mut s, "panel.findings");
        let ctx = egui::Context::default();
        let time = |s: &mut AppState| {
            let mut worst = 0.0_f64;
            let t = std::time::Instant::now();
            for _ in 0..50 {
                let one = std::time::Instant::now();
                frame(&ctx, s);
                worst = worst.max(one.elapsed().as_secs_f64() * 1e3);
            }
            (t.elapsed().as_secs_f64() * 20.0, worst)
        };
        println!("while checking (mean, worst ms): {:?}", time(&mut s));
        let t = std::time::Instant::now();
        settle(&ctx, &mut s);
        println!(
            "check: {:?}, {} findings",
            t.elapsed(),
            s.board.findings.len()
        );
        println!("idle (mean, worst ms): {:?}", time(&mut s));
    }
}
