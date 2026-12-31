//! Exact work: move by numbers, arrays, thermal vias and the properties of a dimension.
use super::*;
use egui::Ui;

#[derive(Default)]
pub struct Form {
    by: [Nm; 2],
    /// Degrees, counterclockwise.
    angle: f64,
    circle: bool,
    copies: bool,
    columns: u32,
    rows: u32,
    step: [Nm; 2],
    center: [Nm; 2],
    count: u32,
    span: f64,
    turn: bool,
    /// Count, pitch and drill typed for the next thermal vias; the others follow the pad and the rules.
    vias: [Option<f64>; 3],
    /// What the command answered for these, and the project and parameters it was asked with.
    plan: Option<(Arc<Project>, Value, Result<Value, String>)>,
    /// The part these are for.
    part: Option<FootprintId>,
}
pub fn open_array(s: &AppState) {
    let b = s.session.project().board.as_ref();
    let part = |id: &FootprintId| b?.footprints.get(id);
    let linked = |id: &FootprintId| part(id).is_some_and(|f| f.symbol.is_some());
    let own = footprints(s);
    local(|l| {
        let f = &mut l.exact;
        if f.columns == 0 {
            (f.columns, f.rows, f.count) = (4, 1, 8);
            f.step = [Nm::mm(5.0); 2];
            (f.span, f.turn) = (360.0, true);
            if let Some((lo, hi)) = b.and_then(board::outline_size) {
                f.center = [Nm((lo.x.0 + hi.x.0) / 2), Nm((lo.y.0 + hi.y.0) / 2)];
            }
        }
        // Parts of the schematic are arranged; there is no second one to make.
        f.copies = !own.iter().any(linked);
        l.window = Some(Window::Array);
    });
}
fn number(ui: &mut Ui, label: &str, v: &mut u32) {
    let mut x = Some(f64::from(*v));
    if forms::number_row(ui, label, &mut x, "")
        && let Some(x) = x.filter(|x| (1.0..=1000.0).contains(x))
    {
        *v = x.round() as u32;
    }
}
fn len(ui: &mut Ui, label: &str, v: &mut Nm) {
    let mut x = Some(*v);
    if length_row(ui, label, &mut x) {
        *v = x.unwrap_or(*v);
    }
}
fn degrees(ui: &mut Ui, label: &str, v: &mut f64) {
    let mut x = Some(*v);
    if forms::number_row(ui, label, &mut x, "°")
        && let Some(x) = x.filter(|x| x.abs() <= 360.0)
    {
        *v = x;
    }
}
fn thousandths(v: f64) -> i32 {
    (v * 1000.0).round() as i32
}
pub fn show(ctx: &egui::Context, s: &mut AppState, moving: bool) {
    let mut f = local(|l| std::mem::take(&mut l.exact));
    let list = items(s);
    let parts: Vec<Item> = footprints(s).into_iter().map(Item::Footprint).collect();
    let mut go = false;
    let title = if moving { "Move by" } else { "Array" };
    let open = shell::window(ctx, "", title, 360.0, |ui| {
        if moving {
            let [x, y] = &mut f.by;
            len(ui, "Right", x);
            len(ui, "Down", y);
            if !parts.is_empty() {
                degrees(ui, "Turn", &mut f.angle);
            }
            ui.label(match list.len() {
                1 => "Counterclockwise turns are positive.".into(),
                n => format!("{n} items move together. Parts turn around their common middle."),
            });
        } else {
            array(ui, &mut f, list.len());
        }
        ui.add_space(Tokens::GAP);
        go = forms::push_button(ui, if moving { "Move" } else { "Create" }, true);
    });
    let done = go
        && if moving {
            shift(s, &f, list, &parts)
        } else {
            create(s, &f, list)
        };
    local(|l| {
        l.exact = f;
        if !open || done {
            l.window = None;
        }
    });
}
fn array(ui: &mut Ui, f: &mut Form, selected: usize) {
    let mut i = usize::from(f.copies);
    if forms::segmented_row(ui, "Do", &["Arrange", "Copy"], &mut i) {
        f.copies = i == 1;
    }
    let mut i = usize::from(f.circle);
    if forms::segmented_row(ui, "Shape", &["Grid", "Circle"], &mut i) {
        f.circle = i == 1;
    }
    if f.circle {
        let [x, y] = &mut f.center;
        len(ui, "Center X", x);
        len(ui, "Center Y", y);
        if f.copies {
            number(ui, "Places", &mut f.count);
        }
        degrees(ui, "Angle", &mut f.span);
        forms::check_row(ui, "Turn the parts too", &mut f.turn);
    } else {
        number(ui, "Columns", &mut f.columns);
        if f.copies {
            number(ui, "Rows", &mut f.rows);
        }
        let [x, y] = &mut f.step;
        len(ui, "Column step", x);
        len(ui, "Row step", y);
    }
    ui.label(match f.copies {
        true => "The selection stays; copies go to the other places.".to_string(),
        false => format!(
            "The part selected first stays; the other {} follow it in the order they were selected.",
            selected.saturating_sub(1)
        ),
    });
}
fn shift(s: &mut AppState, f: &Form, list: Vec<Item>, parts: &[Item]) -> bool {
    let [x, y] = f.by;
    let by = Pt { x, y };
    let turn = f.angle != 0.0 && !parts.is_empty();
    if parts.is_empty() {
        return s
            .run("edit.move", json!({"items": list, "by": by}))
            .is_some();
    }
    let mut q = json!({"items": list, "by": by, "tracks": s.prefs.drag_tracks});
    if turn {
        q["angle"] = json!(thousandths(f.angle));
    }
    let v = s.run("board.shift", q);
    v.iter().for_each(|v| parts::tell(s, v));
    v.is_some()
}
fn create(s: &mut AppState, f: &Form, list: Vec<Item>) -> bool {
    let mut q = json!({"items": list, "copies": f.copies});
    if f.circle {
        let [x, y] = f.center;
        q["circle"] = json!({"center": Pt { x, y }, "angle": thousandths(f.span), "turn": f.turn});
        if f.copies {
            q["circle"]["count"] = json!(f.count);
        }
    } else {
        let [x, y] = f.step;
        q["grid"] = json!({"columns": f.columns, "step": Pt { x, y }});
        if f.copies {
            q["grid"]["rows"] = json!(f.rows);
        }
    }
    let Some(v) = s.run("board.array", q) else {
        return false;
    };
    parts::tell(s, &v);
    if f.copies {
        let new = serde_json::from_value::<Vec<Item>>(v["items"].clone()).unwrap_or_default();
        s.board.selected.extend(new);
    }
    true
}

fn place(s: &mut AppState, q: &Value) {
    let Some(v) = s.run("pour.thermal", q.clone()) else {
        return;
    };
    let mut text = format!(
        "{} placed",
        cc_look::text::count(v["vias"].as_u64().unwrap_or(0) as usize, "thermal via")
    );
    if let Some(n) = v["left_out"].as_u64() {
        text += &format!(", {n} left out: other copper is in the way");
    }
    if let Some(note) = v["note"].as_str() {
        text += &format!(". {note}");
    }
    s.notice = Some(text);
}
/// Vias in the exposed pad of the selected part.
pub fn thermal(ui: &mut Ui, s: &mut AppState, id: FootprintId, f: &Placed) {
    let pads = cc_engine::exposed_pads(&f.footprint);
    let picked = s.board.selected.iter().find_map(|i| match i {
        Item::Pad(_, n) => pads.iter().find(|p| p.number == *n),
        _ => None,
    });
    let Some(pad) = picked.or(pads.first()) else {
        return;
    };
    let mut form = local(|l| std::mem::take(&mut l.exact));
    if form.part != Some(id) {
        (form.part, form.vias) = (Some(id), [None; 3]);
    }
    // Asks the command itself what it would do, so the fields show real numbers.
    let mut q = json!({"id": id, "pad": pad.number});
    let as_count = |v: f64| v.round() as i64;
    let as_length = |v: f64| Nm::mm(v).0;
    let ways: [(&str, &dyn Fn(f64) -> i64); 3] = [
        ("count", &as_count),
        ("pitch", &as_length),
        ("drill", &as_length),
    ];
    for ((key, to), v) in ways.iter().zip(form.vias) {
        if let Some(v) = v {
            q[key] = json!(to(v));
        }
    }
    let p = s.session.project().clone();
    let known = form.plan.take();
    let known = known.filter(|k| Arc::ptr_eq(&k.0, &p) && k.1 == q);
    let plan = known.map(|k| k.2).unwrap_or_else(|| {
        let mut copy = s.session.clone();
        copy.execute("pour.thermal", &q).map_err(|e| e.message)
    });
    dock::section(ui, "Thermal vias", |ui| {
        let size = format!(
            "{}, {} x {} mm",
            pad.number,
            pad.size.x.to_mm(),
            pad.size.y.to_mm()
        );
        forms::info_row(ui, "Pad", &size);
        let told = |key: &str| plan.as_ref().ok()?[key].as_f64();
        let shown = [
            told("columns").zip(told("rows")).map(|(c, r)| c * r),
            told("pitch").map(|v| v / 1e6),
            told("drill").map(|v| v / 1e6),
        ];
        for ((own, shown), (label, unit)) in
            (form.vias.iter_mut().zip(shown)).zip([("Count", ""), ("Pitch", "mm"), ("Drill", "mm")])
        {
            let mut v = own.or(shown);
            if forms::number_row(ui, label, &mut v, unit) {
                *own = v.filter(|x| *x > 0.0 && *x <= 100.0);
            }
        }
        match &plan {
            Err(e) => dock::note(ui, Tone::Warning, e),
            Ok(_) if forms::push_button(ui, "Place vias", false) => place(s, &q),
            Ok(_) => {}
        }
        if form.vias.iter().any(Option::is_some) && forms::push_button(ui, "Use defaults", false) {
            form.vias = [None; 3];
        }
    });
    form.plan = Some((p, q, plan));
    local(|l| l.exact = form);
}

pub fn dimension(ui: &mut Ui, s: &mut AppState, b: &Board, d: &Dimension) {
    dock::title(ui, "Dimension", None);
    let stuck = |a: &Anchor| match a {
        Anchor::Fixed(_) => "a fixed place".to_string(),
        Anchor::Part(id, _) => b
            .footprints
            .get(id)
            .map_or("—".into(), |f| f.designator.clone()),
        Anchor::Via(_) => "a via".into(),
        Anchor::Edge(_) => "the board edge".into(),
        Anchor::Shape(_) => "a drawing".into(),
    };
    dock::rows(ui, |ui| {
        let text = d
            .drawings
            .iter()
            .find_map(|id| match &b.drawings.get(id)?.kind {
                DrawingKind::Text { text, .. } => Some(text.as_str()),
                _ => None,
            });
        forms::info_row(ui, "Figure", text.unwrap_or("—"));
        forms::info_row(ui, "Follows", &stuck(&d.from));
        if let Some(to) = &d.to {
            forms::info_row(ui, "and", &stuck(to));
        }
        ui.label("Drag the figure or a line to move the dimension.");
        if forms::push_button(ui, "Delete", false) {
            action(s, "delete");
        }
    });
}
