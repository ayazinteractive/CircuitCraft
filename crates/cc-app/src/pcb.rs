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

struct Edit {
    id: FootprintId,
    base: Arc<Project>,
    x: String,
    y: String,
}
/// Temporary state of this view only; the UI runs on a single thread.
#[derive(Default)]
struct Local {
    checked: Option<Arc<Project>>,
    unrouted: usize,
    nets: BTreeSet<NetName>,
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
            vec![sec("Rules", vec![b("drc.run", "Run DRC", "drc", true)])],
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
        if !["select", "track", "via"].contains(&tool) {
            return false;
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
        "route.auto" => {
            let cmds = vec![(id.to_string(), json!({}))];
            s.start("Routing…", cmds, false, Default::default(), Done::Route);
        }
        "route.unroute" | "pour.fill" => {
            s.run(id, json!({}));
        }
        "pour.create" => {
            let net = cc_net::extract(s.session.project())
                .0
                .into_iter()
                .find(|n| n.is_ground)
                .map_or_else(|| "GND".to_string(), |n| n.name.0);
            s.run(id, json!({"net": net, "layer": B_CU}));
        }
        "drc.run" => {
            if let Some(v) = s.run(id, json!({})) {
                match findings(&v) {
                    Ok(f) => {
                        s.notice = Some(format!("{} DRC findings", f.len()));
                        s.board.findings = f;
                    }
                    Err(e) => s.notice = Some(e),
                }
            }
        }
        "export.gerber" | "export.bom" | "export.kicad_pcb" => {
            s.notice = Some(export(s, id).unwrap_or_else(|e| format!("Export failed: {e}")));
        }
        _ => return false,
    }
    true
}

fn findings(v: &Value) -> Result<Vec<Finding>, String> {
    serde_json::from_value(v["findings"].clone())
        .map_err(|e| format!("Could not read the DRC result: {e}"))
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

/// shortcut: DRC and ratsnest run on the UI thread, move them to the background if large boards stutter.
fn refresh(s: &mut AppState) {
    let p = s.session.project().clone();
    if local(|l| l.checked.as_ref().is_some_and(|c| Arc::ptr_eq(c, &p))) {
        return;
    }
    let mut nets = BTreeSet::new();
    let mut unrouted = 0;
    s.board.findings.clear();
    if let Some(b) = &p.board {
        unrouted = cc_net::ratsnest(b).len();
        nets.extend(b.footprints.values().flat_map(|f| f.nets.values().cloned()));
        match s.session.clone().execute("drc.run", &json!({})) {
            Ok(v) => match findings(&v) {
                Ok(f) => s.board.findings = f,
                Err(e) => s.notice = Some(e),
            },
            Err(e) => s.notice = Some(e.message),
        }
    }
    local(|l| {
        l.checked = Some(p);
        l.unrouted = unrouted;
        l.nets = nets;
    });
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
            if let Some(n) = id.strip_prefix("layer:").and_then(|n| n.parse().ok()) {
                if !s.board.hidden.remove(&LayerId(n)) {
                    s.board.hidden.insert(LayerId(n));
                }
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
        local(|l| l.outline = None);
    }
    for (k, id) in [
        (Key::R, "rotate"),
        (Key::F, "flip"),
        (Key::V, "tool.via"),
        (Key::Delete, "delete"),
        (Key::Backspace, "delete"),
        (Key::W, "tool.track"),
    ] {
        if hit(k) {
            action(s, id);
        }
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

fn apply(s: &mut AppState, e: Event) {
    match e {
        Event::Select(i) => s.board.selected = i.into_iter().collect(),
        Event::Moved { footprint, to } => {
            s.run("board.move", json!({"id": footprint, "to": to}));
        }
        Event::TrackDone { layer, net, path } => {
            let mut p = json!({"layer": layer, "path": path});
            if let Some(n) = net {
                p["net"] = json!(n);
            }
            s.run("route.track", p);
        }
        Event::Via(at) => {
            s.run("route.via", json!({"at": at}));
        }
    }
}

/// The canvas, Browser, tool panel and bottom strip.
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    keys(ui, s);
    refresh(s);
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

    let outlining = local(|l| l.outline.is_some());
    let part = footprint(s).and_then(|id| b.footprints.get(&id).map(|f| (id, f)));
    if outlining || part.is_some() {
        egui::Area::new(egui::Id::unique("pcb_tool"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(canvas.right_top() + egui::vec2(-Tokens::GAP, Tokens::GAP))
            .show(ui.ctx(), |ui| {
                ui.set_max_size(egui::vec2(280.0, (canvas.height() - 64.0).max(120.0)));
                match part {
                    Some((id, f)) if !outlining => part_panel(ui, s, id, f),
                    _ => outline_panel(ui, s),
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

    let unrouted = local(|l| l.unrouted);
    let tint = |n: usize, bad| if n == 0 { t.success } else { bad };
    let n = s.board.findings.len();
    let pills = if p.board.is_some() {
        vec![
            (format!("DRC {n}"), tint(n, t.error)),
            (format!("Unrouted {unrouted}"), tint(unrouted, t.warning)),
        ]
    } else {
        vec![("No board yet".to_string(), t.warning)]
    };
    shell::status_pills(ui, canvas, &pills);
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
}
