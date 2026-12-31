//! The design rules panel: rules and net classes.
use super::{local, mm};
use crate::state::AppState;
use cc_model::*;
use cc_ui::{forms, tree};
use egui::vec2;
use serde_json::{Value, json};

const FIELDS: [&str; 10] = [
    "Clearance mm",
    "Width min mm",
    "Width pref. mm",
    "Width max mm",
    "Via size mm",
    "Via drill mm",
    "Annular ring mm",
    "Pair gap mm",
    "Length min mm",
    "Length max mm",
];
const SCOPES: [&str; 3] = ["All", "Net", "Pair"];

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
    /// Index into `SCOPES`; `None` for an area.
    scope: Option<usize>,
    pair: [Option<NetName>; 2],
    nets: Vec<NetName>,
    fields: [String; 10],
}

fn stored(p: &Project, t: Target) -> Option<Entry> {
    match t {
        Target::Rule(id) => p.rules.get(&id?).cloned().map(Entry::Rule),
        Target::Class(id) => p.classes.get(&id?).cloned().map(Entry::Class),
    }
}
fn texts(l: &Limits) -> [String; 10] {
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
    ]
    .map(|v| v.map_or_else(String::new, |v| v.to_mm().to_string()))
}
/// An empty field sets no limit. Fields of one group are given together.
fn limits(f: &[String; 10]) -> Result<Limits, String> {
    let mut v = [None; 10];
    for ((v, text), label) in v.iter_mut().zip(f).zip(FIELDS) {
        if !text.trim().is_empty() {
            let n = mm(text).filter(|n| n.0 >= 0);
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
    })
}

impl Draft {
    fn new(target: Target) -> Self {
        Draft {
            target,
            base: None,
            name: String::new(),
            scope: Some(0),
            pair: [None, None],
            nets: Vec::new(),
            fields: Default::default(),
        }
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
                    Scope::Area(_) => d.scope = None,
                    Scope::Net(n) => (d.scope, d.pair[0]) = (Some(1), Some(n.clone())),
                    Scope::Pair(a, b) => {
                        (d.scope, d.pair) = (Some(2), [Some(a.clone()), Some(b.clone())]);
                    }
                }
            }
            Entry::Class(c) => {
                d.name = c.name.clone();
                d.nets = c.nets.clone();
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
                json!({"name": name, "nets": self.nets, "limits": limits}),
                id.map(String::from),
            ),
            Target::Rule(id) => {
                let scope = match (self.scope, &self.pair) {
                    (Some(0), _) => Scope::All,
                    (Some(1), [Some(a), _]) => Scope::Net(a.clone()),
                    (Some(2), [Some(a), Some(b)]) if a != b => Scope::Pair(a.clone(), b.clone()),
                    (Some(1), _) => return Err("Choose a net".into()),
                    (Some(_), _) => return Err("Choose two different nets".into()),
                    (None, _) => return Err("Area rules cannot be edited here".into()),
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

fn row(id: String, label: String, icon: &str, depth: usize, selected: bool) -> tree::Row {
    tree::Row {
        id,
        label,
        icon: icon.into(),
        depth,
        open: None,
        visible: None,
        selected,
    }
}
fn rows(p: &Project, now: Option<Target>) -> Vec<tree::Row> {
    let on = |t| now == Some(t);
    let mut out = vec![row("".into(), "Rules".into(), "folder", 0, false)];
    out.extend(p.rules.iter().map(|(id, r)| {
        let scope = match &r.scope {
            Scope::All => "all".into(),
            Scope::Area(_) => "area".into(),
            Scope::Net(n) => n.0.clone(),
            Scope::Pair(a, b) => format!("{} / {}", a.0, b.0),
        };
        let label = format!("{} ({scope})", r.name);
        let sel = on(Target::Rule(Some(*id)));
        row(format!("rule:{}", String::from(*id)), label, "rule", 1, sel)
    }));
    let sel = on(Target::Rule(None));
    out.push(row("rule:".into(), "Add rule…".into(), "new", 1, sel));
    out.push(row("".into(), "Net classes".into(), "folder", 0, false));
    out.extend(p.classes.iter().map(|(id, c)| {
        let sel = on(Target::Class(Some(*id)));
        let label = format!("{} ({} nets)", c.name, c.nets.len());
        row(format!("class:{}", String::from(*id)), label, "net", 1, sel)
    }));
    let sel = on(Target::Class(None));
    out.push(row("class:".into(), "Add net class…".into(), "new", 1, sel));
    out
}
fn target(id: &str) -> Option<Target> {
    let (kind, id) = id.split_once(':')?;
    let id = (!id.is_empty()).then(|| id.to_string());
    Some(match kind {
        "rule" => Target::Rule(id.map(RuleId::try_from).transpose().ok()?),
        _ => Target::Class(id.map(ClassId::try_from).transpose().ok()?),
    })
}

fn net_row(ui: &mut egui::Ui, label: &str, nets: &[&str], value: &mut Option<NetName>) {
    let mut options = nets.to_vec();
    let now = value.clone().map(|n| n.0);
    if let Some(n) = &now
        && !options.contains(&n.as_str())
    {
        options.push(n);
    }
    let at = |n: &String| options.iter().position(|o| o == n);
    let mut i = now.as_ref().and_then(at).unwrap_or(usize::MAX);
    if forms::choice_row(ui, label, &options, &mut i) {
        *value = options.get(i).map(|n| NetName((*n).into()));
    }
}

fn body(ui: &mut egui::Ui, d: &mut Draft, nets: &[&str], delete: &mut bool) {
    let Some(scope) = &mut d.scope else {
        forms::info_row(ui, "Name", &d.name);
        forms::info_row(ui, "Scope", "Area (read only)");
        for (label, text) in FIELDS.iter().zip(&d.fields) {
            forms::info_row(ui, label, if text.is_empty() { "—" } else { text });
        }
        return;
    };
    forms::text_row(ui, "Name", &mut d.name);
    match d.target {
        Target::Rule(_) => {
            forms::choice_row(ui, "Scope", &SCOPES, scope);
            match *scope {
                1 => net_row(ui, "Net", nets, &mut d.pair[0]),
                2 => {
                    net_row(ui, "Net 1", nets, &mut d.pair[0]);
                    net_row(ui, "Net 2", nets, &mut d.pair[1]);
                }
                _ => {}
            }
        }
        Target::Class(_) => {
            let mut add = None;
            let taken = |n: &&str| d.nets.iter().any(|m| m.0 == **n);
            let free: Vec<_> = nets.iter().copied().filter(|n| !taken(n)).collect();
            net_row(ui, "Add net", &free, &mut add);
            d.nets.extend(add);
            // Clearing the check mark takes the net out of the class.
            d.nets.retain(|n| !forms::check_row(ui, &n.0, &mut true));
        }
    }
    for (label, text) in FIELDS.iter().zip(&mut d.fields) {
        forms::text_row(ui, label, text);
    }
    if matches!(d.target, Target::Rule(Some(_)) | Target::Class(Some(_))) {
        *delete = ui.button("Delete").clicked();
    }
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

/// The list on top, the selected entry under it.
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    let mut draft = local(|l| l.rule.take());
    if let Some(d) = &draft
        && d.base.is_some()
        && stored(&p, d.target) != d.base
    {
        draft = Draft::load(&p, d.target);
    }
    let list = rows(&p, draft.as_ref().map(|d| d.target));
    let size = vec2(ui.available_width(), ui.available_height() * 0.4);
    let picked = ui
        .allocate_ui(size, |ui| tree::browser(ui, "Design rules", &list))
        .inner;
    if let Some(tree::Event::Select(id)) = picked
        && let Some(t) = target(&id)
    {
        draft = Draft::load(&p, t).or_else(|| Some(Draft::new(t)));
    }
    if let Some(mut d) = draft.take() {
        let nets = local(|l| l.nets.clone());
        let nets: Vec<_> = nets.iter().map(|n| n.0.as_str()).collect();
        let title = match d.target {
            Target::Rule(_) => "Rule",
            Target::Class(_) => "Net class",
        };
        let mut delete = false;
        // A separate scope per entry, so text typed for one never shows up in another.
        let act = ui
            .push_id(format!("{:?}", d.target), |ui| {
                forms::tool_panel(ui, "rule", title, |ui| body(ui, &mut d, &nets, &mut delete))
            })
            .inner;
        let close = match act {
            Some(forms::Action::Cancel) => true,
            Some(forms::Action::Done) => d.scope.is_none() || save(s, &mut d),
            Some(forms::Action::Apply) => {
                save(s, &mut d);
                false
            }
            None if delete => {
                let (id, key) = match d.target {
                    Target::Rule(id) => ("rule.delete", id.map(String::from)),
                    Target::Class(id) => ("class.delete", id.map(String::from)),
                };
                s.run(id, json!({"id": key})).is_some()
            }
            None => false,
        };
        draft = (!close).then_some(d);
    }
    local(|l| l.rule = draft);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn net(n: &str) -> NetName {
        NetName(n.into())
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
        };
        for scope in [
            Scope::All,
            Scope::Net(net("A")),
            Scope::Pair(net("A"), net("B")),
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
            let mut f: [String; 10] = Default::default();
            f[i] = text.into();
            assert!(limits(&f).is_err(), "{} {text}", FIELDS[i]);
        }
        let mut r = Draft::new(Target::Rule(None));
        r.name = "Pair".into();
        (r.scope, r.pair) = (Some(2), [Some(net("A")), Some(net("A"))]);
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
