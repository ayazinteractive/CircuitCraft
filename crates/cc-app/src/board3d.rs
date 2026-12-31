use crate::{pcb, state::AppState};
use cc_look::tokens::Tokens;
use cc_ui::shell::{Button, Section, Tab, status_pills};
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
    let mut sections = vec![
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
            vec![b("view.parts", "Parts", "component", s.board3d.show_parts)],
        ),
    ];
    if cfg!(target_os = "macos") {
        let open = b("open.solidcraft", "Open in SolidCraft", "open", false);
        sections.push(sec("Output", vec![open]));
    }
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
    let canvas = ui.available_rect_before_wrap();
    cc_canvas::board3d::show(ui, &p, &mut s.board3d);
    let mut notes = s.board3d.notes.clone();
    if p.board.is_none() {
        notes.push("No board yet");
    }
    let warning = Tokens::get(ui.ctx()).warning;
    let pills: Vec<_> = notes.iter().map(|n| (n.to_string(), warning)).collect();
    status_pills(ui, canvas, &pills);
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
            // This one writes to the home folder and starts another app.
            if b.id != "open.solidcraft" {
                assert!(action(&mut s, &b.id), "{}", b.id);
                let mut out = ctx.run_ui(Default::default(), |ui| show(ui, &mut s));
                out.textures_delta.clear();
            }
        }
        assert!(!s.board3d.show_parts && s.board3d.notes.is_empty());
        assert!(!action(&mut s, "drc.run"));
    }
    #[test]
    fn export_notice_gives_the_path() {
        assert_eq!(
            exported("Exported: /a b/c.kicad_pcb"),
            Some("/a b/c.kicad_pcb")
        );
        assert_eq!(exported("Export failed: the file already exists."), None);
        // The wording belongs to pcb.rs.
        assert!(include_str!("pcb.rs").contains("\"Exported: {}\""));
    }
}
