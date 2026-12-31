//! Signal harnesses: signals that go together, defined once for the project. What a name such as `FLASH{SPI}` stands for
//! is decided in `cc-net`.
use crate::run::{Res, bad, params, parse};
use crate::sheets::no_slash;
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

params! {
    Set { name: String, members: Vec<String> }
    Name { name: String }
    List { }
}
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "harness.set",
        label: "Define harness",
        icon: "wire",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"A named group of different signals. A wire or sheet port named FLASH{SPI} then carries FLASH.SCK, FLASH.MOSI and so on, and {SPI} carries SCK, MOSI; label a wire with a member's name to join it. Defining it again replaces the members","properties":{"name":{"type":"string","description":"Such as SPI"},"members":{"type":"array","minItems":1,"items":{"type":"string"},"description":"Signals, buses such as D[0..3], and harnesses inside such as A{SPI}"}},"required":["name","members"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "harness.delete",
        label: "Delete harness",
        icon: "delete",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "harness.list",
        label: "List harnesses",
        icon: "wire",
        shortcut: None,
        effect: Effect::Read,
        input: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
    },
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, _access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "harness.set" => parse(v).and_then(|q| set(next, q)),
        "harness.delete" => parse(v).and_then(|q| delete(next, q)),
        "harness.list" => parse::<List>(v).map(|_| list(next)),
        _ => return None,
    })
}
fn set(next: &mut Arc<Project>, q: Set) -> Res<Value> {
    let name = q.name.trim();
    no_slash("name", name)?;
    if name.is_empty() || name.contains([' ', ',', '{', '}', '[', ']', '~', '.']) {
        let message = "A harness needs a name such as SPI, without spaces, dots and brackets";
        return Err(bad("name", message));
    }
    for m in &q.members {
        no_slash("members", m)?;
        if m.trim().is_empty() || m.trim().contains([' ', ',']) {
            return Err(bad("members", format!("\"{m}\" is not one name")));
        }
    }
    if !next.harnesses.contains_key(name) {
        plain_before(next, name)?;
    }
    let p = Arc::make_mut(next);
    let list: Vec<&str> = q.members.iter().map(|m| m.trim()).collect();
    p.harnesses.insert(name.into(), list.join(" "));
    // Others may hold this one, so all of them have to be sound.
    for (k, list) in &p.harnesses {
        cc_net::harness_members(&p.harnesses, list)
            .map_err(|e| bad("members", format!("Harness {k}: {e}")))?;
    }
    let all = cc_net::harness_members(&p.harnesses, &p.harnesses[name]);
    Ok(json!({"name": name, "members": all.unwrap_or_default()}))
}
/// A new harness must not turn a signal of a group into several.
fn plain_before(p: &Project, name: &str) -> Res<()> {
    let mut all = names(p);
    let Some(group) = all.find(|n| cc_net::group_items(n).any(|x| x == name)) else {
        return Ok(());
    };
    let message = format!("{name} is a signal of {group} already; choose another name");
    Err(bad("name", message))
}
fn names(p: &Project) -> impl Iterator<Item = &str> {
    let wires = p.sheets.values().flat_map(|s| s.wires.values());
    let boxes = p.sheets.values().flat_map(|s| &s.children);
    let ports = boxes.flat_map(|c| c.ports.iter().map(|x| x.0.as_str()));
    wires.filter_map(|w| w.net_name.as_deref()).chain(ports)
}
/// The harnesses that the drawings in `p` use, with those inside them.
pub(crate) fn in_use(p: &Project) -> cc_net::Harnesses {
    let mut out = cc_net::Harnesses::new();
    let mut open: Vec<&str> = names(p).filter(|n| n.contains('{')).collect();
    while let Some(text) = open.pop() {
        for word in text.split(['{', '}', ' ', ',']) {
            if let Some((k, list)) = p.harnesses.get_key_value(word)
                && out.insert(k.clone(), list.clone()).is_none()
            {
                open.push(list);
            }
        }
    }
    out
}
/// Harnesses that come with a clip.
pub(crate) fn adopt(next: &mut Arc<Project>, all: cc_net::Harnesses) -> Res<()> {
    let mut new = Vec::new();
    for (name, list) in all {
        match next.harnesses.get(&name) {
            Some(own) if *own == list => {}
            Some(_) => {
                let message =
                    format!("The harness {name} has other members here; make them the same first");
                return Err(bad("clip", message));
            }
            None => new.push((name, list)),
        }
    }
    // One may hold another, so they only are sound together; the last round checks all.
    for (name, list) in &new {
        plain_before(next, name)?;
        Arc::make_mut(next)
            .harnesses
            .insert(name.clone(), list.clone());
    }
    for (name, list) in new {
        let members = list.split(' ').map(str::to_owned).collect();
        set(next, Set { name, members }).map_err(|e| bad("clip", e.message))?;
    }
    Ok(())
}
/// Names of wires, ports and harnesses that hold this one.
fn used(p: &Project, name: &str) -> Vec<String> {
    let inside = p.harnesses.values().flat_map(|m| m.split(' '));
    let holds = |n: &&str| {
        n.contains('{') && {
            let words = n.split(['{', '}', ' ', ',']).skip(1);
            words.into_iter().any(|w| w == name)
        }
    };
    let all: BTreeSet<&str> = names(p).chain(inside).filter(holds).collect();
    all.into_iter().map(str::to_owned).collect()
}
fn delete(next: &mut Arc<Project>, q: Name) -> Res<Value> {
    if !next.harnesses.contains_key(&q.name) {
        let all: Vec<&str> = next.harnesses.keys().map(String::as_str).collect();
        let known = if all.is_empty() {
            "the project has none".into()
        } else {
            format!("use one of {}", all.join(", "))
        };
        return Err(bad(
            "name",
            format!("No harness is called {}; {known}", q.name),
        ));
    }
    let used = used(next, &q.name);
    if !used.is_empty() {
        let message = format!("{} is still used by {}", q.name, used.join(", "));
        return Err(bad("name", message));
    }
    Arc::make_mut(next).harnesses.remove(&q.name);
    Ok(json!({}))
}
fn list(p: &Project) -> Value {
    let one = |(name, list): (&String, &String)| {
        let members = cc_net::harness_members(&p.harnesses, list).unwrap_or_default();
        let defined: Vec<&str> = list.split(' ').collect();
        json!({"name": name, "defined": defined, "members": members, "used_by": used(p, name)})
    };
    json!({"harnesses": p.harnesses.iter().map(one).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use cc_model::*;
    use serde_json::{Value, json};

    fn ok(s: &mut Session, id: &str, v: Value) -> Value {
        s.execute(id, &v).unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }
    fn at(x: i64, y: i64) -> Value {
        json!({"x": x * 1_270_000, "y": y * 1_270_000})
    }
    fn part(s: &mut Session, sheet: &Value, name: &str, y: i64, net: &str) {
        let q = json!({"part": "R", "designator": name, "value": "1k", "at": at(40, y), "sheet": sheet});
        ok(s, "schematic.place", q);
        let q = json!({"name": net, "pins": [format!("{name}.1")]});
        ok(s, "schematic.net", q);
    }
    #[test]
    fn one_wire_and_one_port_carry_every_signal() {
        let mut s = Session::new(Project::default());
        ok(&mut s, "project.new", json!({}));
        let q = json!({"name": "SPI", "members": ["SCK", "MOSI", "MISO", "D[0..1]"]});
        let made = ok(&mut s, "harness.set", q);
        assert_eq!(made["members"], json!(["SCK", "MOSI", "MISO", "D0", "D1"]));
        let q = json!({"name": "MEM", "at": at(0, 100)});
        let sheet = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
        let root = json!(s.project().root);
        for (i, m) in ["SCK", "MOSI", "MISO", "D0", "D1"].iter().enumerate() {
            let y = 10 * i as i64;
            part(&mut s, &root, &format!("R1{i}"), y, &format!("MAIN.{m}"));
            part(&mut s, &sheet, &format!("R2{i}"), y, &format!("CARD.{m}"));
        }
        let q = json!({"sheet": sheet, "name": "CARD{SPI}", "at": at(0, 105)});
        ok(&mut s, "schematic.sheet_port", q);
        let q = json!({"path": [at(0, 105), at(-20, 105)], "net_name": "MAIN{SPI}"});
        ok(&mut s, "schematic.wire", q);
        let nets = cc_net::extract(s.project()).0;
        for i in 0..5 {
            let p = s.project();
            let on = |name: String| {
                let id = p.symbols().find(|x| x.1.designator == name).unwrap().0;
                let has =
                    |n: &&cc_net::Net| n.pins.iter().any(|x| x.1.symbol == id && x.1.pin == "1");
                nets.iter().find(has).unwrap().name.0.clone()
            };
            let (a, b) = (on(format!("R1{i}")), on(format!("R2{i}")));
            assert_eq!(a, b);
            assert!(a.starts_with("MAIN."), "{a}");
        }
        let odd = |s: &Session| -> Vec<Finding> {
            let all = cc_net::erc(s.project()).into_iter();
            all.filter(|f| f.code.contains("harness") || f.code.contains("bus"))
                .collect()
        };
        assert_eq!(odd(&s), []);
        let e = s.execute("harness.delete", &json!({"name": "SPI"}));
        assert!(e.unwrap_err().message.contains("CARD{SPI}"));
        // One signal more: nothing is on it, and that is said.
        let q = json!({"name": "SPI", "members": ["SCK", "MOSI", "MISO", "D[0..1]", "CS"]});
        ok(&mut s, "harness.set", q);
        let all = odd(&s);
        assert!(all.iter().any(|f| f.message.contains("CS")), "{all:?}");
        ok(
            &mut s,
            "schematic.net",
            json!({"name": "GND", "pins": ["R10.2", "R20.2"]}),
        );
        let deck = ok(&mut s, "sim.deck", json!({}))["deck"].to_string();
        assert!(deck.to_lowercase().contains("sck"), "{deck}");
        for q in [
            json!({"name": "A B", "members": ["X"]}),
            json!({"name": "A", "members": []}),
            json!({"name": "A", "members": ["X", "X"]}),
            json!({"name": "A", "members": ["X{A}"]}),
            json!({"name": "A", "members": ["X{B}"]}),
            json!({"name": "A", "members": ["D[0..999]"]}),
        ] {
            assert!(s.execute("harness.set", &q).is_err(), "{q}");
        }
        let dir = std::env::temp_dir().join(format!("cc-harness-{}", std::process::id()));
        io::save(s.project(), &dir).unwrap();
        assert_eq!(io::load(&dir).unwrap(), **s.project());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
