use super::props::fitted;
use super::*;
use cc_look::Tokens;
use egui::{Event as Input, Key, Modifiers, Pos2, Rect, Shape, pos2, vec2};

const SCREEN: egui::Vec2 = vec2(1280.0, 720.0);
fn divider() -> AppState {
    AppState::new(cc_engine::Session::new(samples::divider()))
}
fn run(
    ctx: &egui::Context,
    s: &mut AppState,
    size: egui::Vec2,
    events: Vec<Input>,
) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        focused: true,
        ..Default::default()
    };
    ctx.run_ui(input, |ui| show(ui, s))
}
/// Returns the texts drawn and their centers.
fn frame(ctx: &egui::Context, s: &mut AppState, events: Vec<Input>) -> Vec<(String, Pos2)> {
    fn walk(shape: &Shape, out: &mut Vec<(String, Pos2)>) {
        match shape {
            Shape::Vec(all) => all.iter().for_each(|x| walk(x, out)),
            Shape::Text(t) => {
                out.push((t.galley.text().into(), t.visual_bounding_rect().center()));
            }
            _ => {}
        }
    }
    let mut full = run(ctx, s, SCREEN, events);
    full.textures_delta.clear();
    let mut out = Vec::new();
    full.shapes.iter().for_each(|x| walk(&x.shape, &mut out));
    out
}
fn press(button: egui::PointerButton, pos: Pos2, pressed: bool) -> Input {
    Input::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}
fn click_with(
    ctx: &egui::Context,
    s: &mut AppState,
    at: Pos2,
    button: egui::PointerButton,
) -> Vec<(String, Pos2)> {
    frame(ctx, s, vec![Input::PointerMoved(at)]);
    frame(ctx, s, vec![press(button, at, true)]);
    frame(ctx, s, vec![press(button, at, false)]);
    frame(ctx, s, vec![])
}
fn click(ctx: &egui::Context, s: &mut AppState, at: Pos2) -> Vec<(String, Pos2)> {
    click_with(ctx, s, at, egui::PointerButton::Primary)
}
fn key(ctx: &egui::Context, s: &mut AppState, key: Key, modifiers: Modifiers) {
    let down = |pressed| Input::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    frame(ctx, s, vec![Input::ModifiersChanged(modifiers), down(true)]);
    frame(
        ctx,
        s,
        vec![down(false), Input::ModifiersChanged(Modifiers::NONE)],
    );
}
fn find(texts: &[(String, Pos2)], what: &str) -> Pos2 {
    let hit = texts.iter().find(|t| t.0 == what);
    hit.unwrap_or_else(|| panic!("{what} is not drawn: {texts:?}"))
        .1
}
/// The space of the canvas, as the last frame drew it.
fn canvas(ctx: &egui::Context, s: &AppState) -> Rect {
    ctx.read_response(s.schematic.widget.unwrap()).unwrap().rect
}
fn on_screen(ctx: &egui::Context, s: &AppState, at: Pt) -> Pos2 {
    s.schematic.view.to_screen(canvas(ctx, s), at)
}
fn select(s: &mut AppState, ids: &[u128]) {
    let sheet = s.schematic.sheet;
    let items = ids.iter().map(|n| Item::Symbol(sheet, SymbolId(*n)));
    s.schematic.selected = items.collect();
}
fn sheet(s: &AppState) -> &Sheet {
    &s.session.project().sheets[&s.schematic.sheet]
}
fn symbol(s: &AppState, id: u128) -> &Symbol {
    &sheet(s).symbols[&SymbolId(id)]
}

#[test]
fn every_tool_and_selection_draws() {
    for project in [Project::default(), samples::divider()] {
        let mut s = AppState::new(cc_engine::Session::new(project));
        let ctx = egui::Context::default();
        let all: Vec<String> = tabs(&s)
            .iter()
            .flat_map(|t| &t.sections)
            .flat_map(|x| &x.buttons)
            .map(|b| b.id.clone())
            .collect();
        for id in all {
            assert!(action(&mut s, &id), "{id}");
            frame(&ctx, &mut s, vec![Input::PointerMoved(pos2(600.0, 300.0))]);
            frame(&ctx, &mut s, vec![]);
        }
        assert!(!action(&mut s, "no.such"));
    }
}
#[test]
fn every_toolbar_icon_exists() {
    let names = cc_look::icons::names();
    for b in tabs(&divider())
        .iter()
        .flat_map(|t| &t.sections)
        .flat_map(|x| &x.buttons)
    {
        assert!(names.contains(&b.icon.as_str()), "{}: {}", b.id, b.icon);
    }
}
#[test]
fn placed_parts_reach_the_project() {
    let mut s = divider();
    let root = s.session.project().root;
    s.schematic.sheet = root;
    let before = sheet(&s).symbols.len();
    for (i, (name, ..)) in PARTS.iter().enumerate() {
        action(&mut s, &format!("place:{name}"));
        let at = Pt::new(GRID * (100 + 10 * i as i64), 0);
        let part = s.schematic.ghost.unwrap();
        let depth = s.session.undo_depth();
        handle(
            &mut s,
            root,
            Event::Place {
                part,
                at,
                rot: Angle(0),
            },
        );
        assert_eq!(s.session.undo_depth(), depth + 1);
    }
    assert_eq!(
        sheet(&s).symbols.len(),
        before + PARTS.len(),
        "{:?}",
        s.notice
    );
    // A part of the project is placed by its id.
    let own = *s.session.project().parts.keys().next().unwrap();
    pick(&mut s, &String::from(own), None);
    assert_eq!(s.schematic.ghost, Some(own));
    pick(&mut s, "no such part", None);
    assert!(s.notice.take().unwrap().contains("no such part"));
}
#[test]
fn sheets_and_marks_go_to_the_shown_sheet() {
    let mut s = divider();
    let ctx = egui::Context::default();
    frame(&ctx, &mut s, vec![]);
    let root = s.schematic.sheet;
    assert!(!s.schematic.grid_off && root == s.session.project().root);
    let (at, size) = (Pt::new(0, 38_100_000), Pt::new(25_400_000, 12_700_000));
    action(&mut s, "tool.sheet");
    assert_eq!(s.schematic.name, "Sheet 2");
    handle(&mut s, root, Event::Sheet { at, size });
    let child = sheet(&s).children[0].clone();
    assert_eq!((child.at, child.size), (at, size), "{:?}", s.notice);
    assert_eq!(s.schematic.tool, "select");

    action(&mut s, "tool.port");
    let port = Event::Port {
        sheet: child.sheet,
        at,
    };
    handle(&mut s, root, port.clone());
    assert!(s.notice.take().unwrap().contains("name"));
    s.schematic.name = "out".into();
    handle(&mut s, root, port);
    assert_eq!(sheet(&s).children[0].ports, [("out".to_string(), at)]);

    handle(&mut s, root, Event::Enter(child.sheet));
    s.prefs.schematic_grid = false;
    frame(&ctx, &mut s, vec![]);
    assert!(s.schematic.grid_off && s.schematic.sheet == child.sheet);
    handle(&mut s, child.sheet, Event::NoConnect(at));
    handle(&mut s, child.sheet, Event::WireDone(vec![at, at + size]));
    assert_eq!((sheet(&s).no_connects.len(), sheet(&s).wires.len()), (1, 1));
    // A second click on the mark removes it.
    handle(&mut s, child.sheet, Event::NoConnect(at));
    assert!(sheet(&s).no_connects.is_empty());
    let p = s.session.project().clone();
    assert_eq!(hierarchy(&p), [(root, 0), (child.sheet, 1)]);
    action(&mut s, "sheet.up");
    assert_eq!(s.schematic.sheet, root);
    assert!(parent(&p, root).is_none());

    s.schematic.selected = vec![Item::Sheet(root, child.sheet)];
    action(&mut s, "delete");
    assert_eq!(s.session.project().sheets.len(), 1, "{:?}", s.notice);
}
#[test]
fn hierarchy_survives_cycles_and_lost_sheets() {
    let mut p = Project {
        root: SheetId(1),
        ..Default::default()
    };
    let link = |sheet| SheetRef {
        repeat: 0,
        channel: None,
        sheet: SheetId(sheet),
        at: Pt::default(),
        size: Pt::default(),
        ports: vec![],
    };
    for (id, children) in [(1, vec![2, 9]), (2, vec![1, 2]), (3, vec![])] {
        let sheet = Sheet {
            children: children.into_iter().map(link).collect(),
            ..Default::default()
        };
        p.sheets.insert(SheetId(id), sheet);
    }
    let want = [(SheetId(1), 0), (SheetId(2), 1), (SheetId(3), 0)];
    assert_eq!(hierarchy(&p), want);
}
#[test]
fn finding_is_selected_and_centred_on_its_sheet() {
    let mut s = divider();
    let root = s.session.project().root;
    let q = json!({"name": "A", "at": {"x": 0, "y": 90_000_000}});
    s.run("schematic.sheet_add", q).unwrap();
    let child = s.session.project().sheets[&root].children[0].sheet;
    let at = Pt::new(12_700_000, 25_400_000);
    let part = json!({"part": "R", "at": at, "sheet": child});
    let id = s.run("schematic.place", part).unwrap()["id"].clone();
    let ctx = egui::Context::default();
    action(&mut s, "erc.run");
    frame(&ctx, &mut s, vec![]);
    assert!(s.schematic.findings && s.schematic.sheet == root);
    let d = local(&ctx).lock().unwrap().derived.clone().unwrap();
    let id: SymbolId = serde_json::from_value(id).unwrap();
    let item = Item::Symbol(child, id);
    let f = d
        .findings
        .iter()
        .find(|f| f.subjects.contains(&item))
        .unwrap();
    // The list is in the left dock; a click on the text opens the place.
    let texts = frame(&ctx, &mut s, vec![]);
    let row = find(&texts, &f.message);
    assert!(row.x < 240.0, "{row:?}");
    click(&ctx, &mut s, row);
    assert_eq!(s.schematic.sheet, child);
    assert!(s.schematic.selected.contains(&item));
    let view = s.schematic.view;
    let place = f.at.unwrap();
    assert_eq!(view.center, (place.x.0 as f64, place.y.0 as f64));
    frame(&ctx, &mut s, vec![]);
    assert_eq!(s.schematic.view, view);
    action(&mut s, "erc.run");
    assert!(!s.schematic.findings);
}
#[test]
fn escape_goes_back_one_step_at_a_time() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![]);
    select(&mut s, &[2]);
    action(&mut s, "tool.wire");
    s.schematic.draft = vec![Pt::default()];
    let esc = |s: &mut AppState| key(&ctx, s, Key::Escape, Modifiers::NONE);
    esc(&mut s);
    assert!(s.schematic.draft.is_empty() && s.schematic.tool == "wire");
    esc(&mut s);
    assert!(s.schematic.tool == "select" && s.schematic.selected.len() == 1);
    esc(&mut s);
    assert!(s.schematic.selected.is_empty());
}
#[test]
fn copy_paste_follows_the_pointer_and_cut_removes() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![]);
    select(&mut s, &[2, 4]);
    let mut out = run(&ctx, &mut s, SCREEN, vec![Input::Copy]);
    out.textures_delta.clear();
    let clip = out.platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    });
    let clip = clip.unwrap();
    frame(&ctx, &mut s, vec![Input::Paste(clip.clone())]);
    assert_eq!(s.schematic.tool, "paste", "{:?}", s.notice);
    let before = sheet(&s).symbols.len();
    let at = canvas(&ctx, &s).right_bottom() - vec2(150.0, 150.0);
    click(&ctx, &mut s, at);
    assert_eq!(sheet(&s).symbols.len(), before + 2, "{:?}", s.notice);
    assert_eq!(
        (s.schematic.tool.as_str(), s.schematic.selected.len()),
        ("select", 2)
    );
    frame(&ctx, &mut s, vec![Input::Cut]);
    assert_eq!(sheet(&s).symbols.len(), before);
    frame(&ctx, &mut s, vec![Input::Paste("hello".into())]);
    assert!(s.schematic.tool == "select" && s.notice.is_some());
}
#[test]
fn keys_act_on_the_whole_selection() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![]);
    let empty = canvas(&ctx, &s).left_bottom() + vec2(30.0, -30.0);
    click(&ctx, &mut s, empty);
    key(&ctx, &mut s, Key::A, Modifiers::COMMAND);
    let all = sheet(&s).symbols.len() + sheet(&s).wires.len();
    assert_eq!(s.schematic.selected.len(), all);
    select(&mut s, &[2, 4]);
    let old = [2, 4].map(|n| symbol(&s, n).clone());
    let depth = s.session.undo_depth();
    key(&ctx, &mut s, Key::ArrowRight, Modifiers::NONE);
    for (n, y) in [2, 4].into_iter().zip(&old) {
        assert_eq!(symbol(&s, n).at, y.at + Pt::new(GRID, 0), "{:?}", s.notice);
    }
    key(&ctx, &mut s, Key::X, Modifiers::NONE);
    assert!(
        [2, 4]
            .iter()
            .zip(&old)
            .all(|(n, y)| symbol(&s, *n).mirror != y.mirror)
    );
    assert_eq!(s.session.undo_depth(), depth + 2);
    key(&ctx, &mut s, Key::D, Modifiers::COMMAND);
    assert_eq!(sheet(&s).symbols.len(), 7, "{:?}", s.notice);
    key(&ctx, &mut s, Key::Delete, Modifiers::NONE);
    assert_eq!(sheet(&s).symbols.len(), 5);
}
#[test]
fn deleting_takes_the_loose_marks_along() {
    let mut s = divider();
    s.schematic.sheet = s.session.project().root;
    assert_eq!(sheet(&s).junctions.len(), 2);
    let depth = s.session.undo_depth();
    // Wire 3 only leaves the junction on wire 2, which still runs through it.
    s.schematic.selected = vec![Item::Wire(s.schematic.sheet, WireId(3))];
    action(&mut s, "delete");
    assert_eq!(sheet(&s).junctions.len(), 2);
    action(&mut s, "select_all");
    action(&mut s, "delete");
    assert!(sheet(&s).junctions.is_empty(), "{:?}", s.notice);
    assert_eq!(s.session.undo_depth(), depth + 2);
}
#[test]
fn lost_connections_are_reported() {
    let mut s = divider();
    let reply = |pins: &[&str]| json!({"disconnected": pins});
    report_cut(&mut s, &[json!({}), json!({"disconnected": []})]);
    assert_eq!(s.notice, None);
    report_cut(
        &mut s,
        &[reply(&["R1.2 from net out"]), reply(&["a", "b", "c", "d"])],
    );
    let text = s.notice.take().unwrap();
    assert_eq!(text, "Disconnected: R1.2 from net out, a, b, c and 1 more");
    // R2 is placed on the middle of a wire and then dragged off it.
    let root = s.session.project().root;
    s.schematic.sheet = root;
    let at = Pt::new(7 * GRID, 6 * GRID);
    let q = json!({"part": "R", "at": at, "sheet": root});
    let id = s.run("schematic.place", q).unwrap()["id"].clone();
    let symbol: SymbolId = serde_json::from_value(id).unwrap();
    let to = at + Pt::new(0, 5 * GRID);
    handle(&mut s, root, Event::Moved { symbol, to });
    let text = s.notice.take().unwrap_or_default();
    assert!(text.contains("from net"), "{text:?}");
}
#[test]
fn a_typed_value_reaches_every_selected_part() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![]);
    select(&mut s, &[2, 4]);
    frame(&ctx, &mut s, vec![]);
    let texts = frame(&ctx, &mut s, vec![]);
    // R1 is 330 and R2 is 1k.
    let field = find(&texts, "Mixed");
    click(&ctx, &mut s, field);
    frame(&ctx, &mut s, vec![Input::Text("47k".into())]);
    // A click on the empty canvas ends the edit; the value goes to the parts that were selected.
    let empty = canvas(&ctx, &s).left_bottom() + vec2(30.0, -30.0);
    click(&ctx, &mut s, empty);
    for n in [2, 4] {
        assert_eq!(symbol(&s, n).fields["value"], "47k", "{:?}", s.notice);
    }
    assert_eq!(symbol(&s, 3).fields["value"], "1N4148");
    assert!(s.schematic.selected.is_empty());
}
#[test]
fn fitted_and_new_fields_are_set() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![]);
    select(&mut s, &[2]);
    frame(&ctx, &mut s, vec![]);
    let texts = frame(&ctx, &mut s, vec![]);
    let texts = click(&ctx, &mut s, find(&texts, "Fitted"));
    assert!(!fitted(symbol(&s, 2)), "{:?}", s.notice);
    // Labels are in the left third of the row, the field is to the right of it.
    for (label, text) in [("Field name", "mpn"), ("Field value", "RC0603")] {
        click(&ctx, &mut s, find(&texts, label) + vec2(130.0, 0.0));
        frame(&ctx, &mut s, vec![Input::Text(text.into())]);
        key(&ctx, &mut s, Key::Enter, Modifiers::NONE);
    }
    assert_eq!(symbol(&s, 2).fields["mpn"], "RC0603", "{:?}", s.notice);
}
/// The label of the net is on another wire than the selected one.
#[test]
fn the_net_of_a_wire_is_renamed_in_place() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![]);
    let root = s.schematic.sheet;
    s.schematic.selected = vec![Item::Wire(root, WireId(3))];
    frame(&ctx, &mut s, vec![]);
    let texts = frame(&ctx, &mut s, vec![]);
    let dock = canvas(&ctx, &s).right();
    let field = texts
        .iter()
        .find(|t| t.0 == "out" && t.1.x > dock)
        .unwrap()
        .1;
    click(&ctx, &mut s, field);
    key(&ctx, &mut s, Key::A, Modifiers::COMMAND);
    frame(&ctx, &mut s, vec![Input::Text("sense".into())]);
    key(&ctx, &mut s, Key::Enter, Modifiers::NONE);
    let name = |n| sheet(&s).wires[&WireId(n)].net_name.clone();
    assert_eq!(name(2).as_deref(), Some("sense"), "{:?}", s.notice);
    assert_eq!(name(3), None);
}
#[test]
fn the_menu_fits_what_was_clicked() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![]);
    let at = on_screen(&ctx, &s, symbol(&s, 4).at);
    let right = egui::PointerButton::Secondary;
    click_with(&ctx, &mut s, at, right);
    let texts = frame(&ctx, &mut s, vec![]);
    assert_eq!(
        s.schematic.selected,
        [Item::Symbol(s.schematic.sheet, SymbolId(4))]
    );
    click(&ctx, &mut s, find(&texts, "Rotate"));
    assert_eq!(symbol(&s, 4).rot, Angle(90_000), "{:?}", s.notice);
    let empty = canvas(&ctx, &s).left_bottom() + vec2(30.0, -30.0);
    click_with(&ctx, &mut s, empty, right);
    let texts = frame(&ctx, &mut s, vec![]);
    find(&texts, "Select all");
    assert!(!texts.iter().any(|t| t.0 == "Rotate"));
}
#[test]
fn quick_menus_open_at_the_pointer_and_close() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    frame(&ctx, &mut s, vec![Input::PointerMoved(pos2(500.0, 60.0))]);
    select(&mut s, &[2, 4]);
    action(&mut s, "menu.align");
    frame(&ctx, &mut s, vec![]);
    frame(&ctx, &mut s, vec![]);
    let texts = frame(&ctx, &mut s, vec![]);
    click(&ctx, &mut s, find(&texts, "Align top"));
    assert!(s.schematic.menu.is_empty(), "{}", s.schematic.menu);
    assert_ne!(symbol(&s, 4).at, Pt::new(14 * GRID, 0), "{:?}", s.notice);
    action(&mut s, "menu.power");
    for _ in 0..2 {
        frame(&ctx, &mut s, vec![]);
    }
    let texts = frame(&ctx, &mut s, vec![]);
    click(&ctx, &mut s, find(&texts, "VCC"));
    assert_eq!(s.schematic.tool, "place");
    assert_eq!(s.schematic.ghost_part.as_ref().unwrap().name, "VCC");
}
#[test]
fn the_filter_looks_into_closed_groups() {
    let s = divider();
    let project = s.session.project().clone();
    let d = Derived {
        nets: cc_net::extract(&project).0,
        findings: vec![],
        flat: project.clone(),
        uses: project.uses(),
        channel: None,
        project,
    };
    let closed = ["g:parts".to_string()].into();
    let labels = |filter: &str| -> Vec<String> {
        let mut c = cc_canvas::schematic::State::default();
        c.sheet = d.project.root;
        let rows = project::rows(&d.project, &d, &c, filter, &closed);
        rows.into_iter().map(|r| r.label).collect()
    };
    assert!(!labels("").iter().any(|x| x.starts_with("R1")));
    assert_eq!(labels(" 1K"), ["Components (1)", "R2  1k"]);
    assert!(labels("zzz").is_empty());
}
#[test]
fn the_title_block_is_edited_and_drawn() {
    let (mut s, ctx) = (divider(), egui::Context::default());
    let id = s.session.project().root;
    s.run("schematic.set_paper", json!({"sheet": id, "paper": "A4"}))
        .unwrap();
    s.run("project.set_info", json!({"fields": {"company": "Acme"}}))
        .unwrap();
    frame(&ctx, &mut s, vec![]);
    let texts = frame(&ctx, &mut s, vec![]);
    find(&texts, "Title block");
    // Once in the dock and once on the sheet.
    assert_eq!(texts.iter().filter(|t| t.0 == "Acme").count(), 2);
}

// --- Pictures ---
type Image = ([usize; 2], Vec<egui::Color32>);
/// Paints a frame without a graphics card: triangles with a texture, blended like egui's own shader.
struct Raster {
    size: [usize; 2],
    textures: std::collections::HashMap<egui::TextureId, Image>,
}
impl Raster {
    fn update(&mut self, delta: &mut egui::TexturesDelta) {
        for (id, d) in delta
            .set
            .iter()
            .flat_map(|(id, all)| all.iter().map(move |d| (id, d)))
        {
            let egui::ImageData::Color(new) = &d.image;
            let size = new.resolution();
            match d.pos {
                None => drop(self.textures.insert(*id, (size, new.pixels().to_vec()))),
                Some([x, y]) => {
                    let (whole, old) = self.textures.get_mut(id).unwrap();
                    for (row, from) in new.pixels().chunks(size[0]).enumerate() {
                        let to = (y + row) * whole[0] + x;
                        old[to..to + size[0]].copy_from_slice(from);
                    }
                }
            }
        }
        delta.clear();
    }
    fn paint(&self, all: &[egui::ClippedPrimitive], ppp: f32) -> Vec<u8> {
        let [w, h] = self.size;
        let mut out = vec![[0_u8, 0, 0, 255]; w * h];
        for q in all {
            let egui::epaint::Primitive::Mesh(m) = &q.primitive else {
                continue;
            };
            let Some((size, texels)) = self.textures.get(&m.texture_id) else {
                continue;
            };
            let clip = (q.clip_rect * ppp).round();
            let clip = clip.intersect(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32)));
            for t in m.indices.chunks(3) {
                let v = [0, 1, 2].map(|i| m.vertices[t[i] as usize]);
                triangle(&mut out, w, clip, (*size, texels), v, ppp);
            }
        }
        out.concat()
    }
}
fn triangle(
    out: &mut [[u8; 4]],
    width: usize,
    clip: Rect,
    (size, texels): ([usize; 2], &[egui::Color32]),
    v: [egui::epaint::Vertex; 3],
    ppp: f32,
) {
    let p = v.map(|x| x.pos * ppp);
    let cross = |a: egui::Vec2, b: egui::Vec2| a.x * b.y - a.y * b.x;
    let area = cross(p[1] - p[0], p[2] - p[0]);
    let r = Rect::from_points(&p).intersect(clip);
    if area == 0.0 || !r.is_positive() {
        return;
    }
    for y in r.top().floor() as usize..r.bottom().ceil() as usize {
        for x in r.left().floor() as usize..r.right().ceil() as usize {
            let c = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let k = [0, 1, 2]
                .map(|i| cross(p[(i + 2) % 3] - p[(i + 1) % 3], c - p[(i + 1) % 3]) / area);
            // Of two triangles that share an edge, one owns the points on it.
            let own = |i: usize| {
                let d = (p[(i + 2) % 3] - p[(i + 1) % 3]) * area.signum();
                k[i] > 0.0 || (k[i] == 0.0 && (d.y < 0.0 || (d.y == 0.0 && d.x > 0.0)))
            };
            if !clip.contains(c) || !(0..3).all(own) {
                continue;
            }
            let mix = |f: &dyn Fn(usize) -> f32| (0..3).map(|i| k[i] * f(i)).sum::<f32>();
            let at = |u: f32, n: usize| ((u * n as f32) as usize).min(n - 1);
            let column = at(mix(&|i| v[i].uv.x), size[0]);
            let row = at(mix(&|i| v[i].uv.y), size[1]);
            let texel = texels[row * size[0] + column].to_array().map(f32::from);
            let src = [0, 1, 2, 3]
                .map(|n| mix(&|i| f32::from(v[i].color.to_array()[n])) * texel[n] / 255.0);
            let dst = &mut out[y * width + x];
            for n in 0..3 {
                dst[n] = (src[n] + f32::from(dst[n]) * (1.0 - src[3] / 255.0)).round() as u8;
            }
        }
    }
}
/// Symbols of an installed library with arcs, filled bodies and inverted pins.
fn library() -> AppState {
    if let Err(e) = cc_library::open_default(&Cancel::default()) {
        println!("no installed libraries: {e}");
    }
    let mut s = AppState::new(cc_engine::Session::new(Project::default()));
    s.run("project.new", json!({})).unwrap();
    let root = s.session.project().root;
    let ids = [
        "74xx:74HC00",
        "Transistor_FET:2N7002",
        "Device:L",
        "Amplifier_Operational:LM358",
        "Timer:NE555D",
        "power:+3V3",
        "power:GND",
    ];
    for (n, id) in ids.into_iter().enumerate() {
        let at = Pt::new(n as i64 % 4 * 60 * GRID, n as i64 / 4 * 50 * GRID);
        pick(&mut s, id, None);
        let Some(part) = s.schematic.ghost else {
            println!("{id}: {}", s.notice.take().unwrap_or_default());
            continue;
        };
        // The part and the symbol are one undo step, and the next click uses the project's copy.
        let depth = s.session.undo_depth();
        let rot = Angle(0);
        handle(&mut s, root, Event::Place { part, at, rot });
        assert_eq!(s.session.undo_depth(), depth + 1, "{id}: {:?}", s.notice);
        let own = s.schematic.ghost.unwrap();
        assert!(s.session.project().parts.contains_key(&own));
        set_tool(&mut s, "select");
    }
    s
}
/// Run with `--release -- --ignored --nocapture`; the whole workspace with docks, tessellation included.
#[test]
#[ignore = "timing"]
fn frame_time_with_2000_symbols() {
    let mut s = divider();
    let root = s.session.project().root;
    s.schematic.sheet = root;
    let all = json!({"items": cc_canvas::schematic::all_items(root, sheet(&s))});
    let clip = s.run("edit.copy", all).unwrap()["clip"].take();
    let paste = |n: i64| {
        let at = Pt::new((n % 20) * 24 * GRID, (n / 20 + 1) * 16 * GRID);
        (
            "edit.paste".to_string(),
            json!({"clip": clip, "at": at, "sheet": root}),
        )
    };
    let copies: Vec<_> = (0..399).map(paste).collect();
    s.batch(&copies).unwrap_or_else(|| panic!("{:?}", s.notice));
    println!("{} symbols", sheet(&s).symbols.len());
    let ctx = egui::Context::default();
    let step = |name: &str, s: &mut AppState, n: usize, f: &dyn Fn(&mut AppState)| {
        let t = std::time::Instant::now();
        for _ in 0..n {
            f(s);
            let mut out = run(&ctx, s, vec2(1920.0, 1080.0), vec![]);
            out.textures_delta.clear();
            ctx.tessellate(out.shapes, out.pixels_per_point);
        }
        println!(
            "{name}: {:.2} ms",
            t.elapsed().as_secs_f64() * 1e3 / n as f64
        );
    };
    step("first frames", &mut s, 3, &|_| {});
    let pan = |s: &mut AppState| s.schematic.view.center.0 += 3.0 / s.schematic.view.scale;
    step("pan", &mut s, 60, &pan);
    step("pan, all selected", &mut s, 60, &|s| {
        action(s, "select_all");
        pan(s);
    });
    s.schematic.selected.clear();
    let first = *sheet(&s).symbols.keys().next().unwrap();
    step("frame after an edit", &mut s, 5, &|s| {
        s.run(
            "schematic.set_fields",
            json!({"ids": [first], "fields": {"value": s.session.revision().to_string()}}),
        );
    });
}
/// A sheet with 20 dividers on A3 paper, one part not fitted, texts, an inverted pin and a child sheet.
fn dense() -> AppState {
    let mut s = divider();
    let root = s.session.project().root;
    s.schematic.sheet = root;
    let all = json!({"items": cc_canvas::schematic::all_items(root, sheet(&s))});
    let clip = s.run("edit.copy", all).unwrap()["clip"].take();
    action(&mut s, "select_all");
    action(&mut s, "delete");
    for n in 0..20 {
        let at = Pt::new((n % 5 * 24 - 74) * GRID, (n / 5 * 16 - 50) * GRID);
        s.run("edit.paste", json!({"clip": clip, "at": at, "sheet": root}))
            .unwrap();
    }
    let ids: Vec<_> = sheet(&s).symbols.keys().copied().collect();
    s.run(
        "schematic.set_fields",
        json!({"ids": [ids[2], ids[8]], "fields": {"dnp": "yes"}}),
    );
    s.run("schematic.set_paper", json!({"sheet": root, "paper": "A3"}));
    let info = json!({"title": "Twenty dividers", "company": "Example", "author": "A. Person", "revision": "B", "date": "2026-12-31"});
    s.run("project.set_info", json!({"fields": info}));
    let text = json!({"Text": {"at": Pt::new(-60 * GRID, 25 * GRID), "text": "Reference dividers", "height": 3_000_000, "rot": 0}});
    s.run("schematic.shape", json!({"sheet": root, "kind": text}));
    let size = Pt::new(20 * GRID, 12 * GRID);
    s.run("schematic.sheet_add", json!({"name": "Supply", "at": Pt::new(-30 * GRID, 24 * GRID), "size": size, "parent": root}));
    let q = json!({"part": "OPAMP", "at": Pt::new(10 * GRID, 30 * GRID), "sheet": root});
    s.run("schematic.place", q);
    s
}
/// `CC_SHOTS=folder cargo test --release -p cc-app --lib schematic::tests::pictures -- --ignored`
#[test]
#[ignore = "writes pictures to look at"]
fn pictures() {
    let Some(dir) = std::env::var_os("CC_SHOTS").map(std::path::PathBuf::from) else {
        println!("CC_SHOTS names the folder for the pictures; without it nothing is drawn");
        return;
    };
    let empty = || {
        let mut x = cc_engine::Session::new(Project::default());
        x.execute("project.new", &json!({})).unwrap();
        AppState::new(x)
    };
    type Make<'a> = (&'a str, &'a dyn Fn() -> AppState, &'a dyn Fn(&mut AppState));
    let scenes: [Make; 11] = [
        ("parts", &divider, &|s| {
            action(s, "tool.part");
        }),
        ("library", &library, &|_| {}),
        ("sample", &divider, &|_| {}),
        ("symbol", &divider, &|s| select(s, &[2])),
        ("several", &divider, &|s| {
            action(s, "select_all");
        }),
        ("wire", &divider, &|s| {
            action(s, "tool.wire");
            s.schematic.draft = vec![Pt::new(-6 * GRID, 0)];
        }),
        ("net", &divider, &|s| {
            s.schematic.selected = vec![Item::Wire(s.schematic.sheet, WireId(3))];
        }),
        ("erc", &dense, &|s| {
            action(s, "erc.run");
        }),
        ("annotate", &divider, &|s| {
            action(s, "tool.annotate");
        }),
        ("dense", &dense, &|_| {}),
        ("empty", &empty, &|_| {}),
    ];
    for (name, make, set) in scenes {
        for (dark, theme) in [(true, "dark"), (false, "light")] {
            for (w, h, ppp) in [(1280, 720, 1.0), (1920, 1080, 1.0), (1280, 720, 2.0_f32)] {
                if ppp > 1.0 && name != "sample" {
                    continue;
                }
                let (mut s, ctx) = (make(), egui::Context::default());
                let tokens = if dark {
                    Tokens::dark()
                } else {
                    Tokens::light()
                };
                tokens.apply(&ctx);
                cc_look::fonts::install(&ctx);
                ctx.set_pixels_per_point(ppp);
                let size = vec2(w as f32, h as f32);
                let pixels = [w * ppp as usize, h * ppp as usize];
                let mut raster = Raster {
                    size: pixels,
                    textures: Default::default(),
                };
                let mut last = None;
                for n in 0..6 {
                    if n == 2 {
                        set(&mut s);
                    }
                    let events = vec![Input::PointerMoved(pos2(size.x * 0.5, size.y * 0.6))];
                    let mut out = run(&ctx, &mut s, size, events);
                    raster.update(&mut out.textures_delta);
                    last = Some(ctx.tessellate(out.shapes, out.pixels_per_point));
                }
                let png = eframe::icon_data::IconDataExt::to_png_bytes(&egui::IconData {
                    rgba: raster.paint(&last.unwrap(), ppp),
                    width: pixels[0] as u32,
                    height: pixels[1] as u32,
                });
                let file = format!("{name}-{theme}-{w}x{h}@{ppp}.png");
                std::fs::write(dir.join(file), png.unwrap()).unwrap();
            }
        }
    }
}
