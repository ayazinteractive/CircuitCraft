//! Other ways to look at a run: one signal over another, an eye diagram, a picture for another program.
use super::{Kind, Sim, form, si};
use cc_canvas::plot::more::{Curve, fold, xy};
use cc_look::tokens::EdaTokens;
use cc_spice::{expr::number, measure};
use cc_ui::{dock, forms, shell::Tone};
use egui::{Rect, Ui};

const VIEWS: [&str; 3] = ["Over the axis", "X-Y", "Eye diagram"];
#[derive(Default)]
pub struct View {
    /// Of `VIEWS`.
    pub kind: usize,
    /// The signal on the x axis.
    pub x: String,
    /// How long a bit of the eye is, in seconds.
    pub bit: String,
    /// A picture was asked for.
    pub shoot: bool,
    /// Where the plots are.
    pub area: Option<Rect>,
}

/// Which view the run can have and is asked for.
fn chosen(sim: &Sim) -> usize {
    match sim.kind() {
        Some(Kind::Time) => sim.view.kind,
        Some(Kind::Dc) => sim.view.kind.min(1),
        _ => 0,
    }
}
pub fn setup(ui: &mut Ui, sim: &mut Sim) {
    let Some(kind @ (Kind::Time | Kind::Dc)) = sim.kind() else {
        return;
    };
    if sim.view.bit.is_empty()
        && let Some(p) = period(sim)
    {
        sim.view.bit = form::text(format!("{:.3e}", p / 2.0).parse().unwrap_or(p));
    }
    let names: Vec<String> = sim.signals.iter().map(|q| q.name.clone()).collect();
    let height = (chosen(sim) == 2).then(|| eye(sim).map(|e| e.1));
    let v = &mut sim.view;
    dock::section(ui, "View", |ui| {
        let views = if kind == Kind::Time {
            &VIEWS[..]
        } else {
            &VIEWS[..2]
        };
        v.kind = v.kind.min(views.len() - 1);
        forms::choice_row(ui, "Curves", views, &mut v.kind);
        if v.kind == 1 {
            form::pick(ui, "X axis", &names, &mut v.x);
        } else if v.kind == 2 {
            forms::figure_row(ui, "Bit time (s)", &mut v.bit);
            match height {
                Some(Err(e)) => dock::note(ui, Tone::Error, &e),
                Some(Ok(h)) => {
                    let text = h.map_or("closed".into(), |h| si(h, "V"));
                    let tip =
                        "Between the lowest one and the highest zero in the middle of the bit";
                    super::value_row(ui, "Eye height", &text, tip);
                }
                None => {}
            }
        }
    });
}
fn period(sim: &Sim) -> Option<f64> {
    let (d, q) = (sim.data.as_ref()?, sim.signal(sim.selected.as_ref()?)?);
    measure::time(&d.x, q.y(d), sim.range()?)?.period
}

type Eye = (Vec<(f64, f64)>, Option<f64>);
/// The selected signal in the visible range, two bits wide with the open part in the middle, and its height.
fn eye(sim: &Sim) -> Result<Eye, String> {
    let bit = number(&sim.view.bit).filter(|b| *b > 0.0);
    let bit = bit.ok_or("Enter how long a bit is, such as 1u")?;
    let found = || {
        let (d, q) = (sim.data.as_ref()?, sim.signal(sim.selected.as_ref()?)?);
        let (a, b) = sim.range()?;
        let (from, to) = (
            d.x.partition_point(|x| *x < a),
            d.x.partition_point(|x| *x <= b),
        );
        Some((d.x.get(from..to)?, q.y(d).get(from..to)?))
    };
    let (x, y) = found().ok_or("Select a signal")?;
    let (low, high) = y
        .iter()
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(*v), b.max(*v))
        });
    let middle = (low + high) / 2.0;
    let edge = y
        .windows(2)
        .position(|w| (w[0] < middle) != (w[1] < middle));
    let edge = edge.ok_or("The signal has no edge in the visible range")?;
    let at = x[edge] + (x[edge + 1] - x[edge]) * (middle - y[edge]) / (y[edge + 1] - y[edge]);
    if (x[x.len() - 1] - at) / bit < 2.0 {
        return Err("The visible range is shorter than two bits".into());
    }
    // An edge stands half a bit from the left, so the eye is open around one bit.
    let points = fold(x, y, at - bit / 2.0, 2.0 * bit);
    // The middle of a bit, also of the halves at both sides: a clock has only ones in one of them.
    let centre = |t: f64| (t / bit - (t / bit).round()).abs() < 0.1;
    let inside = || points.iter().filter(|q| centre(q.0)).map(|q| q.1);
    let one = inside().filter(|v| *v >= middle).min_by(f64::total_cmp);
    let zero = inside().filter(|v| *v < middle).max_by(f64::total_cmp);
    let height = one.zip(zero).map(|(a, b)| a - b);
    // A signal that passes the middle there has closed the eye.
    let height = height.filter(|h| *h > 0.02 * (high - low));
    Ok((points, height))
}

/// Draws the chosen view; `false` when it is the usual one.
pub fn show(ui: &Ui, sim: &Sim, rect: Rect) -> bool {
    let (colors, view) = (EdaTokens::get(ui.ctx()), chosen(sim));
    let Some(d) = sim.data.as_ref().filter(|_| view > 0) else {
        return false;
    };
    if view == 2 {
        if let (Some(q), Ok((points, _))) =
            (sim.selected.as_ref().and_then(|n| sim.signal(n)), eye(sim))
        {
            let color = sim.colors.get(&q.base, &colors).gamma_multiply(0.7);
            let curve = Curve {
                name: &q.name,
                points,
                color,
            };
            xy(ui, rect, &[curve], "s", &q.unit);
        } else {
            let t = cc_look::Tokens::get(ui.ctx());
            super::message(
                ui,
                rect,
                "No eye to draw: see View under Results.",
                t.text_dim,
            );
        }
        return true;
    }
    let Some(over) = sim.signal(&sim.view.x).or(sim.signals.first()) else {
        return false;
    };
    let shown = sim
        .panes
        .iter()
        .flat_map(|p| &p.names)
        .filter_map(|n| sim.signal(n));
    let shown: Vec<_> = shown.filter(|q| q.name != over.name).collect();
    let unit = shown.first().map_or("", |q| q.unit.as_str());
    let (a, b) = sim.range().unwrap_or((f64::NEG_INFINITY, f64::INFINITY));
    // One axis has one unit: the one of the first curve.
    let curves = shown.iter().filter(|q| q.unit == unit).map(|q| Curve {
        name: &q.name,
        points: d
            .x
            .iter()
            .zip(over.y(d).iter().zip(q.y(d)))
            .filter(|p| *p.0 >= a && *p.0 <= b)
            .map(|p| (*p.1.0, *p.1.1))
            .collect(),
        color: sim.colors.get(&q.base, &colors),
    });
    xy(ui, rect, &curves.collect::<Vec<_>>(), &over.unit, unit);
    true
}

/// Puts the plots as they are on the screen into the clipboard.
pub fn copy(ui: &Ui, sim: &mut Sim) {
    let area = sim.view.area.map(|a| a.intersect(ui.ctx().content_rect()));
    let Some(area) = area.filter(|a| std::mem::take(&mut sim.view.shoot) && a.is_positive()) else {
        return;
    };
    let (ctx, scale) = (ui.ctx().clone(), ui.ctx().pixels_per_point());
    ui.ctx().request_screenshot(move |image| {
        ctx.copy_image(image.region(&area, Some(scale)));
        ctx.request_repaint();
    });
}
