use crate::{pcb, state::AppState};
use cc_canvas::board3d::{LOADING, MASKS, STALE};
use cc_look::tokens::Tokens;
use cc_model::{Board, FootprintId, Item, LayerKind, Nm, PadFinish};
use cc_ui::{
    dock, forms,
    shell::{self, Button, Section, Status, Tab, Tone},
};
use serde_json::json;
use std::f32::consts::PI;

const EXPORT: &str = "export.kicad_pcb";

pub fn tabs(s: &AppState) -> Vec<Tab> {
    let ready = s.session.project().board.is_some();
    let some = !s.board3d.selected.is_empty();
    let when = |enabled: bool, b: Button| Button {
        enabled: b.enabled && enabled,
        ..b
    };
    let b = |id: &str, label: &str, icon: &str, active: bool| Button {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        enabled: ready,
        active,
    };
    let sec = |title: &str, buttons: Vec<Button>| Section {
        title: title.into(),
        buttons,
    };
    let sections = vec![
        sec(
            "Camera",
            vec![
                b("view.front", "Front", "front", false),
                b("view.back", "Back", "back", false),
                b("view.isometric", "Isometric", "view3d", false),
                b("view.fit", "Fit", "fit", false),
                when(
                    some,
                    b("view.fit_selected", "Fit selection", "zoom_in", false),
                ),
            ],
        ),
        sec(
            "Show",
            vec![
                b("view.parts", "Parts", "component", s.board3d.show_parts),
                b(
                    "view.transparent",
                    "Transparent board",
                    "eye",
                    s.prefs.transparent,
                ),
                when(
                    some,
                    b("view.hide", "Hide selected parts", "eye_off", false),
                ),
                when(
                    !s.board3d.hidden.is_empty(),
                    b("view.show_all", "Show hidden parts", "ic", false),
                ),
            ],
        ),
        sec(
            "Inspect",
            vec![b(
                "view.measure",
                "Measure between two points",
                "rule",
                s.board3d.measure,
            )],
        ),
    ];
    vec![Tab {
        title: "View".into(),
        sections,
    }]
}

pub fn action(s: &mut AppState, id: &str) -> bool {
    let v = &mut s.board3d;
    match id {
        "view.front" => v.look(0.0, 0.0),
        "view.back" => v.look(PI, PI),
        "view.isometric" => v.look(PI / 4.0, 0.955),
        "view.fit" => v.fit = true,
        "view.fit_selected" => v.fit_selected = true,
        "view.hide" => {
            let selected = std::mem::take(&mut v.selected);
            s.board.selected.retain(|i| match i {
                Item::Footprint(id) => !selected.contains(id),
                _ => true,
            });
            v.hidden.extend(selected);
        }
        "view.show_all" => v.hidden.clear(),
        "view.measure" => {
            v.measure = !v.measure;
            v.points.clear();
        }
        "view.parts" => v.show_parts = !v.show_parts,
        "view.transparent" => s.prefs.transparent = !s.prefs.transparent,
        "open.solidcraft" => {
            // The PCB workspace owns the fab folder and the second click before an overwrite.
            pcb::action(s, EXPORT);
            if let Some(path) = s.notice.as_deref().and_then(exported).map(String::from) {
                s.notice = Some(match open(&path) {
                    Ok(()) => format!("Opened in SolidCraft: {path}"),
                    Err(e) => format!(
                        "The board was exported to {path}, but SolidCraft did not open: {e}"
                    ),
                });
            }
        }
        _ => return false,
    }
    true
}
/// The file named in the notice of a successful export.
fn exported(notice: &str) -> Option<&str> {
    let path = notice.strip_prefix("Exported: ")?;
    // Notes follow as sentences.
    let end = path.find(".kicad_pcb. ").map(|i| i + ".kicad_pcb".len());
    path.get(..end.unwrap_or(path.len()))
}
fn open(path: &str) -> Result<(), String> {
    let out = std::process::Command::new("open")
        .args(["-a", "SolidCraft", path])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    // What the board says; one that says nothing has the colour of the preferences.
    let finish = p.board.as_ref().map(|b| b.finish).unwrap_or_default();
    let usual = MASKS.get(s.prefs.mask).unwrap_or(&MASKS[0]).0;
    s.board3d.mask = finish.mask.unwrap_or(usual);
    s.board3d.tin = finish.pads == Some(PadFinish::Tin);
    s.board3d.transparent = s.prefs.transparent;
    let missing = match &p.board {
        None => Some("No board yet. Create one in the PCB workspace, then it is shown here."),
        Some(b) if !has_outline(b) => {
            Some("The board has no outline yet. Set its size in the PCB workspace.")
        }
        _ => None,
    };
    if missing.is_some() {
        // The canvas does not run, so what it said about the board before would stay.
        s.board3d.size = [0.0; 3];
        s.board3d.notes.clear();
        s.board3d.report = Default::default();
    }
    if let Some(b) = &p.board {
        s.board3d.hidden.retain(|id| b.footprints.contains_key(id));
        // The selection is the one of the PCB workspace.
        let parts = s.board.selected.iter().filter_map(|i| match i {
            Item::Footprint(id) if b.footprints.contains_key(id) => Some(*id),
            _ => None,
        });
        s.board3d.selected = parts.collect();
    }
    status(ui, s, p.board.as_ref());
    dock::right(ui, "view3d_right", |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| settings(ui, s, p.board.as_ref()));
    });
    if let Some(text) = missing {
        let t = Tokens::get(ui.ctx());
        let font = egui::FontId::proportional(Tokens::BODY);
        let at = ui.available_rect_before_wrap().center();
        ui.painter()
            .text(at, egui::Align2::CENTER_CENTER, text, font, t.text_dim);
        return;
    }
    s.board3d.locate = Some(cc_library::model_file);
    if s.board3d.measure
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        action(s, "view.measure");
    }
    cc_canvas::board3d::show(ui, &p, &mut s.board3d);
    match s.board3d.clicked.take() {
        Some(Some(id)) => select(ui, s, Item::Footprint(id)),
        Some(None) => s.board.selected.clear(),
        None => {}
    }
}
/// A click selects; with Shift or Cmd it adds or removes.
fn select(ui: &egui::Ui, s: &mut AppState, item: Item) {
    let more = ui.input(|i| i.modifiers.shift || i.modifiers.command);
    let all = &mut s.board.selected;
    match all.iter().position(|x| *x == item) {
        Some(n) if more => drop(all.remove(n)),
        _ if more => all.push(item),
        _ => *all = vec![item],
    }
}
fn has_outline(b: &Board) -> bool {
    cc_canvas::board::outline_size(b).is_some()
}
fn copper(b: &Board) -> usize {
    let copper = b.layers.iter().filter(|l| l.kind == LayerKind::Copper);
    copper.count()
}
/// "1 layer", "2 layers"
fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}
fn mm(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
fn status(ui: &mut egui::Ui, s: &mut AppState, b: Option<&Board>) {
    let item = |text: String, tone| Status {
        id: String::new(),
        text,
        tone,
    };
    let v = &s.board3d;
    let mut items: Vec<_> = v
        .notes
        .iter()
        .map(|n| match *n {
            STALE => Status {
                id: "pour.fill".into(),
                text: format!("{STALE}, click to fill"),
                tone: Tone::Warning,
            },
            LOADING => item(LOADING.into(), Tone::Plain),
            n => item(n.into(), Tone::Warning),
        })
        .collect();
    if let Some(b) = b {
        let [w, h, thick] = v.size;
        if w > 0.0 {
            items.push(item(format!("{} × {} mm", mm(w), mm(h)), Tone::Plain));
            items.push(item(format!("{} mm thick", mm(thick)), Tone::Plain));
        }
        items.push(item(count(copper(b), "copper layer"), Tone::Plain));
    }
    if let Some(id) = shell::status_bar(ui, &[], &mut 0, &items) {
        s.run(&id, json!({}));
    }
}
/// The colours are part of the project, everything else here only changes the picture.
fn settings(ui: &mut egui::Ui, s: &mut AppState, b: Option<&Board>) {
    dock::title(ui, "3D view", None);
    let mut open = false;
    dock::rows(ui, |ui| {
        ui.add_enabled_ui(b.is_some(), |ui| {
            let names = MASKS.map(|m| m.1);
            let mut mask = MASKS.iter().position(|m| m.0 == s.board3d.mask);
            if forms::choice_row(ui, "Solder mask", &names, mask.get_or_insert_default())
                && let Some(m) = mask.and_then(|i| MASKS.get(i))
            {
                s.run("board.finish", json!({"mask": m.0}));
            }
            let mut finish = usize::from(s.board3d.tin);
            if forms::segmented_row(ui, "Pad finish", &["Gold", "Tin"], &mut finish) {
                let pads = [PadFinish::Gold, PadFinish::Tin][finish.min(1)];
                s.run("board.finish", json!({"pads": pads}));
            }
        });
        forms::check_row(ui, "Show parts", &mut s.board3d.show_parts);
        forms::check_row(
            ui,
            "Show parts that are not fitted",
            &mut s.board3d.show_absent,
        );
        forms::check_row(ui, "Transparent board", &mut s.prefs.transparent);
        if cfg!(target_os = "macos") && b.is_some_and(has_outline) {
            ui.add_space(8.0);
            open = forms::push_button(ui, "Open in SolidCraft", true);
        }
    });
    if open {
        action(s, "open.solidcraft");
    }
    let Some(b) = b else { return };
    dock::section(ui, "Board", |ui| {
        let [w, h, thick] = s.board3d.size;
        if w > 0.0 {
            forms::info_row(ui, "Size", &format!("{} × {} mm", mm(w), mm(h)));
            forms::info_row(ui, "Thickness", &format!("{} mm", mm(thick)));
        }
        forms::info_row(ui, "Copper layers", &copper(b).to_string());
        forms::info_row(ui, "Footprints", &b.footprints.len().to_string());
        if !s.board3d.absent.is_empty() {
            forms::info_row(ui, "Not fitted", &s.board3d.absent.len().to_string());
        }
        for n in &s.board3d.notes {
            let tone = if *n == LOADING {
                Tone::Plain
            } else {
                Tone::Warning
            };
            dock::note(ui, tone, n);
        }
    });
    dock::section(ui, "Fit in the enclosure", |ui| fits(ui, s, b));
    dock::section(ui, "Mouse", |ui| {
        forms::info_row(ui, "Turn", "Drag");
        forms::info_row(ui, "Move", "Right or middle drag");
        forms::info_row(ui, "Zoom", "Wheel");
        forms::info_row(ui, "Select a part", "Click");
    });
}

/// Heights, collisions and what reaches over the edge.
fn fits(ui: &mut egui::Ui, s: &mut AppState, b: &Board) {
    if s.board3d.notes.contains(&LOADING) {
        // Simple shapes stand in until then; their numbers would be wrong.
        dock::note(ui, Tone::Plain, LOADING);
        return;
    }
    let name = |id: &FootprintId| {
        let f = b.footprints.get(id);
        f.map(|f| f.designator.clone()).unwrap_or_default()
    };
    let limit = b.finish.height_limit.map_or(0.0, |v| v.to_mm());
    let r = &s.board3d.report;
    for (side, list) in ["Highest, front", "Highest, back"].iter().zip(&r.heights) {
        let text = list.first().map_or("Nothing".into(), |(p, h)| {
            format!("{} · {} mm", name(p), mm(*h))
        });
        forms::info_row(ui, side, &text);
    }
    let mut typed = Some(limit);
    if forms::number_row(ui, "Height limit", &mut typed, "mm") {
        let limit = Nm::mm(typed.unwrap_or(0.0).clamp(0.0, 1000.0));
        s.run("board.finish", json!({"height_limit": limit}));
    }
    for n in warnings(&s.board3d.report, limit, name) {
        dock::note(ui, Tone::Warning, &n);
    }
}
/// A limit of 0 is none.
fn warnings(
    r: &cc_canvas::board3d::Report,
    limit: f64,
    name: impl Fn(&FootprintId) -> String,
) -> Vec<String> {
    const SHOWN: usize = 20;
    let touching = r.touching.iter();
    let mut all: Vec<String> = touching
        .map(|(a, b)| format!("{} and {} run into each other", name(a), name(b)))
        .collect();
    let high = r.heights.iter().flatten();
    let high = high.filter(|h| limit > 0.0 && f64::from(h.1) > limit + 1e-3);
    all.extend(high.map(|(p, h)| format!("{} is {} mm high", name(p), mm(*h))));
    let over = r.over.iter();
    all.extend(over.map(|(p, d)| {
        format!(
            "{} reaches {} mm over the edge of the board or a cut-out",
            name(p),
            mm(*d)
        )
    }));
    let sunk = r.sunk.iter();
    all.extend(sunk.map(|(p, d)| {
        format!(
            "{} goes {} mm into the board, where it has no hole",
            name(p),
            mm(*d)
        )
    }));
    if all.len() > SHOWN {
        let more = all.len() - SHOWN;
        all.truncate(SHOWN);
        all.push(format!("{more} more"));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_engine::Session;
    #[test]
    fn buttons_are_handled_and_the_view_draws() {
        let mut s = AppState::new(Session::new(cc_model::samples::divider()));
        let ctx = egui::Context::default();
        for b in tabs(&s)
            .iter()
            .flat_map(|t| &t.sections)
            .flat_map(|x| &x.buttons)
        {
            assert!(
                cc_look::icons::names().contains(&b.icon.as_str()),
                "{}",
                b.icon
            );
            assert!(action(&mut s, &b.id), "{}", b.id);
            for _ in 0..2 {
                let mut out = ctx.run_ui(Default::default(), |ui| show(ui, &mut s));
                out.textures_delta.clear();
            }
        }
        assert!(!s.board3d.show_parts && s.board3d.transparent && s.board3d.notes.is_empty());
        assert_eq!(s.board3d.size[..2], [40.0, 30.0]);
        assert!(!action(&mut s, "drc.run"));
    }
    #[test]
    fn hiding_takes_the_part_out_of_the_selection_and_warnings_name_parts() {
        let mut s = AppState::new(Session::new(cc_model::samples::divider()));
        let ctx = egui::Context::default();
        let frame = |s: &mut AppState| {
            let mut out = ctx.run_ui(Default::default(), |ui| show(ui, s));
            out.textures_delta.clear();
        };
        let id = FootprintId(2);
        s.board.selected = vec![Item::Footprint(id)];
        frame(&mut s);
        assert_eq!(s.board3d.selected, [id]);
        assert!(action(&mut s, "view.hide"));
        assert!(s.board.selected.is_empty() && s.board3d.hidden.contains(&id));
        assert!(action(&mut s, "view.show_all") && s.board3d.hidden.is_empty());

        let report = cc_canvas::board3d::Report {
            heights: [vec![(id, 8.5), (FootprintId(1), 2.0)], vec![]],
            touching: vec![(FootprintId(1), id)],
            over: vec![(id, 1.25)],
            sunk: vec![(id, 0.8)],
        };
        let name = |id: &FootprintId| format!("U{}", id.0);
        let all = warnings(&report, 5.0, name);
        assert_eq!(
            all,
            [
                "U1 and U2 run into each other",
                "U2 is 8.5 mm high",
                "U2 reaches 1.25 mm over the edge of the board or a cut-out",
                "U2 goes 0.8 mm into the board, where it has no hole"
            ]
        );
        assert_eq!(warnings(&report, 0.0, name).len(), 3);
    }
    #[test]
    fn colours_and_the_height_limit_come_from_the_project() {
        let mut s = AppState::new(Session::new(cc_model::samples::divider()));
        s.prefs.mask = 4;
        let ctx = egui::Context::default();
        let frame = |s: &mut AppState| {
            let mut out = ctx.run_ui(Default::default(), |ui| show(ui, s));
            out.textures_delta.clear();
        };
        frame(&mut s);
        assert_eq!(s.board3d.mask, MASKS[4].0);
        s.run(
            "board.finish",
            json!({"mask": "blue", "pads": "tin", "height_limit": 100_000}),
        );
        frame(&mut s);
        assert!(s.board3d.mask == cc_model::MaskColor::Blue && s.board3d.tin);
        s.run("edit.undo", json!({}));
        frame(&mut s);
        assert!(s.board3d.mask == MASKS[4].0 && !s.board3d.tin);
    }
    #[test]
    fn export_notice_gives_the_path() {
        assert_eq!(
            exported("Exported: /a b/c.kicad_pcb"),
            Some("/a b/c.kicad_pcb")
        );
        assert_eq!(
            exported("Exported: /a b/c.kicad_pcb. Not replaced, because: c.kicad_pro"),
            Some("/a b/c.kicad_pcb")
        );
        assert_eq!(exported("Export failed: the file already exists."), None);
        // The wording belongs to the PCB workspace.
        let owner = include_str!("pcb/output.rs");
        assert!(owner.contains("\"Exported: {}"));
    }
    #[test]
    fn model_paths_are_found_only_where_a_step_file_is() {
        let dir = std::env::temp_dir().join(format!("cc-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (step, text) = (dir.join("a.step"), dir.join("b.txt"));
        std::fs::write(&step, "").unwrap();
        std::fs::write(&text, "").unwrap();
        let find = |p: &std::path::Path| cc_library::model_file(p.to_str().unwrap());
        assert_eq!(find(&step), Some(step.clone()));
        assert_eq!(find(&dir.join("a.wrl")), Some(step.clone()));
        assert_eq!(find(&text), None);
        for bad in [
            "",
            "a.step",
            "${KIPRJMOD}/a.step",
            "${KICAD9_3DMODEL_DIR",
            "${}/a.step",
        ] {
            assert_eq!(cc_library::model_file(bad), None, "{bad}");
        }
        std::fs::remove_dir_all(dir).unwrap();
        const REAL: &str = "/Resistor_SMD.3dshapes/R_0805_2012Metric.step";
        for var in ["KICAD6_3DMODEL_DIR", "KICAD10_3DMODEL_DIR", "KISYS3DMOD"] {
            match cc_library::model_file(&format!("${{{var}}}{REAL}")) {
                Some(p) => assert!(p.ends_with(&REAL[1..])),
                None => println!("KiCad's models are not installed"),
            }
        }
    }
}
