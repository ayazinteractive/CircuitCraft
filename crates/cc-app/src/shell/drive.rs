//! A user without hands: runs the whole application with the events a window would send, frame by frame.
//! With `CC_SESSION=<folder>` every `shot` writes a picture there.
use super::render::{Camera, Film};
use super::*;
use egui::{
    Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect, Shape,
    TouchPhase, Vec2, ViewportCommand,
};

/// Seconds between two frames.
const TICK: f64 = 1.0 / 60.0;
type Text = (String, Rect, Rect);

pub struct User {
    pub app: App,
    pub ctx: egui::Context,
    pub at: Pos2,
    /// Every text of the last frame: the text, its box and the clip box.
    pub texts: Vec<Text>,
    /// The system clipboard.
    pub clipboard: String,
    pub size: Vec2,
    /// Key presses of the last frame that nothing listened to.
    pub ignored: Vec<Key>,
    /// What a screen reader gets, after `enable_accesskit`.
    pub tree: Option<egui::accesskit::TreeUpdate>,
    time: f64,
    held: Modifiers,
    camera: Option<(Camera, Film, PathBuf, usize)>,
}
impl User {
    pub fn new(project: cc_model::Project) -> Self {
        let mut app = App::new(
            AppState::new(cc_engine::Session::new(project)),
            Store::open(None).0,
        );
        app.s.chat.agents = Some(Vec::new());
        let ctx = egui::Context::default();
        cc_look::fonts::install(&ctx);
        motion(&ctx, 0.12);
        theme(false).apply(&ctx);
        let camera = std::env::var_os("CC_SESSION").and_then(|dir| {
            let test = std::thread::current().name().unwrap_or("x").to_owned();
            let name = test.rsplit(':').next().unwrap_or("x");
            let dir = PathBuf::from(dir).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let camera = Camera::new()?;
            let film = Film::new(&camera);
            Some((camera, film, dir, 0))
        });
        let mut user = User {
            app,
            ctx,
            at: Pos2::new(640.0, 400.0),
            texts: Vec::new(),
            clipboard: String::new(),
            size: Vec2::new(1280.0, 720.0),
            ignored: Vec::new(),
            tree: None,
            time: 0.0,
            held: Modifiers::NONE,
            camera,
        };
        user.wait(0.2);
        user
    }
    /// One frame.
    pub fn frame(&mut self, events: Vec<Event>) {
        fn walk(shape: &Shape, clip: Rect, out: &mut Vec<Text>) {
            match shape {
                Shape::Vec(list) => list.iter().for_each(|s| walk(s, clip, out)),
                Shape::Text(t) => {
                    let ink = t.galley.rect.translate(t.pos.to_vec2());
                    out.push((t.galley.text().to_owned(), ink, clip));
                }
                _ => {}
            }
        }
        self.time += TICK;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let view = input.viewports.entry(input.viewport_id).or_default();
        view.native_pixels_per_point = Some(1.5);
        let app = &mut self.app;
        let ignored = &mut self.ignored;
        let mut out = self.ctx.run_ui(input, |ui| {
            app.draw(ui);
            let pressed = |e: &Event| match e {
                Event::Key {
                    key, pressed: true, ..
                } => Some(*key),
                _ => None,
            };
            *ignored = ui.input(|i| i.events.iter().filter_map(pressed).collect());
        });
        self.tree = out.platform_output.accesskit_update.take();
        self.texts.clear();
        for s in &out.shapes {
            walk(&s.shape, s.clip_rect, &mut self.texts);
        }
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = c {
                self.clipboard.clone_from(text);
            }
        }
        let asked = |v: &egui::ViewportOutput| v.commands.contains(&ViewportCommand::RequestPaste);
        let paste = out.viewport_output.values().any(asked);
        match &mut self.camera {
            Some((camera, film, ..)) => film.expose(camera, out),
            None => out.textures_delta.clear(),
        }
        if paste {
            self.frame(vec![Event::Paste(self.clipboard.clone())]);
        }
    }
    pub fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds / TICK).ceil() as usize {
            self.frame(vec![]);
        }
    }
    /// Writes a picture of the last frame.
    pub fn shot(&mut self, name: &str) {
        if let Some((camera, film, dir, n)) = &mut self.camera {
            *n += 1;
            let file = dir.join(format!("{n:02}-{name}.png"));
            film.write(camera, &self.ctx, self.size, 1.5, &file);
        }
    }
    /// Moves the pointer there in a few steps, as a hand does.
    pub fn go(&mut self, to: Pos2) {
        let from = self.at;
        for i in 1..=6 {
            self.at = from + (to - from) * (i as f32 / 6.0);
            self.frame(vec![Event::PointerMoved(self.at)]);
        }
        self.frame(vec![]);
    }
    pub fn button(&mut self, button: PointerButton, pressed: bool) {
        self.frame(vec![Event::PointerButton {
            pos: self.at,
            button,
            pressed,
            modifiers: self.held,
        }]);
    }
    fn click_at(&mut self, to: Pos2, button: PointerButton) {
        self.go(to);
        self.button(button, true);
        self.frame(vec![]);
        self.button(button, false);
        self.wait(0.05);
    }
    pub fn click(&mut self, to: Pos2) {
        // Two clicks of a person are not one double click.
        self.wait(0.4);
        self.click_at(to, PointerButton::Primary);
    }
    pub fn double_click(&mut self, to: Pos2) {
        self.click(to);
        self.click_at(to, PointerButton::Primary);
    }
    pub fn right_click(&mut self, to: Pos2) {
        self.wait(0.4);
        self.click_at(to, PointerButton::Secondary);
        self.wait(0.1);
    }
    pub fn drag_with(&mut self, from: Pos2, to: Pos2, button: PointerButton) {
        self.go(from);
        self.button(button, true);
        self.go(to);
        self.button(button, false);
        self.wait(0.05);
    }
    pub fn drag(&mut self, from: Pos2, to: Pos2) {
        self.wait(0.4);
        self.drag_with(from, to, PointerButton::Primary);
    }
    pub fn hold(&mut self, m: Modifiers) {
        self.held = m;
        self.frame(vec![Event::ModifiersChanged(m)]);
    }
    /// A key with the modifiers; the window system turns copy, cut and paste into their own events.
    pub fn key(&mut self, modifiers: Modifiers, key: Key) {
        let special = match key {
            Key::C if modifiers == Modifiers::COMMAND => Some(Event::Copy),
            Key::X if modifiers == Modifiers::COMMAND => Some(Event::Cut),
            Key::V if modifiers == Modifiers::COMMAND => Some(Event::Paste(self.clipboard.clone())),
            _ => None,
        };
        let press = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let mut events = vec![Event::ModifiersChanged(modifiers)];
        let letter = key.name().len() == 1 && !modifiers.command && !modifiers.ctrl;
        match special {
            Some(e) => events.push(e),
            None => {
                events.push(press(true));
                if letter {
                    events.push(Event::Text(key.name().to_lowercase()));
                }
            }
        }
        self.frame(events);
        self.frame(vec![press(false), Event::ModifiersChanged(self.held)]);
        self.wait(0.05);
    }
    pub fn press(&mut self, key: Key) {
        self.key(Modifiers::NONE, key);
    }
    pub fn cmd(&mut self, key: Key) {
        self.key(Modifiers::COMMAND, key);
    }
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            // A letter or digit is a key as well, so a shortcut that listens to it is noticed.
            let mut events = Vec::new();
            if let Some(key) = Key::from_name(&c.to_uppercase().to_string()) {
                events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            events.push(Event::Text(c.into()));
            self.frame(events);
        }
        self.wait(0.05);
    }
    /// One notch of a wheel is one line; a trackpad sends points.
    pub fn scroll(&mut self, delta: Vec2, wheel: bool) {
        let (unit, source) = if wheel {
            (MouseWheelUnit::Line, MouseWheelSource::Wheel)
        } else {
            (MouseWheelUnit::Point, MouseWheelSource::Trackpad)
        };
        let modifiers = self.held;
        let turn = |phase, delta| Event::MouseWheel {
            unit,
            delta,
            phase,
            source,
            modifiers,
        };
        if wheel {
            self.frame(vec![turn(TouchPhase::Move, delta)]);
        } else {
            self.frame(vec![turn(TouchPhase::Start, Vec2::ZERO)]);
            for _ in 0..5 {
                self.frame(vec![turn(TouchPhase::Move, delta / 5.0)]);
            }
            self.frame(vec![turn(TouchPhase::End, Vec2::ZERO)]);
        }
        self.wait(0.3);
    }
    pub fn pinch(&mut self, factor: f32) {
        self.frame(vec![Event::Zoom(factor)]);
        self.wait(0.1);
    }
    /// The last text on screen that reads exactly so.
    pub fn find(&self, text: &str) -> Option<Pos2> {
        let seen = |t: &&Text| t.0 == text && t.2.contains(t.1.center());
        self.texts.iter().rev().find(seen).map(|t| t.1.center())
    }
    pub fn see(&self, text: &str) -> Pos2 {
        self.find(text).unwrap_or_else(|| {
            let all: Vec<_> = self.texts.iter().map(|t| &t.0).collect();
            panic!("{text:?} is not on screen: {all:?}")
        })
    }
    pub fn click_text(&mut self, text: &str) {
        let at = self.see(text);
        self.click(at);
    }
    /// The middle of the control in the row with this label.
    pub fn field(&self, label: &str) -> Pos2 {
        self.see(label) + egui::vec2(110.0, 0.0)
    }
    /// The canvas of the schematic, as the last frame drew it.
    pub fn canvas(&self) -> Rect {
        let id = self.app.s.schematic.widget.unwrap();
        self.ctx.read_response(id).unwrap().rect
    }
    /// Where a point of the sheet is on screen, in grid steps.
    pub fn on(&self, x: i64, y: i64) -> Pos2 {
        let g = cc_canvas::schematic::GRID;
        self.pt(cc_model::Pt::new(x * g, y * g))
    }
    pub fn pt(&self, at: cc_model::Pt) -> Pos2 {
        self.app.s.schematic.view.to_screen(self.canvas(), at)
    }
    pub fn sheet(&self) -> &cc_model::Sheet {
        &self.app.s.session.project().sheets[&self.app.s.schematic.sheet]
    }
    pub fn symbol(&self, designator: &str) -> &cc_model::Symbol {
        let mut all = self.sheet().symbols.values();
        all.find(|y| y.designator == designator)
            .unwrap_or_else(|| panic!("no {designator}"))
    }
    /// Where a pin is on screen.
    pub fn pin(&self, designator: &str, number: &str) -> Pos2 {
        let p = self.app.s.session.project();
        let own = self.sheet().symbols.values();
        let mut own = own.filter(|y| y.designator == designator);
        let at = own.find_map(|y| {
            let part = p.shown_part(y)?;
            let pin = part.pins.iter().find(|n| n.number == number)?;
            Some(cc_geom::place(pin.at, y.at, y.rot, y.mirror))
        });
        self.pt(at.unwrap_or_else(|| panic!("no {designator}.{number}")))
    }
    /// The library that a part of the project is from.
    pub fn symbol_library(&self, part: &str) -> String {
        let mut all = self.app.s.session.project().parts.values();
        let part = all.find(|p| p.name == part).unwrap();
        part.fields.get("library").cloned().unwrap_or_default()
    }
    /// The notice on screen.
    pub fn notice(&self) -> &str {
        self.app.toast.as_ref().map_or("", |t| &t.text)
    }
}
