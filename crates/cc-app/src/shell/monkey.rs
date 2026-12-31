//! Random hands: keys, clicks, drags, wheels and commands from a fixed seed, with the state checked after every step.
//! `CC_MONKEY=<seed>,<steps>` runs another session and prints every step.
use super::drive::User;
use super::*;
use cc_model::{io, samples};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use serde_json::Value;
use std::process::Stdio;
use std::sync::Arc;

const NAME: &str = "shell::monkey::random_hands_break_nothing";
const TEXTS: [&str; 9] = [
    "10k",
    "VCC",
    "",
    "-5",
    "1e99",
    "Ünïcödé 電源 🙂",
    "a/b\\c:..",
    "R1",
    "looooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooong",
];
const SIZES: [Vec2; 4] = [
    vec2(900.0, 600.0),
    vec2(1280.0, 720.0),
    vec2(1920.0, 1080.0),
    vec2(2560.0, 1440.0),
];
/// Xorshift; the same seed gives the same session.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }
    fn of<T: Clone>(&mut self, all: &[T]) -> T {
        all[self.roll(all.len())].clone()
    }
    fn point(&mut self, r: Rect) -> Pos2 {
        let mut along = |a: f32, b: f32| a + (b - a) * self.roll(1000) as f32 / 1000.0;
        pos2(along(r.left(), r.right()), along(r.top(), r.bottom()))
    }
}
/// The keys of every map of that name in the project.
fn keys(v: &Value, name: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                if let (true, Value::Object(ids)) = (k == name, v) {
                    out.extend(ids.keys().cloned());
                }
                keys(v, name, out);
            }
        }
        Value::Array(list) => list.iter().for_each(|v| keys(v, name, out)),
        _ => {}
    }
}
/// A name that may exist in the project, for a parameter called `key` of the command `id`.
fn name(d: &mut Dice, p: &Value, id: &str, key: &str) -> String {
    let any = ["symbols", "footprints", "shapes", "tracks", "zones"];
    let map = match key {
        "sheet" | "parent" => "sheets",
        "Symbol" | "symbols" | "ids" => "symbols",
        "Wire" | "wire" => "wires",
        "Shape" => "shapes",
        "Footprint" => "footprints",
        "Track" => "tracks",
        "Via" => "vias",
        "Zone" => "zones",
        "Drawing" => "drawings",
        "Sheet" => "sheets",
        "part" => return d.of(&["R", "C", "L", "D", "NE555", "nothing"]).into(),
        "net" | "nets" | "a" | "b" | "Net" => return d.of(&["GND", "VIN", "OUT", "n1"]).into(),
        "pins" | "from" | "to" => return d.of(&["R1.1", "R2.2", "R1.2", "V1.1", "U1.3"]).into(),
        "key" => return d.of(&["value", "footprint", "designator", "note"]).into(),
        "id" if id.starts_with("schematic") => "symbols",
        "id" if id.starts_with("board") => "footprints",
        "id" if id.starts_with("class") => "classes",
        "id" if id.starts_with("rule") => "rules",
        "id" if id.starts_with("variant") => "variants",
        "id" => d.of(&any),
        _ => return d.of(&TEXTS).into(),
    };
    let mut all = Vec::new();
    keys(p, map, &mut all);
    if all.is_empty() {
        return "0".into();
    }
    d.of(&all)
}
/// Parameters that fit the schema of a command, with names from the project.
fn invent(d: &mut Dice, p: &Value, id: &str, key: &str, schema: &Value) -> Value {
    if let Some(all) = schema["oneOf"].as_array() {
        let one = d.of(all);
        return invent(d, p, id, key, &one);
    }
    if let Some(all) = schema["enum"].as_array() {
        return d.of(all);
    }
    if !schema["const"].is_null() {
        return schema["const"].clone();
    }
    let kind = schema["type"].as_str().or(schema["type"][0].as_str());
    match kind.unwrap_or("string") {
        "object" => {
            let empty = serde_json::Map::new();
            let all = schema["properties"].as_object().unwrap_or(&empty);
            let need = schema["required"].as_array().cloned().unwrap_or_default();
            let one = (schema["maxProperties"] == 1).then(|| d.roll(all.len()));
            let mut out = serde_json::Map::new();
            for (i, (k, s)) in all.iter().enumerate() {
                let wanted = match one {
                    Some(n) => n == i,
                    None => need.iter().any(|n| n == k) || d.roll(3) == 0,
                };
                if wanted {
                    out.insert(k.clone(), invent(d, p, id, k, s));
                }
            }
            let more = &schema["additionalProperties"];
            if more.is_object() {
                out.insert(name(d, p, id, "key"), invent(d, p, id, "text", more));
            }
            Value::Object(out)
        }
        "array" => {
            let least = schema["minItems"].as_u64().unwrap_or(0) as usize;
            let most = schema["maxItems"].as_u64().unwrap_or(4) as usize;
            let n = least + d.roll(most.saturating_sub(least) + 1);
            let pair = schema["items"]["type"] == "string" && (least, most) == (2, 2);
            let each = |i| if pair && i == 0 { "Sheet" } else { key };
            let list = (0..n).map(|i| invent(d, p, id, each(i), &schema["items"]));
            list.collect()
        }
        "integer" => match key {
            "x" | "y" => json!((d.roll(60) as i64 - 30) * 1_270_000),
            "layer" | "layers" | "id" => json!(d.of(&[0, 1, 2, 31, 40])),
            "unit" => json!(d.roll(4)),
            "rot" => json!(d.roll(5) * 90_000),
            "clearance" | "width" | "drill" | "size" => json!(d.of(&[0, 1, 250_000, 800_000])),
            _ => json!(d.of(&[0, 1, 100_000, 5_000_000, 50_000_000, i64::MAX])),
        },
        "number" => json!(d.of(&[0.0, 1e-6, 1e-3, 1e3, -1.0])),
        "boolean" => json!(d.roll(2) == 0),
        _ => json!(name(d, p, id, key)),
    }
}
fn tap(u: &mut User, at: Pos2, button: PointerButton) {
    u.at = at;
    u.frame(vec![Event::PointerMoved(at)]);
    u.button(button, true);
    u.button(button, false);
}
fn step(u: &mut User, d: &mut Dice) -> String {
    let screen = Rect::from_min_size(Pos2::ZERO, u.size);
    let middle = screen.shrink2(u.size * 0.25);
    match d.roll(24) {
        0..=4 => {
            let seen = u.texts.iter().filter(|t| t.2.contains(t.1.center()));
            let seen: Vec<_> = seen.map(|t| (t.0.clone(), t.1.center())).collect();
            if seen.is_empty() {
                return "nothing to click".into();
            }
            let (text, at) = d.of(&seen);
            tap(u, at, PointerButton::Primary);
            format!("click {text:?}")
        }
        5..=7 => {
            let area = d.of(&[screen, middle, middle]);
            let at = d.point(area);
            let button = d.of(&[
                PointerButton::Primary,
                PointerButton::Primary,
                PointerButton::Secondary,
            ]);
            tap(u, at, button);
            format!("{button:?} at {at:?}")
        }
        8..=9 => {
            let (from, to) = (d.point(middle), d.point(middle));
            let button = d.of(&[
                PointerButton::Primary,
                PointerButton::Primary,
                PointerButton::Middle,
            ]);
            u.at = from;
            u.frame(vec![Event::PointerMoved(from)]);
            u.button(button, true);
            for f in [0.1, 0.6, 1.0] {
                u.at = from + (to - from) * f;
                u.frame(vec![Event::PointerMoved(u.at)]);
            }
            u.button(button, false);
            format!("drag {button:?} {from:?} {to:?}")
        }
        10..=13 => {
            let m = d.of(&[
                Modifiers::NONE,
                Modifiers::NONE,
                Modifiers::NONE,
                Modifiers::SHIFT,
                Modifiers::COMMAND,
                Modifiers::COMMAND | Modifiers::SHIFT,
            ]);
            let key = d.of(Key::ALL);
            u.key(m, key);
            format!("key {m:?} {key:?}")
        }
        14 => {
            let text = d.of(&TEXTS);
            u.frame(vec![Event::Text(text.into())]);
            let key = d.of(&[Key::Enter, Key::Tab, Key::A]);
            u.press(key);
            format!("type {text:?} {key:?}")
        }
        15 => {
            u.frame(vec![Event::Zoom(d.of(&[0.2, 0.9, 1.1, 5.0]))]);
            u.scroll(
                d.of(&[vec2(0.0, 3.0), vec2(0.0, -9.0), vec2(40.0, 2.0)]),
                true,
            );
            "wheel".into()
        }
        16..=17 => {
            let tabs = u.app.tabs(u.app.workspace);
            let buttons = tabs.iter().flat_map(|t| &t.sections);
            let ids: Vec<_> = buttons
                .flat_map(|s| s.buttons.iter().map(|b| b.id.to_string()))
                .collect();
            let id = d.of(&ids);
            if u.app.window.is_none() {
                u.app.action(&id);
            }
            u.frame(vec![]);
            format!("button {id}")
        }
        18 => {
            let all: Vec<_> = prefs::ids().map(|i| i.0).collect();
            let id = d.of(&all);
            if u.app.window.is_none() {
                u.app.command(id);
            }
            u.frame(vec![]);
            format!("command {id}")
        }
        19..=22 => {
            // What an assistant sends: any edit, with parameters that fit.
            let list = cc_engine::commands().iter();
            let list = list.filter(|c| !c.input.contains("\"path\":{\"type\":\"string\""));
            let edits = [cc_engine::Effect::Edit, cc_engine::Effect::Destructive];
            let list = list.filter(|c| edits.contains(&c.effect) && !c.id.starts_with("project."));
            let list: Vec<_> = list.map(|c| (c.id, c.input)).collect();
            let (id, input) = d.of(&list);
            let schema = serde_json::from_str(input).unwrap();
            let p = serde_json::to_value(&**u.app.s.session.project()).unwrap();
            let q = invent(d, &p, id, "", &schema);
            let r = u.app.s.session.execute(id, &q);
            u.frame(vec![]);
            format!("{id} {q} -> {:?}", r.map(|_| ()).map_err(|e| e.message))
        }
        _ => {
            if d.roll(3) == 0 {
                u.size = d.of(&SIZES);
            } else if u.app.window.is_none() {
                u.app.workspace = d.roll(WORKSPACES.len());
                u.app.tab = 0;
            }
            u.frame(vec![]);
            format!("{} {:?}", WORKSPACES[u.app.workspace], u.size)
        }
    }
}
/// Undo to the start and redo to the end, on a copy.
fn history(u: &User, origin: &Arc<cc_model::Project>) {
    let mut copy = u.app.s.session.clone();
    let end = copy.project().clone();
    let mut redone = 0;
    while copy.can_undo() {
        copy.execute("edit.undo", &json!({})).unwrap();
        redone += 1;
    }
    assert!(copy.project() == origin, "undo does not lead to the start");
    for _ in 0..redone {
        copy.execute("edit.redo", &json!({})).unwrap();
    }
    assert!(*copy.project() == end, "redo does not lead to the end");
}
fn play(seed: u64, steps: usize, home: &std::path::Path, loud: bool) {
    let mut u = User::new(samples::divider());
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut origin = u.app.s.session.project().clone();
    let (mut seen, mut slowest) = (0, (0.0, String::new()));
    for n in 0..steps {
        let begin = std::time::Instant::now();
        let what = step(&mut u, &mut d);
        let took = begin.elapsed().as_secs_f64();
        if loud {
            eprintln!("{n} [{}] {what}: {took:.3}", WORKSPACES[u.app.workspace]);
        }
        if took > slowest.0 {
            slowest = (took, format!("{n} {what}"));
        }
        let s = &u.app.s;
        if !s.session.can_undo() && !s.session.can_redo() {
            origin = s.session.project().clone();
        }
        let p = s.session.project();
        io::check_tree(p).unwrap();
        for v in [s.schematic.view, s.board.view] {
            let fine = v.center.0.is_finite() && v.center.1.is_finite();
            assert!(fine && v.scale.is_finite() && v.scale > 0.0, "{v:?}");
        }
        for (text, ink, _) in &u.texts {
            assert!(ink.is_finite() && !ink.is_negative(), "{text:?} at {ink:?}");
        }
        if n % 20 == 0 && s.session.revision() != seen {
            seen = s.session.revision();
            let dir = home.join("check");
            io::save(p, &dir).unwrap();
            let back = io::load(&dir).unwrap();
            // Fills are not saved.
            let mut kept = (**p).clone();
            let zones = kept.board.iter_mut().flat_map(|b| b.zones.values_mut());
            zones.for_each(|z| (z.fill, z.filled_at) = Default::default());
            let p = &kept;
            if back != *p {
                let (a, b) = (format!("{p:#?}"), format!("{back:#?}"));
                let odd = a.lines().zip(b.lines()).find(|(a, b)| a != b);
                panic!("the saved project reads back differently: {odd:?}");
            }
        }
        if n % 100 == 99 {
            history(&u, &origin);
            for _ in 0..8 {
                u.press(Key::Escape);
            }
            let a = &u.app;
            assert!(a.palette.is_none(), "the search stays open");
            assert!(a.window.is_none(), "stuck: {:?}", a.window);
            let tools = [&a.s.schematic.tool, &a.s.board.tool];
            let now = tools.get(a.workspace).map_or("select", |t| t.as_str());
            assert!(now == "select", "the tool {now} does not end");
        }
    }
    if loud {
        eprintln!("slowest {slowest:?}");
    }
    assert!(slowest.0 < 30.0, "slow: {slowest:?}");
}

#[test]
#[cfg_attr(windows, ignore = "its harmless `open` is made the Unix way")]
fn random_hands_break_nothing() {
    if let Some(home) = std::env::var_os("CC_MONKEY_HOME") {
        let plan = std::env::var("CC_MONKEY").ok();
        let (seed, steps) = plan
            .as_deref()
            .and_then(|p| p.split_once(','))
            .map_or((1, 200), |(a, b)| (a.parse().unwrap(), b.parse().unwrap()));
        play(seed, steps, home.as_ref(), plan.is_some());
        return;
    }
    // Random clicks save and export: another process gets a home of its own, and an `open` that opens nothing.
    let home = std::env::temp_dir().join(format!("cc-monkey-{}", std::process::id()));
    std::fs::create_dir_all(home.join("bin")).unwrap();
    std::fs::copy("/usr/bin/false", home.join("bin/open")).unwrap();
    let mut path = std::ffi::OsString::from(home.join("bin"));
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let loud = std::env::var_os("CC_MONKEY").is_some();
    let stderr = if loud {
        Stdio::inherit()
    } else {
        Stdio::piped()
    };
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", NAME, "--nocapture"])
        .env("CC_MONKEY_HOME", &home)
        .env("HOME", &home)
        .env("PATH", path)
        .stderr(stderr)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<_> = text.lines().rev().take(60).collect();
    let tail: Vec<_> = tail.into_iter().rev().collect();
    std::fs::remove_dir_all(&home).unwrap();
    assert!(out.status.success(), "{}", tail.join("\n"));
}
