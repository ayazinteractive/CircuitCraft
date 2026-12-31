//! A hand on the mouse and keyboard: runs the workspace frame by frame with a moving clock.
//! With `PCB_PICTURES=<folder>` every `shot` writes a picture.
use super::pictures::{Textures, load, paint};
use super::*;
use eframe::icon_data::IconDataExt as _;
use egui::{Event, PointerButton, Pos2, pos2};

pub type Draw = fn(&mut egui::Ui, &mut AppState);
pub struct Hand {
    pub ctx: egui::Context,
    pub s: AppState,
    pub tab: usize,
    /// The last notice, as the toast shows it.
    pub said: String,
    tabs: fn(&AppState) -> Vec<Tab>,
    act: fn(&mut AppState, &str) -> bool,
    draw: Draw,
    main: &'static str,
    size: egui::Vec2,
    time: f64,
    pos: Pos2,
    mods: Modifiers,
    tex: Textures,
    shapes: Vec<egui::epaint::ClippedShape>,
    pub texts: Vec<(String, Rect)>,
}
impl Hand {
    pub fn pcb(s: AppState) -> Self {
        local(|l| *l = Local::default());
        Self::new(s, tabs, action, show, "route.auto")
    }
    pub fn new(
        s: AppState,
        tabs: fn(&AppState) -> Vec<Tab>,
        act: fn(&mut AppState, &str) -> bool,
        draw: Draw,
        main: &'static str,
    ) -> Self {
        let ctx = egui::Context::default();
        cc_look::fonts::install(&ctx);
        Tokens::dark().apply(&ctx);
        let mut h = Hand {
            ctx,
            s,
            tab: 0,
            said: String::new(),
            tabs,
            act,
            draw,
            main,
            size: egui::vec2(1280.0, 720.0),
            time: 0.0,
            pos: pos2(640.0, 400.0),
            mods: Modifiers::NONE,
            tex: Textures::new(),
            shapes: Vec::new(),
            texts: Vec::new(),
        };
        h.wait(3);
        h
    }
    /// One frame, a sixtieth of a second later.
    pub fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            events,
            focused: true,
            ..Default::default()
        };
        let Hand {
            s, tab, act, draw, ..
        } = self;
        let list = (self.tabs)(s);
        let main = self.main;
        let mut out = self.ctx.run_ui(input, |ui| {
            for id in ["edit.undo", "edit.redo"] {
                if !ui.ctx().text_edit_focused() && s.prefs.take(ui.ctx(), id) {
                    s.run(id, json!({}));
                }
            }
            s.poll_work();
            egui::Panel::top("bars")
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let key = |id: &str| s.prefs.key_text(id);
                    let hit = shell::toolbar(ui, &list, tab, Some(main), &key);
                    if let Some(id) = hit
                        && !act(s, &id)
                    {
                        s.run(&id, json!({}));
                    }
                });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| draw(ui, s));
        });
        load(&mut self.tex, &out.textures_delta);
        out.textures_delta.clear();
        self.shapes = out.shapes;
        self.texts.clear();
        for c in &self.shapes {
            walk(&c.shape, c.clip_rect, &mut self.texts);
        }
        if let Some(n) = self.s.notice.take() {
            self.said = n;
        }
    }
    pub fn wait(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(vec![]);
        }
    }
    /// Until the check of the present board is over.
    pub fn settle(&mut self) {
        for _ in 0..4000 {
            self.frame(vec![]);
            if self.s.work.is_none() && local(|l| l.check.is_current(self.s.session.project())) {
                return self.wait(2);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("the check did not finish");
    }
    /// The screen position of a point on the board.
    pub fn on(&self, q: Pt) -> Pos2 {
        let r = local(|l| l.canvas).expect("a canvas");
        self.s.board.view.to_screen(r, q)
    }
    /// Moves in small steps, as a hand does.
    pub fn go(&mut self, to: Pos2) {
        let from = self.pos;
        let n = (from.distance(to) / 40.0).ceil().max(1.0);
        for i in 1..=n as usize {
            self.pos = from + (to - from) * (i as f32 / n);
            self.frame(vec![Event::PointerMoved(self.pos)]);
        }
    }
    pub fn button(&mut self, button: PointerButton, pressed: bool) {
        let (pos, modifiers) = (self.pos, self.mods);
        self.frame(vec![Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        }]);
    }
    pub fn down(&mut self) {
        self.button(PointerButton::Primary, true);
    }
    pub fn up(&mut self) {
        self.button(PointerButton::Primary, false);
        self.wait(1);
    }
    /// Presses at the first place and lets go at the second.
    pub fn down_and_up(&mut self, from: Pos2, to: Pos2) {
        self.go(from);
        self.down();
        self.go(to);
        self.up();
    }
    pub fn click_at(&mut self, to: Pos2) {
        self.go(to);
        self.down();
        self.up();
    }
    /// A click on the board. Clicks follow each other as fast as a trained hand makes them.
    pub fn click(&mut self, x: f64, y: f64) {
        self.click_at(self.on(Pt::mm(x, y)));
    }
    pub fn double(&mut self, x: f64, y: f64) {
        self.wait(30);
        self.click(x, y);
        self.wait(3);
        self.down();
        self.up();
    }
    pub fn right(&mut self, x: f64, y: f64) {
        self.go(self.on(Pt::mm(x, y)));
        self.button(PointerButton::Secondary, true);
        self.button(PointerButton::Secondary, false);
        self.wait(20);
    }
    pub fn grab(&mut self, x: f64, y: f64) {
        self.go(self.on(Pt::mm(x, y)));
        self.down();
    }
    pub fn to(&mut self, x: f64, y: f64) {
        self.go(self.on(Pt::mm(x, y)));
    }
    pub fn drag(&mut self, a: (f64, f64), b: (f64, f64)) {
        self.down_and_up(self.on(Pt::mm(a.0, a.1)), self.on(Pt::mm(b.0, b.1)));
    }
    pub fn hold(&mut self, m: Modifiers) {
        self.mods = m;
        self.frame(vec![Event::ModifiersChanged(m)]);
    }
    pub fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            let modifiers = self.mods;
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }
    pub fn chord(&mut self, m: Modifiers, key: Key) {
        self.hold(m);
        self.key(key);
        self.hold(Modifiers::NONE);
    }
    /// Replaces the text of the focused field.
    pub fn type_in(&mut self, text: &str) {
        self.chord(Modifiers::COMMAND, Key::A);
        self.frame(vec![Event::Text(text.into())]);
    }
    pub fn wheel(&mut self, y: f32) {
        self.scroll(egui::vec2(0.0, y), egui::MouseWheelSource::Unknown);
    }
    pub fn scroll(&mut self, delta: egui::Vec2, source: egui::MouseWheelSource) {
        let modifiers = self.mods;
        self.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source,
            modifiers,
        }]);
        self.wait(20);
    }
    pub fn sees(&self, what: &str) -> bool {
        self.texts.iter().any(|t| t.0.contains(what))
    }
    pub fn find(&self, what: &str) -> Rect {
        let hit = self.texts.iter().rev().find(|t| t.0 == what);
        hit.unwrap_or_else(|| panic!("{what} is not on the screen: {}", self.all()))
            .1
    }
    pub fn all(&self) -> String {
        let v: Vec<_> = self.texts.iter().map(|t| t.0.as_str()).collect();
        v.join(" | ")
    }
    pub fn press(&mut self, what: &str) {
        self.wait(2);
        let at = self.find(what).center();
        self.click_at(at);
        self.wait(2);
    }
    /// The field to the right of a label, with a new value.
    pub fn fill(&mut self, label: &str, text: &str) {
        let r = self.find(label);
        let dock = self.size.x - 60.0;
        self.click_at(pos2(dock.max(r.right() + 20.0), r.center().y));
        self.type_in(text);
        self.key(Key::Enter);
        self.wait(2);
    }
    pub fn act(&mut self, id: &str) {
        if !(self.act)(&mut self.s, id) {
            self.s.run(id, json!({}));
        }
        self.wait(2);
    }
    pub fn board(&self) -> &Board {
        self.s.session.project().board.as_ref().unwrap()
    }
    pub fn part(&self, name: &str) -> &Placed {
        &self.board().footprints[&part(&self.s, name)]
    }
    pub fn at(&self, name: &str) -> (f64, f64) {
        let q = self.part(name).at;
        (q.x.to_mm(), q.y.to_mm())
    }
    /// The middle of a pad.
    pub fn pad(&self, name: &str, number: &str) -> (f64, f64) {
        let f = self.part(name);
        let q = f.footprint.pads.iter().find(|q| q.number == number);
        let q = cc_geom::place(q.expect("a pad").at, f.at, f.rot, f.back);
        (q.x.to_mm(), q.y.to_mm())
    }
    /// Writes what is on the screen, with a cross at the pointer.
    pub fn shot(&mut self, name: &str) {
        self.view(name, None, 1.0);
    }
    /// A part of the screen, enlarged.
    pub fn close(&mut self, name: &str, around: (f64, f64), k: f32) {
        self.view(name, Some(self.on(Pt::mm(around.0, around.1))), k);
    }
    fn view(&mut self, name: &str, around: Option<Pos2>, k: f32) {
        let Some(dir) = std::env::var_os("PCB_PICTURES") else {
            return;
        };
        let mut prims = self.ctx.tessellate(self.shapes.clone(), 1.0);
        let (w, h) = (self.size.x as usize, self.size.y as usize);
        if let Some(c) = around {
            let by = self.size.to_pos2() / (2.0 * k) - c;
            for p in &mut prims {
                p.clip_rect = p.clip_rect.translate(by);
                if let egui::epaint::Primitive::Mesh(m) = &mut p.primitive {
                    m.vertices.iter_mut().for_each(|v| v.pos += by);
                }
            }
        }
        let mut rgba = paint(&prims, &self.tex, w, h, k);
        if around.is_none() {
            let (x, y) = (self.pos.x as usize, self.pos.y as usize);
            for d in 0..13 {
                for (x, y) in [(x + d, y + d), (x, y + d)] {
                    if x < w && y < h {
                        rgba[(y * w + x) * 4..][..4].copy_from_slice(&[255, 0, 255, 255]);
                    }
                }
            }
        }
        let image = egui::IconData {
            rgba,
            width: w as u32,
            height: h as u32,
        };
        let file = std::path::Path::new(&dir).join(format!("{name}.png"));
        std::fs::write(file, image.to_png_bytes().unwrap()).unwrap();
    }
}
fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Vec(list) => list.iter().for_each(|s| walk(s, clip, out)),
        egui::Shape::Text(t) => {
            let ink = t.galley.rect.translate(t.pos.to_vec2());
            if clip.intersects(ink) {
                out.push((t.galley.text().to_owned(), ink));
            }
        }
        _ => {}
    }
}
