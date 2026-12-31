//! The panel window: copies of the board for the assembly house, with a picture that follows every change.
use crate::pcb::output;
use crate::pick;
use crate::state::AppState;
use cc_fab::Plan;
use cc_look::tokens::{EdaTokens, Tokens};
use cc_model::*;
use cc_ui::{dock, forms, shell, shell::Tone};
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, vec2};
use serde_json::{Value, json};
use std::cell::Cell;
use std::sync::Arc;

const FIELDS: f32 = 300.0;
const PICTURE: f32 = 340.0;

thread_local! {
    static ASKED: Cell<bool> = const { Cell::new(false) };
}
/// Opens the window at the next frame, from wherever the user is.
pub fn ask() {
    ASKED.set(true);
}
pub fn asked() -> bool {
    ASKED.take()
}
type Made = (Arc<Project>, Result<Plan, String>);
#[derive(Clone, Debug, Default)]
pub struct Form {
    /// The plan and the project it was made for.
    plan: Option<Made>,
    /// The largest panel, in mm.
    limit: Option<[f64; 2]>,
    /// Empty: the project's own folder.
    folder: String,
    /// Why nothing happened, and the button that goes on anyway.
    problem: Option<(String, Option<(Go, &'static str)>)>,
    done: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Go {
    overwrite: bool,
    force: bool,
}
impl PartialEq for Form {
    /// The plan follows from the project.
    fn eq(&self, o: &Self) -> bool {
        (&self.limit, &self.folder, &self.problem, &self.done)
            == (&o.limit, &o.folder, &o.problem, &o.done)
    }
}
fn nm(mm: f64) -> Nm {
    Nm::mm(mm.clamp(-1e5, 1e5))
}
/// A length in mm; `Some` when another one was typed.
fn length(ui: &mut Ui, label: &str, v: Nm) -> Option<Nm> {
    let mut mm = Some(v.to_mm());
    let typed = forms::number_row(ui, label, &mut mm, "mm");
    mm.filter(|_| typed).map(nm)
}
fn count(ui: &mut Ui, label: &str, v: u32) -> Option<u32> {
    let mut n = Some(f64::from(v));
    let typed = forms::number_row(ui, label, &mut n, "");
    n.filter(|_| typed).map(|n| n.clamp(0.0, 1000.0) as u32)
}
/// The fields; the command that makes the change, if there was one.
fn fields(ui: &mut Ui, q: &Panel, form: &mut Form) -> Option<(&'static str, Value)> {
    let mut set = None;
    dock::section(ui, "Boards", |ui| {
        if let Some(n) = count(ui, "Columns", q.columns) {
            set = Some(json!({"columns": n}));
        }
        if let Some(n) = count(ui, "Rows", q.rows) {
            set = Some(json!({"rows": n}));
        }
        let mut turn = q.turn;
        if forms::check_row(ui, "Turn every second board by 180°", &mut turn) {
            set = Some(json!({"turn": turn}));
        }
    });
    dock::section(ui, "Separation", |ui| {
        let mut kind = usize::from(q.separation == Separation::Tabs);
        if forms::segmented_row(ui, "Cut by", &["V-score", "Tabs"], &mut kind) {
            let kind = if kind == 0 { "v_score" } else { "tabs" };
            set = Some(json!({"separation": kind}));
        }
        if let Some(v) = length(ui, "Gap", q.gap) {
            set = Some(json!({"gap": v}));
        }
        if q.separation == Separation::Tabs {
            if let Some(n) = count(ui, "Tabs a side", q.tabs.count) {
                set = Some(json!({"tabs": {"count": n}}));
            }
            if let Some(v) = length(ui, "Tab width", q.tabs.width) {
                set = Some(json!({"tabs": {"width": v}}));
            }
        }
    });
    dock::section(ui, "Rails", |ui| {
        let r = q.rails;
        for (label, a, b, v) in [
            ("Top, bottom", "top", "bottom", r.top.max(r.bottom)),
            ("Left, right", "left", "right", r.left.max(r.right)),
        ] {
            if let Some(v) = length(ui, label, v) {
                set = Some(json!({"rails": {a: v, b: v}}));
            }
        }
        if let Some(v) = length(ui, "Tooling holes", q.tooling) {
            set = Some(json!({"tooling": v}));
        }
        let (mut marks, mut text) = (q.fiducials, q.text);
        if forms::check_row(ui, "Fiducials", &mut marks) {
            set = Some(json!({"fiducials": marks}));
        }
        if forms::check_row(ui, "Name, revision and date", &mut text) {
            set = Some(json!({"text": text}));
        }
    });
    let mut auto = None;
    dock::section(ui, "Largest panel of the fab", |ui| {
        let own = q.limit.map_or([100.0; 2], |l| [l.x.to_mm(), l.y.to_mm()]);
        let mut size = form.limit.unwrap_or(own);
        for (label, v) in ["Width", "Height"].into_iter().zip(&mut size) {
            let mut mm = Some(*v);
            if forms::number_row(ui, label, &mut mm, "mm") {
                *v = mm.unwrap_or(*v);
            }
        }
        form.limit = Some(size);
        if forms::push_button(ui, "Fill it with boards", false) {
            auto = Some(json!({"limit": {"x": nm(size[0]), "y": nm(size[1])}}));
        }
    });
    auto.map(|v| ("panel.auto", v))
        .or(set.map(|v| ("panel.set", v)))
}
fn convex(ring: &[Pt]) -> bool {
    let n = ring.len();
    let turn = |i: usize| cc_geom::cross(ring[i], ring[(i + 1) % n], ring[(i + 2) % n]).signum();
    let all: Vec<i128> = (0..n).map(turn).collect();
    !(all.contains(&1) && all.contains(&-1))
}
fn picture(ui: &mut Ui, plan: &Plan) {
    let (tk, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let size = vec2(ui.available_width(), PICTURE);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(area);
    p.rect_filled(area, Tokens::RADIUS, tk.canvas);
    let (w, h) = (plan.size.x.to_mm() as f32, plan.size.y.to_mm() as f32);
    let room = area.shrink(Tokens::PAD);
    let scale = (room.width() / w.max(0.1)).min(room.height() / h.max(0.1));
    let whole = Rect::from_center_size(area.center(), vec2(w, h) * scale);
    let at = |q: Pt| -> Pos2 {
        whole.left_bottom() + vec2(q.x.to_mm() as f32, q.y.to_mm() as f32) * scale
    };
    let ring = |r: &[Pt]| -> Vec<Pos2> { r.iter().map(|q| at(*q)).collect() };
    let thin = |c: Color32| Stroke::new(1.0, c);
    for b in &plan.boards {
        if convex(b) {
            p.add(Shape::convex_polygon(
                ring(b),
                tk.panel_header,
                Stroke::NONE,
            ));
        }
    }
    for (r, back) in &plan.parts {
        let ink = if *back { eda.b_cu } else { eda.f_cu };
        p.add(Shape::closed_line(ring(r), thin(ink.gamma_multiply(0.6))));
    }
    for q in &plan.material {
        for r in std::iter::once(&q.outer).chain(&q.holes) {
            p.add(Shape::closed_line(ring(r), thin(eda.edge)));
        }
    }
    for (a, b) in &plan.score {
        p.extend(Shape::dashed_line(
            &[at(*a), at(*b)],
            thin(eda.drc),
            6.0,
            4.0,
        ));
    }
    for (c, d) in &plan.holes {
        let r = (d.to_mm() as f32 * scale / 2.0).max(1.0);
        p.circle_stroke(at(*c), r, thin(eda.via));
    }
    for c in &plan.fiducials {
        p.circle_filled(at(*c), (0.5 * scale).max(1.5), eda.pad);
    }
    if let Some(Drawing {
        kind:
            DrawingKind::Text {
                at: c,
                text,
                height,
                rot,
            },
        ..
    }) = &plan.text
    {
        for s in cc_fab::font::strokes(text, *c, *height, *rot, false) {
            if let Seg::Line { a, b } = s {
                p.line_segment([at(a), at(b)], thin(eda.silk));
            }
        }
    }
}
fn result(ui: &mut Ui, plan: &Result<Plan, String>) {
    let plan = match plan {
        Ok(p) => p,
        Err(e) => return dock::note(ui, Tone::Error, e),
    };
    picture(ui, plan);
    let mm = |v: Nm| (v.to_mm() * 100.0).round() / 100.0;
    let size = format!("{} x {} mm", mm(plan.size.x), mm(plan.size.y));
    forms::info_row(ui, "Panel", &size);
    let used = format!(
        "{:.0} % is board, copies: {}",
        plan.used * 100.0,
        plan.boards.len()
    );
    forms::info_row(ui, "Use", &used);
    for f in &plan.findings {
        let tone = match f.severity {
            Severity::Error => Tone::Error,
            Severity::Warning => Tone::Warning,
            Severity::Info => Tone::Busy,
        };
        dock::note(ui, tone, &f.message);
    }
    if plan.findings.is_empty() {
        dock::note(ui, Tone::Good, "Nothing is too close to a cut");
    }
}
fn change(s: &mut AppState, form: &mut Form, id: &str, v: Value) {
    (form.problem, form.done) = (None, None);
    if s.run(id, v).is_none() {
        let why = s.notice.take().unwrap_or_default();
        form.problem = Some((why, None));
    }
}
fn export(s: &mut AppState, form: &mut Form, go: Go) {
    (form.problem, form.done) = (None, None);
    let path = match output::chosen(s, &form.folder, "panel") {
        Ok(p) => p,
        Err(e) => return form.problem = Some((e, None)),
    };
    let q = json!({"path": path, "overwrite": go.overwrite, "force": go.force});
    match s.session.execute("export.panel", &q) {
        Ok(v) => {
            let n = v["files"].as_array().map_or(0, Vec::len);
            let left = v["left_out"].as_array().into_iter().flatten();
            let left: Vec<&str> = left.filter_map(serde_json::Value::as_str).collect();
            let more = match left.first() {
                None => String::new(),
                Some(l) if left.len() == 1 => format!(". Not in it: {l}"),
                Some(l) => format!(". Not in it: {l}, and {} more like it", left.len() - 1),
            };
            form.done = Some(format!(
                "{} written to {}{more}{}",
                cc_look::text::count(n, "file"),
                path.display(),
                output::older(&v)
            ));
        }
        Err(e) => {
            form.problem = Some(match e.code.as_str() {
                "exists" => (
                    "The folder already holds the files of a panel.".into(),
                    Some((
                        Go {
                            overwrite: true,
                            ..go
                        },
                        "Replace the files",
                    )),
                ),
                "not_ready" => (
                    // The rest is for callers of the command.
                    e.message
                        .split(" Or pass force")
                        .next()
                        .unwrap_or_default()
                        .into(),
                    Some((Go { force: true, ..go }, "Export anyway")),
                ),
                _ => (e.message, None),
            });
        }
    }
}
/// `false` when the user closed the window.
pub fn show(ctx: &egui::Context, s: &mut AppState, form: &mut Form) -> bool {
    let p = s.session.project().clone();
    if p.panel.is_some() && form.plan.as_ref().is_none_or(|(q, _)| !Arc::ptr_eq(q, &p)) {
        form.plan = Some((p.clone(), cc_fab::panel_plan(&p)));
    }
    let mut run = None;
    let mut go = None;
    let open = shell::window(ctx, "table", "Panel for assembly", 860.0, |ui| {
        let Some(q) = &p.panel else {
            dock::note(
                ui,
                Tone::Busy,
                "A panel holds several copies of the board, so that the assembly house can handle them as one.",
            );
            if let Some((text, _)) = &form.problem {
                dock::note(ui, Tone::Error, text);
            }
            if forms::push_button(ui, "Make a panel", true) {
                run = Some(("panel.set", json!({})));
            }
            return;
        };
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(FIELDS);
                run = fields(ui, q, form);
            });
            ui.add_space(Tokens::PAD);
            ui.vertical(|ui| {
                if let Some((_, plan)) = &form.plan {
                    result(ui, plan);
                }
                let own = output::chosen(s, "", "panel").map(|f| f.display().to_string());
                let own = own.unwrap_or_default();
                let mut text = if form.folder.is_empty() {
                    own.clone()
                } else {
                    form.folder.clone()
                };
                let typed = forms::text_row(ui, "Folder", &mut text);
                if pick::browse(ui, s, pick::Pick::Folder, &mut text) || typed {
                    form.folder = if text == own { String::new() } else { text };
                    form.problem = None;
                }
                if let Some((text, retry)) = &form.problem {
                    let tone = if retry.is_some() {
                        Tone::Warning
                    } else {
                        Tone::Error
                    };
                    dock::note(ui, tone, text);
                    if let Some((g, label)) = retry
                        && forms::push_button(ui, label, true)
                    {
                        go = Some(*g);
                    }
                }
                if let Some(text) = &form.done {
                    dock::note(ui, Tone::Good, text);
                }
                ui.horizontal(|ui| {
                    let first = !matches!(form.problem, Some((_, Some(_))));
                    if forms::push_button(ui, "Export panel", first) {
                        go = Some(Go::default());
                    }
                    if forms::push_button(ui, "Remove panel", false) {
                        run = Some(("panel.remove", json!({})));
                    }
                });
            });
        });
    });
    if let Some((id, v)) = run {
        change(s, form, id, v);
        ctx.request_repaint();
    }
    if let Some(go) = go {
        export(s, form, go);
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_before_it_writes_a_bad_panel_or_over_files() {
        let dir = std::env::temp_dir().join(format!("cc-app-panel-{}", std::process::id()));
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let mut f = Form {
            folder: dir.display().to_string(),
            ..Default::default()
        };
        change(&mut s, &mut f, "panel.set", json!({"rows": 3}));
        assert!(f.problem.is_none() && s.session.project().panel.is_some());
        change(&mut s, &mut f, "panel.set", json!({"rows": 0}));
        assert!(
            f.problem.clone().unwrap().0.contains("1 to 400"),
            "{:?}",
            f.problem
        );
        let limit = json!({"limit": {"x": 20_000_000, "y": 20_000_000}});
        change(&mut s, &mut f, "panel.set", limit);
        export(&mut s, &mut f, Go::default());
        let force = f.problem.clone().unwrap().1.unwrap();
        assert!(force.0.force && !dir.exists());
        export(&mut s, &mut f, force.0);
        assert!(f.done.is_some(), "{:?}", f.problem);
        export(&mut s, &mut f, force.0);
        let over = f.problem.clone().unwrap().1.unwrap().0;
        assert_eq!(
            over,
            Go {
                overwrite: true,
                force: true
            }
        );
        export(&mut s, &mut f, over);
        assert!(f.done.is_some(), "{:?}", f.problem);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
