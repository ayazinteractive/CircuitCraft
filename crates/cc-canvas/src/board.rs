//! The PCB canvas: drawing, picking and the hand tools. It reports what the user did; it never edits the board.
mod draw;
mod edge;
mod geometry;
mod slide;
#[cfg(test)]
mod tests;
mod tools;
use crate::View;
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use draw::Draw;
pub use draw::layer_color;
pub use edge::{corners, outline_segs, rounded};
use egui::Pos2;
use geometry::{extent, moved, rats_now};
pub use geometry::{
    is_teardrop, items_in, locate, movable, outline_size, path_length, ratsnest, seg_length,
    seg_pts,
};
pub use slide::{Piece, Slide, replaced, slide_pair, slide_via};
use std::collections::{BTreeMap, BTreeSet};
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
#[derive(Clone, Debug)]
enum Drag {
    /// Where the pointer went down, and a point of the dragged item that stays on the grid.
    Move {
        from: Pt,
        anchor: Pt,
    },
    /// A track or via; what hangs on it follows.
    Slide {
        from: Pt,
        anchor: Pt,
        item: Item,
    },
    Locked,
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
    /// "place" moves the selected part with the pointer. "select" "track" "pair" "tune" "via" "hole" "text" "line" "rect" "circle" "measure" "dimension", and the ones that draw an
    /// area: "zone" "keepout" "area" "outline" "cutout" "stitch". Any other name acts like "select".
    pub tool: String,
    pub active: LayerId,
    pub hidden: BTreeSet<LayerId>,
    pub draft: Vec<Pt>,
    /// Corners of the draft that an arc leads to, and the middle of that arc.
    bends: BTreeMap<usize, Pt>,
    /// The next piece of a board edge is an arc.
    pub arc: bool,
    /// Tracks leave a corner straight first and bend later.
    pub straight: bool,
    /// The board as pushing the track being drawn would leave it.
    pub preview: Option<Arc<Project>>,
    /// Why the track being drawn cannot go there.
    pub blocked: Option<String>,
    /// The zones are being poured: their old copper is shown until the new one is there.
    pub pouring: bool,
    /// What the next click of the "text" or "hole" tool leaves, around the origin.
    pub stamp: Option<Drawing>,
    /// The "dimension" tool measures a radius or a hole: one click on it, not two ends.
    pub round: bool,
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
    /// What the parts being moved are too close to there, and the parts they lie on.
    pub clashes: Vec<Finding>,
    pub overlaps: BTreeSet<FootprintId>,
    /// Colors of nets, over the colors of their layers.
    pub colors: BTreeMap<NetName, egui::Color32>,
    /// Nets whose missing connections are not drawn.
    pub quiet: BTreeSet<NetName>,
    /// How far the selection is being moved now.
    offset: Option<Pt>,
    /// Lines to the parts that the moved ones are in line with.
    guides: Vec<(Pt, Pt)>,
    drag: Option<Drag>,
    /// The differential pairs that the design rules name.
    pairs: Vec<(NetName, NetName)>,
    slide: Option<Slide>,
    /// Where each designator is printed, from the origin of its part, and the hash of what that depends on.
    labels: (u64, BTreeMap<FootprintId, Pt>),
}
impl State {
    /// Is the layer drawn?
    pub fn shows(&self, l: LayerId) -> bool {
        !self.hidden.contains(&l) && !(self.single && l.0 <= B_CU.0 && l != self.active)
    }
    /// Is something on the board being dragged?
    pub fn dragging(&self) -> bool {
        matches!(self.drag, Some(Drag::Move { .. } | Drag::Slide { .. }))
    }
    /// How far the selection is being moved, by a drag or by the "place" tool.
    pub fn offset(&self) -> Option<Pt> {
        self.offset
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
        path.extend(
            geometry::path45(*last, to, self.straight)
                .into_iter()
                .skip(1),
        );
        Some(path)
    }
    /// The net of the track being drawn: the one of the copper it started on.
    pub fn track_net(&self, b: &Board) -> Option<NetName> {
        let q = *self.draft.first()?;
        // A place on a sloping track is rounded.
        geometry::touch_at(b, q, self.active, 2.0, q)?.1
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
    /// A track or via was dragged.
    Slide(Slide),
    /// The click did nothing; this says why.
    Refused(String),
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
    /// What to measure, one place or two, and last where the figure goes.
    Dimension(Vec<Pt>),
    /// A closed board edge or cut-out.
    Edge(Vec<Seg>),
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
    crate::schematic::navigate(&mut s.view, ui, &resp);
    let tol = 5.0 / s.view.scale;
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
    let at = pointer.map(|q| s.view.to_world(r, q));
    let named = p.rules.values().filter(|r| r.limits.pair_gap.is_some());
    let named = named.filter_map(|r| match &r.scope {
        Scope::Pair(a, b) => Some((a.clone(), b.clone())),
        _ => None,
    });
    s.pairs = named.collect();
    let (by, hint) = tools::run(ui, &resp, b, s, at, tol, &mut out);
    s.offset = by;
    if s.dragging() && s.offset.is_some() {
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if s.tool != "select" && resp.hovered() {
        ui.set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    resp.context_menu(|ui| {
        Tokens::menu(ui);
        ui.set_min_width(200.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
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
    geometry::place_labels(b, s);
    let ghost = match &s.slide {
        Some(q) => Some(slide::ghost(b, q)),
        // The preview has the parts in their new place, and their tracks with them.
        None if s.preview.is_some() => None,
        None => by.map(|by| moved(b, &s.selected, by)),
    };
    let d = d(s.view);
    let shown = s.preview.as_ref().and_then(|p| p.board.as_ref());
    d.board(p, shown.unwrap_or(b), s, ghost.as_ref());
    d.rats(b, s, by, &rats);
    d.moving(shown.unwrap_or(b), s);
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
