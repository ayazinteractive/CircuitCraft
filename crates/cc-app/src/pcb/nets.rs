//! Nets: the table in the left dock, how they look on the board, and their lengths next to each other.
use super::*;
use crate::prefs::NetLook;
use cc_ui::table;
use egui::{Sense, Ui, vec2};

/// The colors a net can have; the board view is dark in both themes.
fn palette() -> [Color32; 8] {
    let (e, t) = (EdaTokens::dark(), Tokens::dark());
    let [a, b, c, d, f, g] = e.inner;
    [a, b, c, d, f, g, t.success, t.warning]
}
const NAMES: [&str; 8] = [
    "Color 1", "Color 2", "Color 3", "Color 4", "Color 5", "Color 6", "Color 7", "Color 8",
];
fn class_of<'a>(p: &'a Project, n: &NetName) -> Option<&'a NetClass> {
    p.classes.values().find(|c| c.nets.contains(n))
}
fn class_key(c: &NetClass) -> String {
    format!("class:{}", c.name)
}
/// Hands the colors and hidden nets of the preferences to the canvas.
pub fn dress(s: &mut AppState) {
    s.board.colors.clear();
    s.board.quiet.clear();
    if s.prefs.nets.is_empty() {
        return;
    }
    let p = s.session.project().clone();
    let all = palette();
    let mut set = |n: &NetName, look: &NetLook| {
        if let Some(c) = look.color.and_then(|i| all.get(i)) {
            s.board.colors.insert(n.clone(), *c);
        }
        if look.hide {
            s.board.quiet.insert(n.clone());
        }
    };
    for c in p.classes.values() {
        if let Some(look) = s.prefs.nets.get(&class_key(c)) {
            c.nets.iter().for_each(|n| set(n, look));
        }
    }
    // A net of its own color keeps it in a class that has one.
    for (name, look) in s.prefs.nets.iter().filter(|x| !x.0.starts_with("class:")) {
        set(&NetName(name.clone()), look);
    }
}
fn change(s: &mut AppState, key: &str, look: NetLook) {
    if look == NetLook::default() {
        s.prefs.nets.remove(key);
    } else {
        s.prefs.nets.insert(key.into(), look);
    }
}
/// A row of swatches; the first one is "none".
fn swatches(ui: &mut Ui, now: &mut Option<usize>) {
    let t = Tokens::get(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for i in 0..=NAMES.len() {
            let pick = i.checked_sub(1);
            let (rect, r) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            let name = pick.map_or("Layer colors", |i| NAMES[i]);
            let on = *now == pick;
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
            let c = pick.map_or(t.panel, |i| palette()[i]);
            let edge = if on {
                egui::Stroke::new(2.0, t.accent)
            } else {
                egui::Stroke::new(1.0, t.control_border)
            };
            let inner = rect.shrink(3.0);
            ui.painter()
                .rect(inner, Tokens::RADIUS, c, edge, egui::StrokeKind::Outside);
            if pick.is_none() {
                let line = egui::Stroke::new(1.0, t.text_dim);
                ui.painter()
                    .line_segment([inner.left_bottom(), inner.right_top()], line);
            }
            if r.on_hover_text(name).clicked() {
                *now = pick;
            }
        }
    });
}
/// How the net and its class look, and the lengths of the nets it belongs together with.
pub fn sections(ui: &mut Ui, s: &mut AppState, b: &Board, n: &NetName) {
    let p = s.session.project().clone();
    let class = class_of(&p, n);
    dock::section(ui, "On the board", |ui| {
        let mut look = s.prefs.nets.get(&n.0).copied().unwrap_or_default();
        let was = look;
        ui.label("Color of this net");
        swatches(ui, &mut look.color);
        let mut lines = !look.hide;
        forms::check_row(ui, "Show missing connections", &mut lines);
        look.hide = !lines;
        if look != was {
            change(s, &n.0, look);
        }
        if let Some(c) = class {
            let key = class_key(c);
            let mut look = s.prefs.nets.get(&key).copied().unwrap_or_default();
            let was = look;
            ui.label(format!("Color of class {}", c.name));
            swatches(ui, &mut look.color);
            if look != was {
                change(s, &key, look);
            }
        }
    });
    lengths(ui, s, b, &p, n, class);
}
/// The nets of a pair rule or class, what they should measure and what is missing.
fn lengths(
    ui: &mut Ui,
    s: &mut AppState,
    b: &Board,
    p: &Project,
    n: &NetName,
    class: Option<&NetClass>,
) {
    let pair = p.rules.values().find_map(|r| match &r.scope {
        Scope::Pair(x, y) if x == n || y == n => {
            Some((r.name.clone(), vec![x.clone(), y.clone()], r.limits.length))
        }
        _ => None,
    });
    let class = class.filter(|c| (2..=64).contains(&c.nets.len()));
    let class = class.map(|c| (c.name.clone(), c.nets.clone(), c.limits.length));
    let Some((name, nets, limit)) = pair.or(class) else {
        return;
    };
    let long: Vec<(NetName, Nm)> = nets
        .into_iter()
        .map(|n| (n.clone(), properties::net_length(b, &n)))
        .collect();
    let most = long.iter().map(|x| x.1).max().unwrap_or_default();
    dock::section(ui, "Length matching", |ui| {
        let target = limit.map_or(most, |l| l.0.max(most.min(l.1)));
        forms::info_row(ui, "Together", &name);
        let why = if limit.is_some() { "" } else { " (longest)" };
        forms::info_row(ui, "Target", &format!("{}{why}", length(target)));
        let rows: Vec<Vec<String>> = long
            .iter()
            .map(|(n, l)| {
                let d = l.0 - target.0;
                let d = if d == 0 {
                    "0".into()
                } else {
                    format!("{:+.2}", d as f64 / 1e6)
                };
                vec![net_label(n).into(), format!("{:.2}", l.to_mm()), d]
            })
            .collect();
        let col = |title, share, number| table::Column {
            title,
            share,
            number,
        };
        let columns = [
            col("Net", 1.4, false),
            col("mm", 1.0, true),
            col("Difference", 1.2, true),
        ];
        let at = long.iter().position(|x| x.0 == *n);
        if let Some(i) = table::table(ui, "pcb_lengths", &columns, &rows, at) {
            s.board.selected = vec![Item::Net(long[i].0.clone())];
        }
    });
}

/// Every net in one line: class, pads, routed length and what is missing. The headers sort.
pub fn list(ui: &mut Ui, s: &mut AppState, b: &Board, filter: &str) {
    let p = s.session.project().clone();
    let (nets, open) = local(|l| (l.nets.clone(), l.open.clone()));
    let known = local(|l| l.net_rows.take()).filter(|k| Arc::ptr_eq(&k.0, &p) && k.1 == filter);
    let (names, rows) = known.map(|k| k.2).unwrap_or_else(|| {
        let mut pads: BTreeMap<&NetName, usize> = BTreeMap::new();
        for n in b.footprints.values().flat_map(|f| f.nets.values()) {
            *pads.entry(n).or_default() += 1;
        }
        let mut long: BTreeMap<&NetName, f64> = BTreeMap::new();
        for t in b.tracks.values() {
            if let Some(n) = &t.net {
                *long.entry(n).or_default() += board::seg_length(&t.seg);
            }
        }
        let class = |n: &NetName| class_of(&p, n).map_or("", |c| c.name.as_str());
        let hit = |n: &&NetName| left::matches(filter, &format!("{} {}", net_label(n), class(n)));
        let mut found: Vec<NetName> = nets.iter().filter(hit).cloned().collect();
        // What is left to do comes first.
        found.sort_by_key(|n| std::cmp::Reverse(open.get(n).copied().unwrap_or(0)));
        let row = |n: &NetName| {
            let mm = long.get(n).copied().unwrap_or(0.0) / 1e6;
            let pads = pads.get(n).copied().unwrap_or(0).to_string();
            let open = open.get(n).copied().unwrap_or(0).to_string();
            // The class takes the room of the decimals.
            if p.classes.is_empty() {
                vec![net_label(n).into(), pads, format!("{mm:.1}"), open]
            } else {
                let class = class(n).to_string();
                vec![net_label(n).into(), class, pads, format!("{mm:.0}"), open]
            }
        };
        let rows = found.iter().map(row).collect();
        (found, rows)
    });
    if names.is_empty() {
        let text = if nets.is_empty() {
            "No nets on the board yet."
        } else {
            "No net matches the filter."
        };
        dock::empty(ui, text, None);
    } else {
        let col = |title, share, number| table::Column {
            title,
            share,
            number,
        };
        let mut columns = vec![
            col("Net", 2.2, false),
            col("Pads", 1.5, true),
            col("mm", 1.7, true),
            col("Open", 1.6, true),
        ];
        if !p.classes.is_empty() {
            columns.insert(1, col("Class", 1.8, false));
        }
        let picked = s.board.selected.iter().find_map(|i| match i {
            Item::Net(n) => names.iter().position(|x| x == n),
            _ => None,
        });
        if let Some(i) = table::table(ui, "pcb_nets", &columns, &rows, picked) {
            select_item(ui, s, Item::Net(names[i].clone()));
        }
    }
    local(|l| l.net_rows = Some((p, filter.into(), (names, rows))));
}
