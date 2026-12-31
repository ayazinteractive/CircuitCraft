use crate::{pcb, state::AppState};
use cc_canvas::board3d::{LOADING, MaskColor, STALE};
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
                b("view.front", "Front", "front", false),
                b("view.back", "Back", "back", false),
                b("view.isometric", "Isometric", "view3d", false),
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
    cc_canvas::board3d::show(ui, &p, &mut s.board3d);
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
        s.run(&id, serde_json::json!({}));
    }
}
/// Everything here only changes the picture, never the project.
fn settings(ui: &mut egui::Ui, s: &mut AppState, b: Option<&Board>) {
    dock::title(ui, "3D view", None);
    let mut open = false;
    dock::rows(ui, |ui| {
        let names = MaskColor::ALL.map(|m| m.1);
        forms::choice_row(ui, "Solder mask", &names, &mut s.prefs.mask);
        forms::check_row(ui, "Show parts", &mut s.board3d.show_parts);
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
        for n in &s.board3d.notes {
            let tone = if *n == LOADING {
                Tone::Plain
            } else {
                Tone::Warning
            };
            dock::note(ui, tone, n);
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
    use cc_model::FootprintId;
    use eframe::icon_data::IconDataExt;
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

    /// Footprints of the installed library on a board: id, place in mm, degrees, back.
    fn board(w: f64, h: f64, parts: &[(&str, f64, f64, i32, bool)]) -> cc_model::Project {
        use cc_model::*;
        let dir = std::env::temp_dir().join("cc-board3d-index.json");
        let folders = cc_library::Folders::detect();
        let index = cc_library::Index::open(&folders, &dir, &Default::default()).unwrap();
        let mut p = samples::divider();
        let b = p.board.as_mut().unwrap();
        b.footprints.clear();
        let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| Pt::mm(x, y));
        let side = |i: usize| Drawing {
            layer: EDGE,
            width: Nm::mm(0.1),
            kind: DrawingKind::Seg(Seg::Line {
                a: c[i],
                b: c[(i + 1) % 4],
            }),
        };
        b.outline = (0..4).map(side).collect();
        for (i, (id, x, y, deg, back)) in parts.iter().enumerate() {
            let footprint = index.footprint(id).unwrap_or_else(|e| panic!("{id}: {e}"));
            let placed = Placed {
                symbol: Some(SymbolId(i as u128 + 1)),
                designator: format!("U{}", i + 1),
                footprint,
                at: Pt::mm(*x, *y),
                rot: Angle(deg * 1000),
                back: *back,
                locked: false,
                nets: Default::default(),
            };
            b.footprints.insert(FootprintId(i as u128), placed);
        }
        p
    }
    use cc_canvas::board3d::State;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    /// Draws until all models are there and prints how long a frame of the resting and of the turning view takes.
    fn draw(
        p: &Arc<cc_model::Project>,
        size: [f32; 2],
        set: impl Fn(&mut State),
    ) -> egui::ColorImage {
        let ctx = egui::Context::default();
        let last = std::cell::RefCell::new(None);
        let frame = |s: &mut State, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                max_texture_side: Some(8192),
                events,
                ..Default::default()
            };
            let start = Instant::now();
            let mut out = ctx.run_ui(input, |ui| cc_canvas::board3d::show(ui, p, s));
            let ms = start.elapsed().as_secs_f64() * 1e3;
            for d in out.textures_delta.set.iter().flat_map(|d| d.1) {
                let egui::ImageData::Color(i) = d.image.clone();
                if i.height() == size[1] as usize {
                    *last.borrow_mut() = Some(i);
                }
            }
            out.textures_delta.clear();
            ms
        };
        let mut s = State::default();
        s.locate = Some(cc_library::model_file);
        set(&mut s);
        let start = Instant::now();
        frame(&mut s, vec![]);
        while s.notes.contains(&LOADING) {
            std::thread::sleep(Duration::from_millis(5));
            frame(&mut s, vec![]);
            assert!(start.elapsed().as_secs() < 60);
        }
        let loaded = start.elapsed().as_secs_f64() * 1e3;
        std::thread::sleep(Duration::from_millis(1500)); // the finer bodies
        let view = (s.yaw, s.pitch);
        let at = |i: usize| egui::Pos2::new(size[0] / 2.0 + i as f32, size[1] / 2.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: at(0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut s, vec![egui::Event::PointerMoved(at(0)), press(true)]);
        let turn = |i: usize| frame(&mut s, vec![egui::Event::PointerMoved(at(i * 8))]);
        let mut turning: Vec<f64> = (1..15).map(turn).skip(3).collect();
        turning.sort_by(f64::total_cmp);
        frame(&mut s, vec![press(false)]);
        (s.yaw, s.pitch) = view;
        frame(&mut s, vec![]);
        let mut resting: Vec<f64> = (0..5)
            .map(|_| {
                s.zoom *= 1.00001;
                frame(&mut s, vec![])
            })
            .collect();
        resting.sort_by(f64::total_cmp);
        println!(
            "models after {loaded:.0} ms; resting {:.1} ms, turning {:.1} ms {:?}",
            resting[2], turning[5], s.notes
        );
        let image = last.borrow_mut().take().unwrap();
        Arc::unwrap_or_clone(image)
    }
    fn save(name: &str, i: &egui::ColorImage) {
        let dir = std::path::PathBuf::from(
            std::env::var("CC_PICTURES").expect("CC_PICTURES names the folder"),
        );
        std::fs::create_dir_all(&dir).unwrap();
        let over = |c: &egui::Color32| egui::Color32::from_gray(210).blend(*c).to_array();
        let png = egui::IconData {
            rgba: i.pixels().iter().flat_map(over).collect(),
            width: i.width() as u32,
            height: i.height() as u32,
        };
        std::fs::write(dir.join(name), png.to_png_bytes().unwrap()).unwrap();
    }
    const PARTS: [&str; 6] = [
        "Resistor_SMD:R_0805_2012Metric",
        "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
        "Package_QFP:LQFP-48_7x7mm_P0.5mm",
        "Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal",
        "Connector_PinHeader_2.54mm:PinHeader_1x06_P2.54mm_Vertical",
        "Capacitor_THT:CP_Radial_D8.0mm_P3.50mm",
    ];
    /// `CC_PICTURES=<folder> cargo test --release -p cc-app board3d -- --ignored --nocapture`
    #[test]
    #[ignore = "writes pictures to look at"]
    fn single_parts() {
        for id in PARTS {
            let p = Arc::new(board(14.0, 14.0, &[(id, 7.0, 7.0, 0, false)]));
            let i = draw(&p, [900.0, 700.0], |s| s.look(0.5, 0.95));
            save(&format!("part-{}.png", id.split(':').nth(1).unwrap()), &i);
        }
    }
    #[test]
    #[ignore = "writes pictures to look at"]
    fn whole_boards() {
        let mut parts = Vec::new();
        for (i, id) in PARTS.into_iter().enumerate() {
            let x = 12.0 + 16.0 * i as f64;
            parts.push((id, x, 12.0, 0, false));
            parts.push((id, x, 32.0, 30 * i as i32, false));
            parts.push((id, x, 52.0, 30 * i as i32, true));
        }
        parts.push((
            "Button_Switch_THT:SW_DIP_SPSTx03_Slide_6.7x9.18mm_W7.62mm_P2.54mm_LowProfile",
            12.0,
            66.0,
            0,
            false,
        ));
        parts.push((
            "Button_Switch_THT:SW_DIP_SPSTx03_Slide_6.7x9.18mm_W7.62mm_P2.54mm_LowProfile",
            72.0,
            66.0,
            45,
            true,
        ));
        let mut p = board(104.0, 84.0, &parts);
        // Every kind of motion at once, to compare the order of the turns.
        let f = p
            .board
            .as_mut()
            .unwrap()
            .footprints
            .get_mut(&FootprintId(3))
            .unwrap();
        let m = &mut f.footprint.models[0];
        (m.offset, m.scale, m.rotate) = ([1.0, 2.0, 3.0], [1.0, 2.0, 1.0], [20.0, 40.0, 60.0]);
        let dir = std::path::PathBuf::from(std::env::var("CC_PICTURES").unwrap());
        let _ = std::fs::remove_file(dir.join("whole.kicad_pcb"));
        let mut session = Session::new(p);
        session
            .execute(
                "export.kicad_pcb",
                &serde_json::json!({"path": dir.join("whole.kicad_pcb")}),
            )
            .unwrap();
        let p = session.project();
        for (name, yaw, pitch) in [("front", 0.0, 0.0), ("back", PI, PI), ("iso", 0.5, 0.95)] {
            let i = draw(p, [1600.0, 1200.0], |s| s.look(yaw, pitch));
            save(&format!("whole-{name}.png"), &i);
        }
        let many: Vec<_> = (0..200)
            .map(|i| {
                (
                    PARTS[[0, 0, 0, 1, 1, 2, 5, 4, 3, 0][i % 10]],
                    8.0 + 11.0 * (i % 20) as f64,
                    10.0 + 16.0 * (i / 20) as f64,
                    90 * (i / 20) as i32,
                    i % 7 == 0,
                )
            })
            .collect();
        let p = Arc::new(board(228.0, 168.0, &many));
        let i = draw(&p, [1600.0, 1000.0], |s| s.look(0.5, 0.95));
        save("many.png", &i);
        draw(&p, [3200.0, 2000.0], |s| s.look(0.5, 0.95)); // the same on a dense screen
        draw(&p, [1600.0, 1000.0], |s| {
            s.look(0.5, 0.95);
            (s.fit, s.zoom) = (false, 4.0);
        });
        draw(
            &Arc::new(cc_model::samples::divider()),
            [1600.0, 1000.0],
            |_| (),
        );
    }
}
