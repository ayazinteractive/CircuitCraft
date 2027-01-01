//! The layer stack: a table, a drawn cross-section, presets and the impedance calculator.
use super::{color, copper_layers, length_row, local, mm, tools};
use crate::state::AppState;
use cc_canvas::net_label;
use cc_look::{Tokens, fonts};
use cc_model::*;
use cc_ui::{dock, forms, shell, shell::Tone};
use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;

/// The stack as edited, and the impedance question.
pub struct Draft {
    base: Vec<Layer>,
    layers: Vec<Layer>,
    layer: LayerId,
    width: Nm,
    gap: Nm,
    target: f64,
    /// Index into the choices of `apply_to`.
    scope: usize,
}
impl Draft {
    fn new(b: &Board) -> Self {
        Draft {
            base: b.layers.clone(),
            layers: b.layers.clone(),
            layer: F_CU,
            width: Nm(250_000),
            gap: Nm(0),
            target: 50.0,
            scope: 0,
        }
    }
}

/// Copper and dielectric from top to bottom in µm, for a 1.6 mm board: common stacks of board makers.
const FOUR: [i64; 7] = [35, 210, 15, 1065, 15, 210, 35];
const SIX: [i64; 11] = [35, 100, 15, 550, 15, 110, 15, 550, 15, 100, 35];
const TWO: [i64; 3] = [35, 1510, 35];

/// The layers of a preset between the masks of the present stack.
fn preset(old: &[Layer], um: &[i64]) -> Vec<Layer> {
    let body = |l: &Layer| matches!(l.kind, LayerKind::Copper | LayerKind::Dielectric);
    let first = old.iter().position(body).unwrap_or(0);
    let last = um.len() / 2;
    let core = um.iter().copied().max();
    let new = um.iter().enumerate().map(|(i, t)| {
        let n = i / 2;
        let copper = i % 2 == 0;
        let id = match n {
            _ if !copper => LayerId(100 + n as u16),
            0 => F_CU,
            _ if n == last => B_CU,
            _ => LayerId(n as u16),
        };
        // A copper layer keeps the name the user gave it.
        let known = old.iter().find(|l| l.id == id && copper);
        let name = match known {
            Some(l) => l.name.clone(),
            None if !copper && Some(*t) == core => format!("Core {}", n + 1),
            None if !copper => format!("Prepreg {}", n + 1),
            None if n == 0 => "F.Cu".into(),
            None if n == last => "B.Cu".into(),
            None => format!("In{n}.Cu"),
        };
        Layer {
            id,
            name,
            kind: if copper {
                LayerKind::Copper
            } else {
                LayerKind::Dielectric
            },
            thickness: Nm(t * 1000),
            epsilon_r: (!copper).then_some(4.5),
        }
    });
    let (above, rest) = old.split_at(first);
    let below = rest.iter().filter(|l| !body(l));
    above
        .iter()
        .cloned()
        .chain(new)
        .chain(below.cloned())
        .collect()
}
fn physical(l: &&mut Layer) -> bool {
    use LayerKind::*;
    matches!(l.kind, Copper | Dielectric | Mask)
}
fn material(l: &Layer) -> &'static str {
    match l.kind {
        LayerKind::Copper => "Copper",
        LayerKind::Mask => "Solder mask",
        _ if l.name.starts_with("Prepreg") => "Prepreg",
        _ => "Core",
    }
}

/// Copper lines and dielectric blocks, thick layers drawn thinner than they are so every layer can be seen.
fn section(ui: &mut Ui, layers: &[Layer], size: egui::Vec2) {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let shown: Vec<_> = layers
        .iter()
        .filter(|l| {
            use LayerKind::*;
            matches!(l.kind, Copper | Dielectric | Mask)
        })
        .collect();
    let height = |l: &Layer| match l.kind {
        LayerKind::Dielectric => (l.thickness.to_mm() as f32).max(0.05).sqrt().max(0.35),
        LayerKind::Copper => 0.16,
        _ => 0.1,
    };
    let total: f32 = shown.iter().map(|l| height(l)).sum::<f32>().max(0.1);
    let k = (size.y - 8.0) / total;
    let bar = Rect::from_min_max(
        rect.min + vec2(0.0, 4.0),
        pos2(rect.left() + 110.0, rect.bottom()),
    );
    let mut y = bar.top();
    let mut last = f32::NEG_INFINITY;
    for l in shown {
        let h = height(l) * k;
        let r = Rect::from_min_size(pos2(bar.left(), y), vec2(bar.width(), h));
        let c = match l.kind {
            LayerKind::Dielectric => t.warning.lerp_to_gamma(t.panel, 0.72),
            _ => color(l.id),
        };
        ui.painter().rect_filled(r, 0, c);
        let mid = r.center().y;
        // A label only where there is room for it.
        if mid - last > 13.0 {
            last = mid;
            let at = pos2(bar.right() + 10.0, mid);
            ui.painter().line_segment(
                [pos2(bar.right(), mid), pos2(bar.right() + 6.0, mid)],
                Stroke::new(1.0, t.border),
            );
            let text = format!("{}  {}", l.name, mm(l.thickness));
            let font = egui::FontId::proportional(Tokens::SMALL);
            ui.painter()
                .text(at, Align2::LEFT_CENTER, text, font, t.text_dim);
        }
        y += h;
    }
    ui.painter()
        .rect_stroke(bar, 0, Stroke::new(1.0, t.border), StrokeKind::Outside);
}

pub fn show(ctx: &egui::Context, s: &mut AppState) {
    let p = s.session.project().clone();
    let Some(b) = &p.board else {
        local(|l| l.window = None);
        return;
    };
    let mut d = local(|l| l.stack.take())
        .filter(|d| d.base == b.layers)
        .unwrap_or_else(|| Draft::new(b));
    let mut apply = false;
    let open = shell::window(ctx, "stackup", "Layer stack", 860.0, |ui| {
        ui.horizontal(|ui| {
            for (label, um) in [
                ("2 layers", &TWO[..]),
                ("4 layers", &FOUR),
                ("6 layers", &SIX),
            ] {
                if forms::push_button(ui, label, false) {
                    d.layers = preset(&d.layers, um);
                }
            }
            let dim = Tokens::get(ui.ctx()).text_dim;
            ui.colored_label(
                dim,
                "Presets for 1.6 mm. Compare the values with your board maker's.",
            );
        });
        let height = (ui.ctx().content_rect().height() - 270.0).clamp(260.0, 460.0);
        let left = ui.available_width() - 290.0;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left);
                ui.set_min_height(height);
                egui::ScrollArea::vertical()
                    .id_salt("stack_rows")
                    .max_height(height)
                    .show(ui, |ui| dock::rows(ui, |ui| rows(ui, &mut d.layers)));
            });
            ui.vertical(|ui| {
                ui.set_width(274.0);
                section(ui, &d.layers, vec2(274.0, (height - 280.0).max(130.0)));
                impedance(ui, s, &mut d);
            });
        });
        let changed = d.layers != d.base;
        let total: i64 = d.layers.iter().map(|l| l.thickness.0).sum();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(changed, |ui| {
                apply = forms::push_button(ui, "Apply stack", true);
                if forms::push_button(ui, "Revert", false) {
                    d.layers = d.base.clone();
                }
            });
            ui.label(format!("Total {}", mm(Nm(total))));
        });
    });
    if apply
        && s.run("board.stackup", json!({"layers": d.layers}))
            .is_some()
    {
        // The engine may order the layers its own way.
        if let Some(b) = &s.session.project().board {
            d.base = b.layers.clone();
            d.layers = b.layers.clone();
        }
        if !d.layers.iter().any(|l| l.id == s.board.active) {
            s.board.active = F_CU;
        }
        s.notice = Some("Layer stack changed".into());
    }
    local(|l| {
        l.stack = Some(d);
        if !open {
            l.window = None;
        }
    });
}

fn cell(ui: &mut Ui, width: f32, text: &str, ink: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, Tokens::CONTROL), Sense::hover());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        text,
        fonts::body(),
        ink,
    );
}
/// An editable cell; true when a new text was entered.
fn field(ui: &mut Ui, id: (&str, LayerId), width: f32, text: &mut String) -> bool {
    let id = ui.scope_id().with(id);
    let mut now = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| text.clone());
    let edit = egui::TextEdit::singleline(&mut now)
        .id(id.with("edit"))
        .align(egui::Align2::LEFT_CENTER);
    let edit = edit.margin(vec2(8.0, 6.0)).desired_width(width);
    let r = ui.add(edit);
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, now));
        return false;
    }
    ui.data_mut(|d| d.remove_temp::<String>(id));
    let done = r.lost_focus() && now != *text && !ui.input(|i| i.key_pressed(egui::Key::Escape));
    if done {
        *text = now;
    }
    done
}
fn rows(ui: &mut Ui, layers: &mut [Layer]) {
    const W: [f32; 4] = [150.0, 104.0, 100.0, 80.0];
    let t = Tokens::get(ui.ctx());
    ui.spacing_mut().item_spacing = vec2(Tokens::GAP, 2.0);
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        for (text, w) in ["Name", "Material", "Thickness (mm)", "εr"]
            .into_iter()
            .zip(W)
        {
            cell(ui, w, text, t.text_dim);
        }
    });
    for l in layers.iter_mut().filter(physical) {
        let line = vec2(ui.available_width(), Tokens::CONTROL);
        let across = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(line, across, |ui| {
            let (at, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            let c = match l.kind {
                LayerKind::Dielectric => t.warning.lerp_to_gamma(t.panel, 0.72),
                _ => color(l.id),
            };
            ui.painter().rect_filled(at, 2, c);
            field(ui, ("name", l.id), W[0], &mut l.name);
            cell(ui, W[1], material(l), t.text);
            let mut text = l.thickness.to_mm().to_string();
            if field(ui, ("thickness", l.id), W[2], &mut text)
                && let Some(v) = cc_geom::units::parse_length(&text.replace(',', "."))
            {
                l.thickness = v;
            }
            if l.kind == LayerKind::Copper {
                cell(ui, W[3], "–", t.text_dim);
            } else {
                let mut text = l.epsilon_r.map(|e| e.to_string()).unwrap_or_default();
                if field(ui, ("er", l.id), W[3], &mut text)
                    && let Ok(v) = text.replace(',', ".").parse::<f64>()
                    && v.is_finite()
                {
                    l.epsilon_r = Some(v);
                }
            }
        });
    }
}

/// Who a width can be made a rule for: the net classes, then the nets.
enum For {
    Class(ClassId, NetClass),
    Net(NetName),
}
fn impedance(ui: &mut Ui, s: &mut AppState, d: &mut Draft) {
    let p = s.session.project().clone();
    let Some(b) = &p.board else { return };
    dock::section(ui, "Impedance", |ui| {
        if d.layers != d.base {
            dock::note(
                ui,
                Tone::Warning,
                "Apply the stack first; this uses the stored one.",
            );
            return;
        }
        let copper: Vec<_> = copper_layers(b).collect();
        tools::layer_row(ui, "Layer", &copper, &mut d.layer);
        let mut target = Some(d.target);
        if forms::number_row(ui, "Target", &mut target, "Ω") {
            d.target = target.filter(|t| *t > 0.0).unwrap_or(d.target);
        }
        let mut gap = Some(d.gap);
        if length_row(ui, "Pair gap", &mut gap) {
            d.gap = gap.filter(|g| g.0 >= 0).unwrap_or(d.gap);
        }
        // Read only, so it can follow every change. The session is asked directly: a target that cannot be
        // reached belongs in this form, not in a notice.
        let ask = |s: &mut AppState, width: Nm| {
            let mut q = json!({"layer": d.layer, "width": width, "target": d.target});
            if d.gap.0 > 0 {
                q["gap"] = json!(d.gap);
            }
            s.session.execute("board.impedance", &q)
        };
        let width = match ask(s, d.width) {
            Ok(v) => v["width_for_target"].as_i64().map(Nm),
            Err(e) => {
                dock::note(ui, Tone::Error, &e.message);
                return;
            }
        };
        let Some(width) = width else {
            dock::note(ui, Tone::Error, "No width was found for this target.");
            return;
        };
        d.width = width;
        // Widths are rounded to 1 µm; the impedance shown is that of the rounded width.
        let round = Nm((width.0 + 500) / 1000 * 1000);
        forms::info_row(ui, "Track width", &mm(round));
        if let Ok(v) = ask(s, round) {
            let ohms = v["ohms"].as_f64().unwrap_or(0.0);
            let model = v["model"].as_str().unwrap_or_default();
            forms::info_row(ui, "Impedance", &format!("{ohms:.1} Ω"));
            forms::info_row(ui, "Model", model);
        }
        let class = p.classes.iter().map(|(id, c)| For::Class(*id, c.clone()));
        let nets = local(|l| l.nets.clone()).into_iter().map(For::Net);
        let list: Vec<_> = class.chain(nets).collect();
        let names: Vec<_> = list
            .iter()
            .map(|f| match f {
                For::Class(_, c) => format!("Class {}", c.name),
                For::Net(n) => net_label(n).into(),
            })
            .collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        forms::choice_row(ui, "For", &names, &mut d.scope);
        if let Some(f) = list.get(d.scope)
            && forms::push_button(ui, "Make it a rule", false)
        {
            make_rule(s, f, d, round);
        }
    });
}
fn make_rule(s: &mut AppState, f: &For, d: &Draft, width: Nm) {
    let set = |l: &mut Limits| {
        l.width = Some((width, width, width));
        if d.gap.0 > 0 {
            l.pair_gap = Some(d.gap);
        }
    };
    let done = match f {
        For::Class(id, c) => {
            let mut c = c.clone();
            set(&mut c.limits);
            let q = json!({"id": id, "name": c.name, "nets": c.nets, "limits": c.limits});
            s.run("class.set", q)
        }
        For::Net(n) => {
            let old = s.session.project().rules.iter();
            let mut old = old.filter(|(_, r)| r.scope == Scope::Net(n.clone()));
            let (id, mut rule) = old.next().map_or_else(
                || {
                    let rule = Rule {
                        name: format!("{} {} ohm", net_label(n), d.target),
                        scope: Scope::Net(n.clone()),
                        limits: Default::default(),
                    };
                    (None, rule)
                },
                |(id, r)| (Some(*id), r.clone()),
            );
            set(&mut rule.limits);
            let mut q = json!({"name": rule.name, "scope": rule.scope, "limits": rule.limits});
            if let Some(id) = id {
                q["id"] = json!(id);
            }
            s.run("rule.set", q)
        }
    };
    if done.is_some() {
        s.notice = Some(format!("Width rule set: {}", mm(width)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_are_valid_stacks_and_keep_the_other_layers() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let old = s.session.project().board.as_ref().unwrap().layers.clone();
        let other = |v: &[Layer]| {
            let keep = |l: &&Layer| !matches!(l.kind, LayerKind::Copper | LayerKind::Dielectric);
            v.iter().filter(keep).cloned().collect::<Vec<_>>()
        };
        for (um, copper) in [(&FOUR[..], 4), (&SIX, 6), (&TWO, 2)] {
            let new = preset(&old, um);
            assert_eq!(other(&new), other(&old));
            let total: i64 = um.iter().sum();
            assert!((1500..=1650).contains(&total), "{total}");
            let r = s.run("board.stackup", json!({"layers": new}));
            assert!(r.is_some(), "{copper}: {:?}", s.notice);
            let b = s.session.project().board.as_ref().unwrap();
            assert_eq!(copper_layers(b).count(), copper);
        }
    }
    #[test]
    fn a_width_becomes_a_rule_for_the_net() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let d = Draft::new(s.session.project().board.as_ref().unwrap());
        let f = For::Net(NetName("in".into()));
        make_rule(&mut s, &f, &d, Nm(300_000));
        make_rule(&mut s, &f, &d, Nm(310_000));
        let rules: Vec<_> = s.session.project().rules.values().collect();
        let own: Vec<_> = rules
            .iter()
            .filter(|r| r.scope == Scope::Net(NetName("in".into())))
            .collect();
        assert_eq!(own.len(), 1, "{:?}", s.notice);
        assert_eq!(
            own[0].limits.width,
            Some((Nm(310_000), Nm(310_000), Nm(310_000)))
        );
    }
}
