//! What the search finds: actions of every workspace, commands, sheets, parts and nets.
use super::{APP_ACTIONS, HANDLED, WORKSPACES, key_of, runs, tabs};
use crate::state::AppState;
use cc_model::{Item, Pt, SheetId};
use cc_ui::shell::{Command, Kind};
use std::collections::BTreeSet;

pub enum Target {
    /// A button of a workspace.
    Action(usize, String),
    Command(String),
    Place(Place),
}
/// Something in the project.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub sheet: SheetId,
    pub item: Option<Item>,
    pub at: Option<Pt>,
}
/// The list is made once, when the search opens.
pub struct Palette {
    query: String,
    items: Vec<Command>,
    targets: Vec<Target>,
}
impl Palette {
    /// `here`: the workspace on screen; its actions come first.
    pub fn new(s: &AppState, here: usize) -> Self {
        let mut p = Palette {
            query: String::new(),
            items: Vec::new(),
            targets: Vec::new(),
        };
        p.actions(s, here);
        p.project(s);
        p
    }
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool) -> Option<Target> {
        let hit = cc_ui::shell::command_palette(ctx, open, &mut self.query, &self.items)?;
        (hit < self.targets.len()).then(|| self.targets.swap_remove(hit))
    }
    fn add(&mut self, target: Target, item: Command) {
        self.targets.push(target);
        self.items.push(item);
    }
    fn actions(&mut self, s: &AppState, here: usize) {
        let mut seen = BTreeSet::new();
        let others = (0..WORKSPACES.len()).filter(|w| *w != here);
        for w in std::iter::once(here).chain(others) {
            for b in tabs(s, w).into_iter().flat_map(|t| t.sections) {
                for b in b.buttons.into_iter().filter(|b| b.enabled) {
                    // "part.save" in two tabs is one action, "tool.select" in two workspaces is not.
                    if !seen.insert((w, b.id.clone())) {
                        continue;
                    }
                    let item = Command {
                        kind: Kind::Command,
                        id: b.id.clone(),
                        icon: b.icon,
                        title: b.label,
                        detail: if w == here { "" } else { WORKSPACES[w] }.into(),
                        key: key_of(&s.prefs, w, &b.id),
                    };
                    self.add(Target::Action(w, b.id), item);
                }
            }
        }
        let shown = |id: &str| seen.iter().any(|(_, x)| x == id);
        for c in cc_engine::commands() {
            // The shell fills in what these need; the others have a tool or need values first.
            let ok = runs(c.id) && (!c.id.starts_with("project.") || HANDLED.contains(&c.id));
            let start = ["project.new", "project.sample"].contains(&c.id);
            if (ok || start) && !shown(c.id) {
                self.command(s, c.id, c.label, c.icon);
            }
        }
        for (id, label, _) in APP_ACTIONS.into_iter().filter(|a| a.0 != "app.search") {
            let icon = match id {
                "app.left_dock" => "panel_left",
                "app.right_dock" => "panel_right",
                "app.assistant" => "assistant",
                "app.home" => "home",
                "app.save_as" => "save",
                "app.save_copy" => "save",
                "app.revert" | "app.earlier" => "undo",
                "app.messages" | "app.about" | "app.news" | "app.tour" => "info",
                "app.shortcuts" => "keyboard",
                "app.theme" | "app.theme_system" => "theme",
                _ => "settings",
            };
            self.command(s, id, label, icon);
        }
    }
    fn command(&mut self, s: &AppState, id: &str, title: &str, icon: &str) {
        let item = Command {
            kind: Kind::Command,
            id: id.into(),
            icon: icon.into(),
            title: title.into(),
            detail: String::new(),
            key: s.prefs.key_text(id),
        };
        self.add(Target::Command(id.into()), item);
    }
    fn project(&mut self, s: &AppState) {
        // With every channel as a sheet of its own: "U1_CH3" is found too.
        let p = &*s.session.project().expanded();
        let name = |id: &SheetId| p.sheets.get(id).map_or("", |x| &x.name).to_owned();
        let mut place = |kind, icon: &str, title: String, detail: String, place| {
            let item = Command {
                kind,
                id: String::new(),
                icon: icon.into(),
                title,
                detail,
                key: String::new(),
            };
            self.add(Target::Place(place), item);
        };
        for (id, sheet) in &p.sheets {
            let to = Place {
                sheet: *id,
                item: None,
                at: None,
            };
            place(Kind::Sheet, "sheet", sheet.name.clone(), "Sheet".into(), to);
        }
        for (id, sheet) in &p.sheets {
            for (y, x) in &sheet.symbols {
                let value = x.fields.get("value").cloned().unwrap_or_default();
                let part = p.parts.get(&x.part).map_or("", |x| &x.name);
                let detail = if value.is_empty() { part.into() } else { value };
                let to = Place {
                    sheet: *id,
                    item: Some(Item::Symbol(*id, *y)),
                    at: Some(x.at),
                };
                let detail = format!("{detail}, {}", name(id));
                place(Kind::Part, "component", x.label(), detail, to);
            }
        }
        for net in cc_net::extract(p).0 {
            let wire = net.wires.first();
            let point = |(sheet, w)| p.sheets.get(sheet)?.wires.get(w)?.path.first().copied();
            let to = Place {
                sheet: wire.map_or(p.root, |w| w.0),
                at: wire.and_then(|(a, b)| point((a, b))),
                item: Some(Item::Net(net.name.clone())),
            };
            let detail = format!("Net, {}", cc_look::text::count(net.pins.len(), "pin"));
            place(
                Kind::Net,
                "net",
                cc_canvas::net_label(&net.name).into(),
                detail,
                to,
            );
        }
    }
}
/// Selects a place and moves it into view: on the board if that is on screen, otherwise on its sheet.
/// Returns the workspace that shows it.
pub fn reveal(s: &mut AppState, place: &Place, here: usize) -> usize {
    let p = s.session.project().clone();
    if let (1, Some(item), Some(board)) = (here, &place.item, &p.board) {
        let found = match item {
            Item::Symbol(_, id) => {
                let id = p.expanded().footprint_of(*id);
                id.and_then(|id| Some((Item::Footprint(id), board.footprints.get(&id)?.at)))
            }
            _ => None,
        };
        if let Some((item, at)) = found {
            s.board.selected = vec![item];
            s.board.view.center = (at.x.0 as f64, at.y.0 as f64);
            s.board.fitted = true;
            return 1;
        }
    }
    crate::schematic::go_to(s, place.sheet);
    // A part is selected as it is drawn; the channel on view says which one it is.
    let drawn = |i: &Item| match i {
        Item::Symbol(_, id) => p.drawn(*id).map(|(u, k)| Item::Symbol(u.drawing, k)),
        i => Some(i.clone()),
    };
    s.schematic.selected = place.item.iter().filter_map(drawn).collect();
    s.schematic.fitted = place.at.is_some();
    if let Some(at) = place.at {
        s.schematic.show_at(at);
    }
    0
}
