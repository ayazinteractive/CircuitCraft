//! The PCB canvas: drawing, picking and the hand tools. It reports what the user did; it never edits the board.
mod draw;
mod geometry;
#[cfg(test)]
mod tests;
mod tools;
use crate::View;
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use draw::Draw;
pub use draw::layer_color;
use egui::Pos2;
use geometry::{extent, moved, rats_now};
pub use geometry::{
    is_teardrop, items_in, locate, movable, outline_size, path_length, ratsnest, seg_length,
};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The grid when `State::grid` is not set.
const GRID: i64 = 100_000;
pub type Rats = Arc<Vec<(NetName, Pt, Pt)>>;
/// What the selection filter tells apart. `Text` is every drawing on the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Part,
    Track,
    Via,
    Zone,
    Text,
}
#[derive(Clone, Copy, Debug)]
enum Drag {
    /// Where the pointer went down, and a point of the dragged item that stays on the grid.
    Move {
        from: Pt,
        anchor: Pt,
    },
    Band {
        from: Pos2,
        keep: bool,
    },
}
/// One line of the context menu; an empty id is a separator.
#[derive(Clone, Debug, Default)]
pub struct MenuItem {
    pub id: String,
    pub label: String,
    pub key: String,
}
#[derive(Clone, Debug, Default)]
pub struct State {
    pub view: View,
    pub selected: Vec<Item>,
    /// "select" "track" "pair" "tune" "via" "hole" "text" "line" "rect" "circle" "measure", and the ones that draw an
    /// area: "zone" "keepout" "area" "outline" "stitch". Any other name acts like "select".
    pub tool: String,
    pub active: LayerId,
    pub hidden: BTreeSet<LayerId>,
    pub draft: Vec<Pt>,
    pub findings: Vec<Finding>,
    pub fitted: bool,
    /// The ratsnest of the shown board. `None`: a small board computes its own, a large one draws none.
    pub rats: Option<Rats>,
    /// The nets picked for the "pair" tool.
    pub nets: Vec<NetName>,
    pub hide_grid: bool,
    /// Of the copper layers, show only the active one.
    pub single: bool,
    /// Kinds that cannot be selected.
    pub skip: BTreeSet<Kind>,
    /// Width of the track being drawn, for the preview and the hint. 0: not known yet.
    pub width: Nm,
    /// Snap distance; 0 is the default.
    pub grid: Nm,
    /// What a right click offers.
    pub menu: Vec<MenuItem>,
    /// Keeps the hint next to the pointer away, for example while a list is open there.
    pub no_hint: bool,
    /// The finding that is drawn larger.
    pub finding: Option<usize>,
    /// Pointer position on the board, snapped; `None` outside the canvas.
    pub cursor: Option<Pt>,
    pub hover: Option<Item>,
    pub hover_net: Option<NetName>,
    drag: Option<Drag>,
}
impl State {
    /// Is the layer drawn?
    pub fn shows(&self, l: LayerId) -> bool {
        !self.hidden.contains(&l) && !(self.single && l.0 <= B_CU.0 && l != self.active)
    }
    fn snap(&self, p: Pt) -> Pt {
        let g = if self.grid.0 > 0 { self.grid.0 } else { GRID };
        let f = |v: i64| (v + g / 2).div_euclid(g) * g;
        Pt::new(f(p.x.0), f(p.y.0))
    }
    /// The track being drawn, up to the pointer.
    pub fn track_path(&self) -> Option<Vec<Pt>> {
        let (last, to) = (self.draft.last()?, self.cursor?);
        let mut path = self.draft.clone();
        path.extend(geometry::path45(*last, to).into_iter().skip(1));
        Some(path)
    }
    /// The net of the track being drawn: the one of the copper it started on.
    pub fn track_net(&self, b: &Board) -> Option<NetName> {
        geometry::copper_at(b, *self.draft.first()?, self.active, 0.0)?.1
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Select(Option<Item>),
    Moved {
        footprint: FootprintId,
        to: Pt,
    },
    /// Anything but a single part was dragged.
    MovedItems {
        items: Vec<Item>,
        by: Pt,
    },
    TrackDone {
        layer: LayerId,
        net: Option<NetName>,
        path: Vec<Pt>,
    },
    /// `path` is the centre line.
    PairDone {
        a: NetName,
        b: NetName,
        layer: LayerId,
        path: Vec<Pt>,
    },
    Via(Pt),
    /// The "text" or "hole" tool was clicked here.
    Click(Pt),
    Shape(DrawingKind),
    /// A closed area; which one depends on the tool.
    Area(Vec<Pt>),
    /// The id of a context menu entry.
    Menu(String),
}
pub fn show(ui: &mut egui::Ui, p: &Project, s: &mut State) -> Vec<Event> {
    let mut out = Vec::new();
    let (resp, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
    let r = resp.rect;
    // Layer colors need a dark ground, so the board is dark in the light theme too.
    let d = |v| Draw {
        p: painter.clone(),
        r,
        v,
        e: EdaTokens::dark(),
        t: Tokens::dark(),
    };
    painter.rect_filled(r, 0, Tokens::dark().canvas);
    let Some(b) = &p.board else {
        s.cursor = None;
        return out;
    };
    if !s.fitted && r.width() > 1.0 && r.height() > 1.0 {
        if let Some((lo, hi)) = extent(b) {
            s.view.fit(r, lo, hi);
        }
        s.fitted = true;
    }
    s.view.navigate(ui, &resp);
    let tol = 5.0 / s.view.scale;
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let at = pointer.map(|q| s.view.to_world(r, q));
    let (by, hint) = tools::run(ui, &resp, b, s, at, tol, &mut out);

    resp.context_menu(|ui| {
        for m in &s.menu {
            if m.id.is_empty() {
                ui.separator();
            } else if ui
                .add(egui::Button::new(&m.label).shortcut_text(&m.key))
                .clicked()
            {
                out.push(Event::Menu(m.id.clone()));
                ui.close();
            }
        }
    });

    let rats = match &s.rats {
        Some(v) => v.clone(),
        None if geometry::small(b) => rats_now(ui, resp.id.with("rats"), b),
        None => Rats::default(),
    };
    let ghost = by.map(|by| moved(b, &s.selected, by));
    let d = d(s.view);
    d.board(p, b, s, ghost.as_ref(), by, &rats);
    if let Some(Drag::Band { from, .. }) = s.drag
        && let Some(q) = pointer
    {
        d.band(from, q);
    }
    d.draft(s, at.is_some());
    let hidden = hint.is_empty() || s.no_hint || resp.context_menu_opened();
    if let Some(q) = pointer.filter(|_| !hidden) {
        d.hint(q, &hint);
    }
    out
}
