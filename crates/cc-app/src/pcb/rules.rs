//! The window for design rules and net classes: a table, and the selected entry as a form next to it.
use super::{Window, local, properties, tools};
use crate::state::AppState;
use cc_canvas::net_label;
use cc_look::Tokens;
use cc_model::*;
use cc_ui::{
    dock, forms,
    shell::{self, Tone},
    table,
};
use egui::{Ui, vec2};
use serde_json::{Value, json};

const FIELDS: [&str; 11] = [
    "Clearance",
    "Smallest width",
    "Preferred width",
    "Largest width",
    "Via diameter",
    "Via drill",
    "Annular ring",
    "Pair gap",
    "Shortest length",
    "Longest length",
    "Solder mask web",
];
const SCOPES: [&str; 4] = [
    "Whole board",
    "One net",
    "Differential pair",
    "Area on the board",
];
const AREA: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Rule(Option<RuleId>),
    Class(Option<ClassId>),
}
#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Rule(Rule),
    Class(NetClass),
}
/// The entry being edited, as typed.
pub struct Draft {
    target: Target,
    /// The stored entry the draft was made from; when it changes elsewhere, the draft is reloaded.
    base: Option<Entry>,
    name: String,
    /// Index into `SCOPES`.
    scope: usize,
    area: Vec<Pt>,
    pair: [Option<NetName>; 2],
    nets: Vec<NetName>,
    /// Of a class.
    vias: ViaFinish,
    fields: [String; 11],
}

fn stored(p: &Project, t: Target) -> Option<Entry> {
    match t {
        Target::Rule(id) => p.rules.get(&id?).cloned().map(Entry::Rule),
        Target::Class(id) => p.classes.get(&id?).cloned().map(Entry::Class),
    }
}
fn texts(l: &Limits) -> [String; 11] {
    let (w, v, n) = (l.width, l.via, l.length);
    [
        l.clearance,
        w.map(|w| w.0),
        w.map(|w| w.1),
        w.map(|w| w.2),
        v.map(|v| v.0),
        v.map(|v| v.1),
        l.annular,
        l.pair_gap,
        n.map(|n| n.0),
        n.map(|n| n.1),
        l.mask,
    ]
    .map(|v| v.map_or_else(String::new, |v| v.to_mm().to_string()))
}
/// An empty field sets no limit. Fields of one group are given together.
fn limits(f: &[String; 11]) -> Result<Limits, String> {
    let mut v = [None; 11];
    for ((v, text), label) in v.iter_mut().zip(f).zip(FIELDS) {
        if !text.trim().is_empty() {
            let n = cc_geom::units::parse_length(&text.replace(',', "."));
            let n = n.filter(|n| n.0 >= 0 && n.0 <= 1_000_000_000);
            *v = Some(n.ok_or_else(|| format!("{label}: enter a positive number"))?);
        }
    }
    let [
        clearance,
        w0,
        w1,
        w2,
        size,
        drill,
        annular,
        pair_gap,
        l0,
        l1,
        mask,
    ] = v;
    let width = match (w0, w1, w2) {
        (None, None, None) => None,
        (Some(a), Some(b), Some(c)) if a <= b && b <= c => Some((a, b, c)),
        _ => return Err("Width: fill in min, preferred and max, in rising order".into()),
    };
    let via = match (size, drill) {
        (None, None) => None,
        (Some(s), Some(d)) if d < s => Some((s, d)),
        _ => return Err("Via: fill in size and drill; the drill must be smaller".into()),
    };
    let length = match (l0, l1) {
        (None, None) => None,
        (Some(a), Some(b)) if a <= b => Some((a, b)),
        _ => return Err("Length: fill in min and max, in rising order".into()),
    };
    Ok(Limits {
        clearance,
        width,
        via,
        annular,
        pair_gap,
        length,
        mask,
    })
}

/// Every value, so that one that was taken away goes too.
fn vias(f: ViaFinish) -> Value {
    let word = |v: Value| if v.is_null() { json!("default") } else { v };
    json!({"front": word(json!(f.front)), "back": word(json!(f.back)), "hole": word(json!(f.hole))})
}
impl Draft {
    fn new(target: Target) -> Self {
        Draft {
            target,
            base: None,
            name: String::new(),
            scope: 0,
            area: Vec::new(),
            pair: [None, None],
            nets: Vec::new(),
            vias: ViaFinish::default(),
            fields: Default::default(),
        }
    }
    pub fn new_area() -> Self {
        Draft {
            name: "Area".into(),
            scope: AREA,
            ..Draft::new(Target::Rule(None))
        }
    }
    pub fn set_area(&mut self, ring: Vec<Pt>) {
        (self.scope, self.area) = (AREA, ring);
    }
    fn load(p: &Project, target: Target) -> Option<Self> {
        let base = stored(p, target)?;
        let mut d = Draft::new(target);
        match &base {
            Entry::Rule(r) => {
                d.name = r.name.clone();
                d.fields = texts(&r.limits);
                match &r.scope {
                    Scope::All => {}
                    Scope::Area(ring) => (d.scope, d.area) = (AREA, ring.clone()),
                    Scope::Net(n) => (d.scope, d.pair[0]) = (1, Some(n.clone())),
                    Scope::Pair(a, b) => {
                        (d.scope, d.pair) = (2, [Some(a.clone()), Some(b.clone())]);
                    }
                }
            }
            Entry::Class(c) => {
                d.name = c.name.clone();
                d.nets = c.nets.clone();
                d.vias = c.vias;
                d.fields = texts(&c.limits);
            }
        }
        d.base = Some(base);
        Some(d)
    }
    /// The command that stores the draft.
    fn command(&self) -> Result<(&'static str, Value), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Enter a name".into());
        }
        let limits = limits(&self.fields)?;
        let (id, mut v, key) = match self.target {
            Target::Class(id) => (
                "class.set",
                json!({"name": name, "nets": self.nets, "limits": limits, "vias": vias(self.vias)}),
                id.map(String::from),
            ),
            Target::Rule(id) => {
                let scope = match (self.scope, &self.pair) {
                    (0, _) => Scope::All,
                    (1, [Some(a), _]) => Scope::Net(a.clone()),
                    (2, [Some(a), Some(b)]) if a != b => Scope::Pair(a.clone(), b.clone()),
                    (1, _) => return Err("Choose a net".into()),
                    (2, _) => return Err("Choose two different nets".into()),
                    _ if self.area.len() < 3 => return Err("Draw the area on the board".into()),
                    _ => Scope::Area(self.area.clone()),
                };
                (
                    "rule.set",
                    json!({"name": name, "scope": scope, "limits": limits}),
                    id.map(String::from),
                )
            }
        };
        if let Some(key) = key {
            v["id"] = json!(key);
        }
        Ok((id, v))
    }
}

/// What a saved rule or class does not reach, if anything.
pub(super) fn reach(v: &Value) -> Option<String> {
    let names = |key: &str| {
        let all = v[key].as_array().into_iter().flatten();
        let all: Vec<&str> = all.filter_map(Value::as_str).collect();
        (!all.is_empty()).then(|| all.join(", "))
    };
    let unknown = names("unknown_nets").map(|n| format!("No pin has these nets: {n}."));
    let others = names("not_in_other_channels")
        .map(|n| format!("It does not hold for the same net in other channels: {n}."));
    let parts: Vec<String> = unknown.into_iter().chain(others).collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}
fn save(s: &mut AppState, d: &mut Draft) -> bool {
    let (id, params) = match d.command() {
        Ok(c) => c,
        Err(e) => {
            s.notice = Some(e);
            return false;
        }
    };
    let Some(v) = s.run(id, params) else {
        return false;
    };
    if let Some(text) = reach(&v) {
        s.warn(text);
    }
    let new = v["id"].as_str().map(String::from);
    let t = match d.target {
        Target::Rule(old) => Target::Rule(new.and_then(|n| n.try_into().ok()).or(old)),
        Target::Class(old) => Target::Class(new.and_then(|n| n.try_into().ok()).or(old)),
    };
    if let Some(next) = Draft::load(s.session.project(), t) {
        *d = next;
    }
    true
}

/// One line of the table.
/// `soft`: the width and the via are only what new copper gets.
fn cells(name: &str, scope: String, l: &Limits, soft: [bool; 2]) -> Vec<String> {
    let only = |text: String, soft: bool| if soft { format!("{text} (new)") } else { text };
    let one = |v: Option<Nm>| v.map_or_else(|| "–".into(), |v| v.to_mm().to_string());
    let two = |v: Option<(Nm, Nm)>, sign: &str| {
        v.map_or_else(
            || "–".into(),
            |(a, b)| format!("{}{sign}{}", a.to_mm(), b.to_mm()),
        )
    };
    vec![
        name.into(),
        scope,
        one(l.clearance),
        only(one(l.width.map(|w| w.1)), soft[0]),
        only(two(l.via, " / "), soft[1]),
        two(l.length, " to "),
    ]
}
fn rows(p: &Project, classes: bool) -> Vec<(Target, Vec<String>)> {
    if classes {
        let row = |(id, c): (&ClassId, &NetClass)| {
            let nets = c.nets.iter().map(net_label).collect::<Vec<_>>();
            let nets = if nets.is_empty() {
                "no nets".into()
            } else {
                nets.join(", ")
            };
            (
                Target::Class(Some(*id)),
                cells(&c.name, nets, &c.limits, [c.soft_width, c.soft_via]),
            )
        };
        return p.classes.iter().map(row).collect();
    }
    let row = |(id, r): (&RuleId, &Rule)| {
        let scope = match &r.scope {
            Scope::All => "Whole board".into(),
            Scope::Area(_) => "Area".into(),
            Scope::Net(n) => net_label(n).into(),
            Scope::Pair(a, b) => format!("{} / {}", net_label(a), net_label(b)),
        };
        (
            Target::Rule(Some(*id)),
            cells(&r.name, scope, &r.limits, [false; 2]),
        )
    };
    let mut out: Vec<_> = p.rules.iter().map(row).collect();
    // What the check uses where nothing else is said. A rule for the whole board takes its place.
    let base = cells(
        "Built-in",
        "Where nothing is set".into(),
        &cc_engine::default_limits(),
        [false; 2],
    );
    out.push((Target::Rule(None), base));
    out
}
/// The built-in value of each field, for the ones left empty.
fn built_in() -> [String; 11] {
    texts(&cc_engine::default_limits())
}

/// The fields of the selected entry. Returns what a button asked for.
fn form(ui: &mut Ui, d: &mut Draft, board: ViaFinish) -> Option<&'static str> {
    let mut hit = None;
    forms::text_row(ui, "Name", &mut d.name);
    match d.target {
        Target::Rule(_) => {
            forms::choice_row(ui, "Applies to", &SCOPES, &mut d.scope);
            match d.scope {
                1 => drop(tools::net_row(ui, "Net", &mut d.pair[0])),
                2 => {
                    tools::net_row(ui, "Net 1", &mut d.pair[0]);
                    tools::net_row(ui, "Net 2", &mut d.pair[1]);
                }
                AREA => {
                    let text = match d.area.len() {
                        0 => "not drawn yet".into(),
                        n => format!("{n} corners"),
                    };
                    forms::info_row(ui, "Area", &text);
                    let new = d.area.is_empty();
                    let text = if new {
                        "Draw on the board"
                    } else {
                        "Draw again"
                    };
                    if forms::push_button(ui, text, new) {
                        hit = Some("area");
                    }
                }
                _ => {}
            }
        }
        Target::Class(_) => {
            let mut add = None;
            if tools::net_row(ui, "Add net", &mut add) {
                d.nets.extend(add.filter(|n| !d.nets.contains(n)));
            }
            // Clearing the check mark takes the net out of the class.
            d.nets
                .retain(|n| !forms::check_row(ui, net_label(n), &mut true));
        }
    }
    dock::section(ui, "Limits in mm", |ui| {
        for (label, text) in FIELDS.iter().zip(&mut d.fields) {
            forms::figure_row(ui, label, text);
        }
        if let Some(Entry::Class(c)) = &d.base {
            let what = match (c.soft_width, c.soft_via) {
                (true, true) => "width and via are",
                (true, false) => "width is",
                (false, true) => "via is",
                _ => return,
            };
            let text = format!(
                "The {what} only what new copper gets, as in KiCad; other sizes are no error. Change a value to make it a limit."
            );
            dock::note(ui, Tone::Plain, &text);
        }
    });
    if matches!(d.target, Target::Class(_)) {
        dock::section(ui, "Vias of these nets", |ui| {
            let own = d.vias;
            let all = || std::iter::once(own);
            if let Some(v) = properties::finish_rows(ui, all, Some(board), "Default") {
                let set = |old, key: &str| match v.get(key) {
                    Some(v) => serde_json::from_value(v.clone()).unwrap_or(None),
                    None => old,
                };
                d.vias = ViaFinish {
                    front: set(own.front, "front"),
                    back: set(own.back, "back"),
                    hole: match v.get("hole") {
                        Some(v) => serde_json::from_value(v.clone()).unwrap_or(None),
                        None => own.hole,
                    },
                };
            }
            ui.label(d.vias.or(board).done().words());
        });
    }
    let base = built_in();
    let left = FIELDS.iter().zip(&d.fields).zip(&base);
    let left: Vec<_> = left
        .filter(|((_, own), base)| own.trim().is_empty() && !base.is_empty())
        .collect();
    if left.is_empty() {
        dock::empty(ui, "An empty field sets no limit.", None);
    } else {
        dock::section(ui, "Built-in where no other rule sets it", |ui| {
            for ((label, _), base) in left {
                forms::info_row(ui, label, &format!("{base} mm"));
            }
        });
    }
    hit
}
/// The buttons under the form; they stay in view while it scrolls.
fn buttons(ui: &mut Ui, d: &Draft) -> Option<&'static str> {
    let mut hit = None;
    ui.horizontal(|ui| {
        let new = matches!(d.target, Target::Rule(None) | Target::Class(None));
        if forms::push_button(ui, if new { "Add" } else { "Save" }, true) {
            hit = Some("save");
        }
        if !new && forms::push_button(ui, "Delete", false) {
            hit = Some("delete");
        }
    });
    hit
}

/// The window with the net classes on show.
pub fn open_classes() {
    local(|l| {
        l.window = Some(Window::Rules);
        if !matches!(&l.rule, Some(d) if matches!(d.target, Target::Class(_))) {
            l.rule = Some(Draft::new(Target::Class(None)));
        }
    });
}

pub fn show(ctx: &egui::Context, s: &mut AppState) {
    let p = s.session.project().clone();
    let mut draft = local(|l| l.rule.take());
    if let Some(d) = &draft
        && d.base.is_some()
        && stored(&p, d.target) != d.base
    {
        draft = Draft::load(&p, d.target);
    }
    if draft.is_none() {
        draft = rows(&p, false).first().and_then(|r| Draft::load(&p, r.0));
    }
    let mut from_base = false;
    let mut hit = None;
    let usual = p.board.as_ref().map(|b| b.finish.vias).unwrap_or_default();
    let open = shell::window(ctx, "rule", "Design rules", 880.0, |ui| {
        let was = matches!(&draft, Some(d) if matches!(d.target, Target::Class(_)));
        let mut page = usize::from(was);
        dock::tabs(ui, &["Rules", "Net classes"], &mut page);
        let classes = page == 1;
        let new = || {
            if classes {
                Target::Class(None)
            } else {
                Target::Rule(None)
            }
        };
        if classes != was {
            draft = rows(&p, classes).first().and_then(|r| Draft::load(&p, r.0));
            // The kind of the draft remembers the page.
            draft.get_or_insert_with(|| Draft::new(new()));
        }
        let height = (ui.ctx().content_rect().height() - 220.0).clamp(280.0, 460.0);
        let wide = ui.available_width() - 332.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 24.0;
            ui.allocate_ui_with_layout(
                vec2(wide, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_min_size(vec2(wide, height));
                    let list = rows(&p, classes);
                    let text: Vec<_> = list.iter().map(|r| r.1.clone()).collect();
                    let col = |title, share, number| table::Column {
                        title,
                        share,
                        number,
                    };
                    let columns = [
                        col("Name", 2.0, false),
                        col(if classes { "Nets" } else { "Applies to" }, 2.2, false),
                        col("Clearance", 1.2, true),
                        col("Width", 1.0, true),
                        col("Via / drill", 1.7, true),
                        col("Length", 1.4, true),
                    ];
                    let now = draft.as_ref().map(|d| d.target);
                    let stored = |t: &Target| !matches!(t, Target::Rule(None) | Target::Class(None));
                    let now = now.filter(stored);
                    let at = list.iter().position(|r| Some(r.0) == now);
                    let id = if classes { "pcb_classes" } else { "pcb_rules" };
                    ui.allocate_ui(vec2(wide, height - 80.0), |ui| {
                        if let Some(i) = table::table(ui, id, &columns, &text, at) {
                            draft = Draft::load(&p, list[i].0);
                            from_base = draft.is_none();
                        }
                    });
                    if from_base {
                        // The built-in values as the start of a rule that replaces them.
                        draft = Some(Draft {
                            name: "Whole board".into(),
                            fields: built_in(),
                            ..Draft::new(Target::Rule(None))
                        });
                    }
                    let (what, add) = if classes {
                        ("A net class gives several nets the same limits.", "New class")
                    } else {
                        ("Without a rule the built-in limits hold. A net or class goes before an area, and both before the whole board.", "New rule")
                    };
                    if dock::empty(ui, what, Some(add)) {
                        draft = Some(Draft::new(new()));
                    }
                },
            );
            ui.allocate_ui_with_layout(
                vec2(308.0, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(308.0);
                    let Some(d) = &mut draft else {
                        dock::empty(ui, "Select a line to change it.", None);
                        return;
                    };
                    egui::ScrollArea::vertical()
                        .id_salt("rule_form")
                        .max_height(height - Tokens::CONTROL - 12.0)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = Tokens::GAP / 2.0;
                            // A separate scope per entry, so text typed for one never shows up in another.
                            hit = ui.push_id(format!("{:?}", d.target), |ui| form(ui, d, usual)).inner;
                        });
                    ui.add_space(Tokens::GAP);
                    hit = buttons(ui, d).or(hit);
                },
            );
        });
    });
    if let Some(mut d) = draft.take() {
        match hit {
            Some("save") => {
                save(s, &mut d);
                draft = Some(d);
            }
            Some("delete") => {
                let (id, key) = match d.target {
                    Target::Rule(id) => ("rule.delete", id.map(String::from)),
                    Target::Class(id) => ("class.delete", id.map(String::from)),
                };
                if s.run(id, json!({"id": key})).is_none() {
                    draft = Some(d);
                }
            }
            _ => draft = Some(d),
        }
    }
    // Drawing the area needs the board, so the window makes room and comes back afterwards.
    let area = hit == Some("area");
    local(|l| {
        l.rule = draft;
        if !open || area {
            l.window = None;
        }
    });
    if area {
        tools::start(s, "area");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn net(n: &str) -> NetName {
        NetName(n.into())
    }
    #[test]
    fn a_rule_says_what_it_does_not_reach() {
        assert_eq!(super::reach(&json!({"id": "1"})), None);
        let v = json!({"unknown_nets": ["X"], "not_in_other_channels": ["CH2/HV", "CH3/HV"]});
        let text = super::reach(&v).unwrap();
        assert!(
            text.contains('X') && text.contains("CH2/HV, CH3/HV"),
            "{text}"
        );
    }
    #[test]
    fn stored_rule_survives_an_edit_unchanged() {
        let limits = Limits {
            clearance: Some(Nm(200_000)),
            width: Some((Nm(150_000), Nm(250_001), Nm(2_000_000))),
            via: Some((Nm(800_000), Nm(400_000))),
            annular: Some(Nm(130_000)),
            pair_gap: Some(Nm(180_000)),
            length: Some((Nm(0), Nm(50_000_000))),
            mask: Some(Nm(80_000)),
        };
        for scope in [
            Scope::All,
            Scope::Net(net("A")),
            Scope::Pair(net("A"), net("B")),
            Scope::Area(vec![Pt::new(0, 0), Pt::new(9, 0), Pt::new(9, 9)]),
        ] {
            let rule = Rule {
                name: "USB".into(),
                scope,
                limits: limits.clone(),
            };
            let mut p = Project::default();
            p.rules.insert(RuleId(7), rule.clone());
            let d = Draft::load(&p, Target::Rule(Some(RuleId(7)))).unwrap();
            let (id, v) = d.command().unwrap();
            assert_eq!(
                (id, v["id"].as_str()),
                ("rule.set", Some(&*String::from(RuleId(7))))
            );
            // `id` is not a field of the model type, so serde skips it.
            assert_eq!(serde_json::from_value::<Rule>(v).unwrap(), rule);
        }
    }
    #[test]
    fn new_class_has_no_id_and_bad_input_is_refused() {
        let mut d = Draft::new(Target::Class(None));
        assert!(d.command().is_err(), "no name");
        d.name = "Power".into();
        d.nets = vec![net("VCC, 5V")];
        d.fields[0] = "0,3".into();
        let (id, v) = d.command().unwrap();
        assert_eq!(id, "class.set");
        assert!(v.get("id").is_none());
        assert_eq!(v["nets"], json!(["VCC, 5V"]));
        assert_eq!(v["limits"]["clearance"], json!(300_000));
        for (i, text) in [(0, "x"), (0, "-1"), (1, "0.2"), (4, "0.8"), (8, "5")] {
            let mut f: [String; 11] = Default::default();
            f[i] = text.into();
            assert!(limits(&f).is_err(), "{} {text}", FIELDS[i]);
        }
        let mut r = Draft::new(Target::Rule(None));
        r.name = "Pair".into();
        (r.scope, r.pair) = (2, [Some(net("A")), Some(net("A"))]);
        assert!(r.command().is_err(), "the same net twice");
    }
    #[test]
    fn saving_adds_one_entry_and_then_edits_it() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let mut d = Draft::new(Target::Rule(None));
        d.name = "Fine".into();
        d.fields[0] = "0.15".into();
        let before = s.session.project().rules.len();
        assert!(save(&mut s, &mut d), "{:?}", s.notice);
        d.fields[0] = "0.25".into();
        assert!(save(&mut s, &mut d), "{:?}", s.notice);
        let p = s.session.project();
        assert_eq!(p.rules.len(), before + 1);
        let rule = p.rules.values().find(|r| r.name == "Fine").unwrap();
        assert_eq!(rule.limits.clearance, Some(Nm(250_000)));
    }
}
