use super::*;
use egui::{Context, Modifiers};

const SIZE: egui::Vec2 = vec2(1280.0, 680.0);
struct Bench {
    ctx: Context,
    s: AppState,
}
impl Bench {
    fn new(parts: usize) -> Self {
        let mut s = AppState::new(cc_engine::Session::new(project(parts)));
        assert!(crate::schematic::action(&mut s, "tool.table"));
        let mut b = Bench {
            ctx: Context::default(),
            s,
        };
        b.frame(vec![]);
        b.frame(vec![]);
        b
    }
    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
            match shape {
                egui::Shape::Vec(all) => all.iter().for_each(|x| walk(x, out)),
                egui::Shape::Text(t) => {
                    out.push((t.galley.text().into(), t.visual_bounding_rect().center()))
                }
                _ => {}
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            events,
            focused: true,
            ..Default::default()
        };
        let mut out = self
            .ctx
            .run_ui(input, |ui| crate::schematic::show(ui, &mut self.s));
        out.textures_delta.clear();
        self.clip(&out);
        let mut texts = Vec::new();
        out.shapes.iter().for_each(|x| walk(&x.shape, &mut texts));
        texts
    }
    /// Keeps what was copied where `copied` finds it.
    fn clip(&mut self, out: &egui::FullOutput) {
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                let t = t.clone();
                self.ctx
                    .data_mut(|d| d.insert_temp(Id::unique("copied"), t));
            }
        }
    }
    fn copied(&self) -> String {
        self.ctx
            .data(|d| d.get_temp(Id::unique("copied")))
            .unwrap_or_default()
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let down = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![Event::ModifiersChanged(modifiers), down(true)]);
        self.frame(vec![down(false), Event::ModifiersChanged(Modifiers::NONE)]);
    }
    fn typed(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.into())]);
        self.frame(vec![]);
    }
    fn click(&mut self, pos: Pos2) {
        let press = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![press(true)]);
        self.frame(vec![press(false)]);
        self.frame(vec![]);
    }
    fn at(&mut self, text: &str) -> Pos2 {
        let all = self.frame(vec![]);
        all.iter()
            .find(|t| t.0 == text)
            .unwrap_or_else(|| panic!("{text} is not drawn: {all:?}"))
            .1
    }
    fn table<R>(&self, f: impl FnOnce(&mut Table) -> R) -> R {
        let t = self.ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Shared>(Id::unique("schematic.table"))
                .clone()
        });
        f(&mut t.lock().unwrap())
    }
    /// Selects cells by row and title.
    fn select(&mut self, rows: std::ops::RangeInclusive<usize>, from: &str, to: &str) {
        self.table(|t| {
            let of = |name: &str| {
                t.across
                    .iter()
                    .position(|c| t.columns[*c].title == name)
                    .unwrap()
            };
            (t.from, t.at) = ((*rows.start(), of(from)), (*rows.end(), of(to)));
        });
        self.frame(vec![]);
    }
    fn column(&self, title: &str) -> Vec<String> {
        self.table(|t| {
            let c = t.columns.iter().position(|c| c.title == title).unwrap();
            t.down.iter().map(|r| t.rows[*r].cells[c].clone()).collect()
        })
    }
    /// A field of the base design.
    fn base(&self, name: &str, key: &str) -> Option<String> {
        let p = self.s.session.project();
        let mut all = p.sheets.values().flat_map(|s| s.symbols.values());
        all.find(|y| y.designator == name)
            .unwrap()
            .fields
            .get(key)
            .cloned()
    }
}
/// Resistors R1 to R`n`, 10 on each value.
fn project(n: usize) -> Project {
    let mut p = samples::divider();
    let sheet = p.sheets.get_mut(&p.root).unwrap();
    let first = sheet
        .symbols
        .values()
        .find(|y| y.designator == "R1")
        .unwrap()
        .clone();
    let part = first.part;
    (sheet.symbols, sheet.wires) = Default::default();
    let library = p.parts.get_mut(&part).unwrap();
    library.fields.remove("MPN");
    for i in 1..=n {
        let mut y = Symbol {
            designator: format!("R{i}"),
            at: Pt::new(0, i as i64 * 10_160_000),
            ..first.clone()
        };
        y.fields = [("value".to_string(), format!("{}k", 1 + (i - 1) / 10))].into();
        if i % 3 == 0 {
            y.fields.insert("MPN".into(), format!("RC0603-{i}"));
        }
        sheet.symbols.insert(SymbolId(i as u128), y);
    }
    p
}

#[test]
fn typing_enter_and_undo_work_like_a_spreadsheet() {
    let mut b = Bench::new(12);
    assert_eq!(b.column("Designator")[..2], ["R1", "R2"]);
    assert_eq!(b.column("Designator")[9], "R10", "numbers sort as numbers");
    let at = b.at("R2");
    b.click(at);
    b.key(Key::ArrowRight, Modifiers::NONE);
    // "s" and "r" are shortcuts elsewhere.
    b.typed("s");
    b.typed("r");
    b.key(Key::Enter, Modifiers::NONE);
    assert_eq!(b.base("R2", "value").as_deref(), Some("sr"));
    b.typed("47k");
    b.key(Key::Tab, Modifiers::NONE);
    assert_eq!(b.base("R3", "value").as_deref(), Some("47k"));
    // Escape gives the old text back and leaves the table open.
    b.select(0..=0, "Value", "Value");
    b.key(Key::Enter, Modifiers::NONE);
    b.typed("9");
    b.key(Key::Escape, Modifiers::NONE);
    assert_eq!(b.base("R1", "value").as_deref(), Some("1k"));
    assert_eq!(b.s.schematic.tool, "table");
    b.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(b.base("R3", "value").as_deref(), Some("1k"));
    b.key(Key::Escape, Modifiers::NONE);
    assert_eq!(b.s.schematic.tool, "select");
    assert!(b.s.notice.is_none(), "{:?}", b.s.notice);
}
#[test]
fn cells_go_to_a_spreadsheet_and_back_as_one_step() {
    let mut b = Bench::new(6);
    b.select(0..=2, "Designator", "Value");
    b.frame(vec![Event::Copy]);
    assert_eq!(b.copied(), "R1\t1k\nR2\t1k\nR3\t1k");
    let depth = b.s.session.undo_depth();
    b.frame(vec![Event::Paste(
        "R1\t2k\r\nR2\t\"3k \"\"x\"\"\"\r\nR3\t4k\r\n".into(),
    )]);
    assert_eq!(b.s.session.undo_depth(), depth + 1, "{:?}", b.s.notice);
    assert_eq!(b.column("Value")[..4], ["2k", "3k \"x\"", "4k", "1k"]);
    // One cell fills the selection.
    b.select(1..=4, "Part number", "Manufacturer");
    b.frame(vec![Event::Paste("ACME".into())]);
    assert_eq!(
        b.column("Manufacturer"),
        ["", "ACME", "ACME", "ACME", "ACME", ""]
    );
    // The existing field is used, not a second one next to it.
    assert_eq!(b.base("R3", "MPN").as_deref(), Some("ACME"));
    assert!(b.base("R3", "part number").is_none());
    b.select(0..=5, "Value", "Value");
    b.key(Key::D, Modifiers::COMMAND);
    assert_eq!(b.column("Value"), ["2k"; 6]);
    b.key(Key::Delete, Modifiers::NONE);
    assert!(b.base("R1", "value").is_none());
    // Too many rows: what fits is pasted, and it is said.
    b.select(5..=5, "Value", "Value");
    b.frame(vec![Event::Paste("7k\n8k".into())]);
    assert_eq!(b.base("R6", "value").as_deref(), Some("7k"));
    assert!(b.s.notice.take().unwrap().contains("outside"));
    // A wrong cell stops the whole paste.
    b.select(0..=0, "Description", "Fitted");
    b.frame(vec![Event::Paste("text\tmaybe".into())]);
    assert!(b.s.notice.take().unwrap().contains("maybe") && b.base("R1", "description").is_none());
}
#[test]
fn clipboard_text_survives_a_round_trip() {
    for row in [vec!["a", "", "b\"c"], vec!["x\ty", "two\nlines", "\"q\""]] {
        assert_eq!(from_tsv(&tsv(&row)), [row]);
    }
    assert_eq!(from_tsv("a\r\nb\r\n"), [["a"], ["b"]]);
    assert_eq!(from_tsv("5\" pipe\tx"), [["5\" pipe", "x"]]);
    assert_eq!(from_tsv("\"open"), [["open"]]);
}
#[test]
fn filter_sort_group_and_columns() {
    let mut b = Bench::new(24);
    b.table(|t| t.view.filter = "missing".into());
    b.frame(vec![]);
    assert_eq!(b.column("Designator").len(), 16);
    // A row that no longer matches stays until the filter changes.
    b.select(0..=0, "Part number", "Part number");
    b.typed("X-1");
    b.key(Key::Enter, Modifiers::NONE);
    assert_eq!(
        (b.column("Designator").len(), &*b.column("Part number")[0]),
        (16, "X-1")
    );
    b.table(|t| t.view.filter = "R1 rc0603".into());
    b.frame(vec![]);
    assert_eq!(b.column("Designator"), ["R12", "R15", "R18"]);
    b.table(|t| t.view = View::default());
    b.frame(vec![]);
    let titles = b.table(|t| {
        t.columns
            .iter()
            .map(|c| c.title.clone())
            .collect::<Vec<_>>()
    });
    assert!(
        titles.iter().all(|t| !t.to_lowercase().contains("row")),
        "{titles:?}"
    );
    let head = b.at("Value");
    b.click(head);
    b.click(head);
    assert_eq!(
        (&*b.column("Value")[0], &*b.column("Value")[23]),
        ("3k", "1k")
    );
    b.table(|t| {
        t.view.group = true;
        t.view.hidden.insert("Manufacturer".into());
    });
    let all = b.frame(vec![]);
    assert!(all.iter().any(|t| t.0 == "Quantity") && !all.iter().any(|t| t.0 == "Manufacturer"));
    let sum: usize = b
        .column("Quantity")
        .iter()
        .map(|q| q.parse::<usize>().unwrap())
        .sum();
    assert_eq!(sum, 24);
    // One edit changes every part of the row.
    let row = b.column("Quantity").iter().position(|q| q != "1").unwrap();
    b.select(row..=row, "Value", "Value");
    b.typed("9k9");
    b.key(Key::Enter, Modifiers::NONE);
    assert!(
        b.s.session
            .project()
            .sheets
            .values()
            .flat_map(|s| s.symbols.values())
            .filter(|y| y.fields["value"] == "9k9")
            .count()
            > 1
    );
}
#[test]
fn with_a_variant_the_base_design_stays() {
    let mut b = Bench::new(4);
    let v = b.s.run("variant.set", json!({"name": "Lite"})).unwrap();
    b.s.run("variant.activate", json!({"id": v["id"]})).unwrap();
    let texts = b.frame(vec![]);
    assert!(texts.iter().any(|t| t.0.contains("only the variant Lite")));
    b.select(0..=1, "Value", "Value");
    b.frame(vec![Event::Paste("99k".into())]);
    b.select(2..=2, "Fitted", "Fitted");
    b.typed(" ");
    assert_eq!(b.column("Value"), ["99k", "99k", "1k", "1k"]);
    assert_eq!(b.column("Fitted"), ["Yes", "Yes", "No", "Yes"]);
    assert_eq!(
        (b.base("R1", "value").as_deref(), b.base("R3", "dnp")),
        (Some("1k"), None)
    );
    b.select(0..=0, "Designator", "Designator");
    b.typed("X");
    b.key(Key::Enter, Modifiers::NONE);
    assert!(b.s.notice.take().unwrap().contains("base design"));
    // Back to the base design, cell by cell.
    b.select(1..=2, "Value", "Fitted");
    let click = b.at("Use base values");
    b.click(click);
    assert_eq!(b.column("Value"), ["99k", "1k", "1k", "1k"]);
    assert_eq!(b.column("Fitted")[2], "Yes");
    b.s.run("variant.activate", json!({"id": null})).unwrap();
    b.select(0..=0, "Fitted", "Fitted");
    b.typed(" ");
    assert_eq!(b.base("R1", "dnp").as_deref(), Some("yes"));
}
#[test]
fn an_empty_project_and_a_lost_selection_draw() {
    let mut b = Bench::new(0);
    b.key(Key::ArrowDown, Modifiers::NONE);
    b.key(Key::Enter, Modifiers::NONE);
    b.frame(vec![Event::Copy, Event::Paste("a\tb".into())]);
    let mut b = Bench::new(9);
    b.select(8..=8, "Value", "Fitted");
    b.key(Key::Enter, Modifiers::NONE);
    b.s.run("project.new", json!({})).unwrap();
    b.frame(vec![]);
    b.frame(vec![Event::Copy]);
}
/// Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore = "timing"]
fn frame_time_with_1000_parts() {
    let mut b = Bench::new(1000);
    let time = |what: &str, b: &mut Bench, n: usize, f: &dyn Fn(&mut Bench, usize)| {
        let t = std::time::Instant::now();
        (0..n).for_each(|i| f(b, i));
        println!(
            "{what}: {:.2} ms",
            t.elapsed().as_secs_f64() * 1e3 / n as f64
        );
    };
    time("frame", &mut b, 100, &|b, _| drop(b.frame(vec![])));
    time("scroll", &mut b, 100, &|b, _| {
        let move_down = Event::Key {
            key: Key::PageDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        b.frame(vec![move_down]);
    });
    time("filter keystroke", &mut b, 20, &|b, i| {
        b.table(|t| t.view.filter = format!("R{i}"));
        b.frame(vec![]);
    });
    b.table(|t| t.view.filter.clear());
    time("edit one cell", &mut b, 20, &|b, i| {
        b.select(i..=i, "Value", "Value");
        b.frame(vec![Event::Paste(format!("{i}m"))]);
    });
    b.select(0..=999, "Value", "Value");
    b.frame(vec![Event::Paste("1k".into())]);
    let text: Vec<String> = (0..1000).map(|i| format!("{i}k\tMPN-{i}")).collect();
    b.table(|t| t.view.hidden = ["Footprint".to_string()].into());
    b.frame(vec![]);
    b.select(0..=0, "Value", "Value");
    time("paste 1000 different rows", &mut b, 1, &|b, _| {
        drop(b.frame(vec![Event::Paste(text.join("\n"))]))
    });
    assert_eq!(b.column("Part number")[999], "MPN-999", "{:?}", b.s.notice);
}
