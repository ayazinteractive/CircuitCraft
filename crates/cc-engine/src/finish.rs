//! What the maker does with the bare board: solder mask on vias, filled holes, colour and pad finish.
use crate::run::{Res, bad, board_mut, params, parse};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::sync::Arc;

/// The schema of `FinishP`.
macro_rules! finish_schema {
    () => {
        r#"{"type":"object","description":"What is left out stays; default goes back to what the net class and then the board say. front and back: covered with solder mask or open. hole is a note to the maker, for vias that solder must not run into: plugged is IPC-4761 type III or IV, filled type V or VI, capped (filled and plated over) type VII","properties":{"front":{"enum":["covered","open","default"]},"back":{"enum":["covered","open","default"]},"hole":{"enum":["empty","plugged","filled","capped","default"]}},"additionalProperties":false}"#
    };
}
pub(crate) use finish_schema;
pub const COMMANDS: &[CommandSpec] = &[CommandSpec {
    id: "board.finish",
    label: "Board finish",
    icon: "layer",
    shortcut: None,
    effect: Effect::Edit,
    input: concat!(
        r#"{"type":"object","description":"How the maker finishes the board; what is left out stays. vias holds for every via that does not say otherwise and has no net class that does. height_limit is the most a part may stand above its side of the board, in nm; 0 removes it","properties":{"vias":"#,
        finish_schema!(),
        r#","mask":{"enum":["green","black","white","blue","red"],"description":"Solder mask color"},"pads":{"enum":["gold","tin"]},"height_limit":{"type":"integer","minimum":0,"maximum":1000000000}},"additionalProperties":false}"#
    ),
}];
params! {
    FinishP { front: Option<String>, back: Option<String>, hole: Option<String> }
    BoardP { vias: Option<FinishP>, mask: Option<String>, pads: Option<String>, height_limit: Option<Nm> }
}
/// One of the words, or an error that names them all.
fn word<T: Copy>(field: &str, given: &str, all: &[(&str, T)]) -> Res<T> {
    let found = all.iter().find(|w| w.0 == given);
    found.map(|w| w.1).ok_or_else(|| {
        let names: Vec<_> = all.iter().map(|w| w.0).collect();
        bad(
            field,
            format!("{given:?} is not one of {}", names.join(", ")),
        )
    })
}
impl FinishP {
    /// `field`: the parameter it came in.
    pub fn apply(&self, field: &str, to: &mut ViaFinish) -> Res<()> {
        let covers = [
            ("covered", Some(Cover::Covered)),
            ("open", Some(Cover::Open)),
            ("default", None),
        ];
        let holes = [
            ("empty", Some(Hole::Empty)),
            ("plugged", Some(Hole::Plugged)),
            ("filled", Some(Hole::Filled)),
            ("capped", Some(Hole::Capped)),
            ("default", None),
        ];
        if let Some(v) = &self.front {
            to.front = word(&format!("{field}.front"), v, &covers)?;
        }
        if let Some(v) = &self.back {
            to.back = word(&format!("{field}.back"), v, &covers)?;
        }
        if let Some(v) = &self.hole {
            to.hole = word(&format!("{field}.hole"), v, &holes)?;
        }
        Ok(())
    }
}
/// The finish a new via starts with.
pub(crate) fn given(q: &Option<FinishP>) -> Res<ViaFinish> {
    let mut f = ViaFinish::default();
    if let Some(q) = q {
        q.apply("finish", &mut f)?;
    }
    Ok(f)
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, _access: &Access) -> Option<Res<Value>> {
    (id == "board.finish").then(|| parse(v).and_then(|q| board_finish(next, &q)))
}
fn board_finish(next: &mut Arc<Project>, q: &BoardP) -> Res<Value> {
    let f = &mut board_mut(next)?.finish;
    if let Some(v) = &q.vias {
        v.apply("vias", &mut f.vias)?;
    }
    if let Some(v) = &q.mask {
        let all = [
            ("green", MaskColor::Green),
            ("black", MaskColor::Black),
            ("white", MaskColor::White),
            ("blue", MaskColor::Blue),
            ("red", MaskColor::Red),
        ];
        f.mask = Some(word("mask", v, &all)?);
    }
    if let Some(v) = &q.pads {
        let all = [("gold", PadFinish::Gold), ("tin", PadFinish::Tin)];
        f.pads = Some(word("pads", v, &all)?);
    }
    if let Some(v) = q.height_limit {
        if !(0..=1_000_000_000).contains(&v.0) {
            return Err(bad("height_limit", "Give 0 for no limit, or up to 1 m"));
        }
        f.height_limit = Some(v).filter(|v| v.0 > 0);
    }
    Ok(json!({"finish": f, "vias": f.vias.done().words()}))
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use cc_model::*;
    use serde_json::json;

    #[test]
    fn finish_of_board_class_and_vias() {
        let mut s = Session::new(samples::divider());
        let mut run = |id: &str, v| s.execute(id, &v).map(|r| (r, s.project().clone()));
        let at = json!({"x": 20_000_000, "y": 27_000_000});
        let q = json!({"at": at, "net": "in", "finish": {"front": "open"}});
        let id = run("route.via", q).unwrap().0["id"].clone();
        let of = |p: &Project| {
            let b = p.board.as_ref().unwrap();
            p.via_rules().of(b.vias.values().next().unwrap())
        };
        let open = json!({"vias": {"back": "open", "hole": "filled"}, "mask": "blue", "height_limit": 5_000_000});
        let (r, p) = run("board.finish", open).unwrap();
        assert_eq!((of(&p).open, of(&p).hole), ([true, true], Hole::Filled));
        assert_eq!(
            r["vias"],
            "Filled, covered on the front only (IPC-4761 type VI-a)"
        );
        let f = p.board.as_ref().unwrap().finish;
        assert_eq!(f.mask, Some(MaskColor::Blue));
        assert_eq!(f.height_limit, Some(Nm(5_000_000)));
        let class = json!({"name": "A", "nets": ["in"], "limits": {}, "vias": {"back": "covered"}});
        let (r, p) = run("class.set", class).unwrap();
        assert_eq!(of(&p).open, [true, false]);
        // A class that is set again without them keeps its vias.
        let class = json!({"id": r["id"], "name": "B", "nets": ["in"], "limits": {}});
        assert_eq!(of(&run("class.set", class).unwrap().1).open, [true, false]);
        let items = json!([{"Via": id}]);
        let q = json!({"items": items, "finish": {"front": "default", "hole": "capped"}});
        let (_, p) = run("route.set", q).unwrap();
        assert_eq!((of(&p).open, of(&p).hole), ([false, false], Hole::Capped));
        let (_, p) = run("board.finish", json!({"height_limit": 0})).unwrap();
        assert_eq!(p.board.as_ref().unwrap().finish.height_limit, None);

        let e = run(
            "route.set",
            json!({"items": items, "finish": {"back": "shut"}}),
        )
        .unwrap_err();
        assert_eq!(e.field.as_deref(), Some("finish.back"));
        assert!(e.message.contains("covered, open, default"));
        assert!(run("board.finish", json!({"mask": "pink"})).is_err());
        assert!(run("board.finish", json!({"vias": {"top": "open"}})).is_err());
    }
}
