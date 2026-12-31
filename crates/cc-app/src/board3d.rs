use crate::{pcb, state::AppState};
use cc_canvas::board3d::{MaskColor, STALE};
use cc_look::tokens::Tokens;
use cc_model::{Board, LayerKind};
use cc_ui::{
    dock, forms,
    shell::{self, Button, Section, Status, Tab, Tone},
};
use std::f32::consts::PI;

const EXPORT: &str = "export.kicad_pcb";

pub fn tabs(s: &AppState) -> Vec<Tab> {
    let ready = s.session.project().board.is_some();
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
                b("view.front", "Front", "pcb", false),
                b("view.back", "Back", "flip", false),
                b("view.isometric", "Isometric", "layer", false),
                b("view.fit", "Fit", "fit", false),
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
            ],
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
    notice.strip_prefix("Exported: ")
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
    let mask = MaskColor::ALL.get(s.prefs.mask);
    s.board3d.mask = mask.unwrap_or(&MaskColor::ALL[0]).0;
    s.board3d.transparent = s.prefs.transparent;
    status(ui, s, p.board.as_ref());
    dock::right(ui, "view3d_right", |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| settings(ui, s, p.board.as_ref()));
    });
    if p.board.is_none() {
        let t = Tokens::get(ui.ctx());
        let text = "No board yet. Create one in the PCB workspace, then it is shown here.";
        let font = egui::FontId::proportional(Tokens::BODY);
        let at = ui.available_rect_before_wrap().center();
        ui.painter()
            .text(at, egui::Align2::CENTER_CENTER, text, font, t.text_dim);
        return;
    }
    cc_canvas::board3d::show(ui, &p, &mut s.board3d);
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
        s.run(&id, serde_json::json!({}));
    }
}
/// Everything here only changes the picture, never the project.
fn settings(ui: &mut egui::Ui, s: &mut AppState, b: Option<&Board>) {
    dock::title(ui, "3D view", None);
    let mut open = false;
    let pad = egui::Margin {
        left: Tokens::PAD as i8,
        right: Tokens::PAD as i8,
        top: 0,
        bottom: 12,
    };
    egui::Frame::NONE.inner_margin(pad).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let names = MaskColor::ALL.map(|m| m.1);
        forms::choice_row(ui, "Solder mask", &names, &mut s.prefs.mask);
        forms::check_row(ui, "Show parts", &mut s.board3d.show_parts);
        forms::check_row(ui, "Transparent board", &mut s.prefs.transparent);
        if cfg!(target_os = "macos") && b.is_some() {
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
        for n in &s.board3d.notes {
            dock::note(ui, Tone::Warning, n);
        }
    });
    dock::section(ui, "Mouse", |ui| {
        forms::info_row(ui, "Turn", "Drag");
        forms::info_row(ui, "Move", "Shift+drag or middle button");
        forms::info_row(ui, "Zoom", "Wheel");
    });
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
    fn export_notice_gives_the_path() {
        assert_eq!(
            exported("Exported: /a b/c.kicad_pcb"),
            Some("/a b/c.kicad_pcb")
        );
        assert_eq!(exported("Export failed: the file already exists."), None);
        // The wording belongs to the PCB workspace.
        assert!(include_str!("pcb/output.rs").contains("\"Exported: {}\""));
    }
}
