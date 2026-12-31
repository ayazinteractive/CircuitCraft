//! Several copies of the board on one panel for the assembly house.
use crate::outputs::{State, step, unknown_parts, write_folder};
use crate::run::{Empty, Res, bad, board, err, failed, params, parse};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

params! {
    Set { columns: Option<u32>, rows: Option<u32>, gap: Option<Nm>, rails: Option<RailsP>, turn: Option<bool>, separation: Option<Separation>, tabs: Option<TabsP>, tooling: Option<Nm>, fiducials: Option<bool>, text: Option<bool>, limit: Option<Pt> }
    RailsP { top: Option<Nm>, bottom: Option<Nm>, left: Option<Nm>, right: Option<Nm> }
    TabsP { width: Option<Nm>, count: Option<u32>, hole: Option<Nm>, pitch: Option<Nm> }
    ExportP { path: PathBuf, #[serde(default)] overwrite: bool, #[serde(default)] force: bool }
}
/// The fields that `panel.set` and `panel.auto` share.
macro_rules! schema {
    ($about:literal, $more:literal, $end:literal) => {
        concat!(
            r#"{"type":"object","description":""#,
            $about,
            r#" Lengths in nm. What is left out stays as it is, or gets a default that suits the board","properties":{"#,
            $more,
            r#""gap":{"type":"integer","description":"Between boards and to the rails; default 0 for v_score, 2000000 for tabs"},"rails":{"type":"object","description":"Strips around the boards, 0 for none; default 5000000 at the top and bottom","properties":{"top":{"type":"integer"},"bottom":{"type":"integer"},"left":{"type":"integer"},"right":{"type":"integer"}},"additionalProperties":false},"turn":{"type":"boolean","description":"Turn every second board by 180 degrees"},"separation":{"enum":["v_score","tabs"],"description":"v_score needs a rectangular board; tabs are routed and have a row of small holes"},"tabs":{"type":"object","properties":{"width":{"type":"integer"},"count":{"type":"integer","description":"On each side; short sides get fewer"},"hole":{"type":"integer","description":"Diameter"},"pitch":{"type":"integer","description":"Between the centers of the holes"}},"additionalProperties":false},"tooling":{"type":"integer","description":"Diameter of the tooling holes, 0 for none"},"fiducials":{"type":"boolean"},"text":{"type":"boolean","description":"Name, revision and date on the rail"},"limit":{"type":"object","description":"The largest panel the fab takes, in either orientation","properties":{"x":{"type":"integer"},"y":{"type":"integer"}},"required":["x","y"],"additionalProperties":false}},"additionalProperties":false"#,
            $end
        )
    };
}
macro_rules! command {
    ($id:literal, $label:literal, $icon:literal, $effect:ident, $input:expr) => {
        CommandSpec {
            id: $id,
            label: $label,
            icon: $icon,
            shortcut: None,
            effect: Effect::$effect,
            input: $input,
        }
    };
}
pub const COMMANDS: &[CommandSpec] = &[
    command!(
        "panel.set",
        "Set up panel",
        "table",
        Edit,
        schema!(
            "Puts copies of the board on one panel; the answer has its size, the share that is board, and the findings.",
            r#""columns":{"type":"integer","minimum":1},"rows":{"type":"integer","minimum":1},"#,
            "}"
        )
    ),
    command!(
        "panel.auto",
        "Fill panel",
        "table",
        Edit,
        schema!(
            "Puts as many boards as fit on the largest panel of the fab: limit, such as 100 x 100 mm.",
            "",
            r#","required":["limit"]}"#
        )
    ),
    command!(
        "panel.check",
        "Check panel",
        "check",
        Read,
        r#"{"type":"object","description":"Size and use of the panel, and what is too close to a V-score or a tab, hangs over a neighbour or does not fit","properties":{},"additionalProperties":false}"#
    ),
    command!(
        "panel.remove",
        "Remove panel",
        "delete",
        Edit,
        r#"{"type":"object","description":"Back to the single board","properties":{},"additionalProperties":false}"#
    ),
    command!(
        "export.panel",
        "Export panel",
        "gerber",
        File,
        r#"{"type":"object","properties":{"path":{"type":"string","description":"Folder for the panel: gerber/ with drill, paste and V-score files, fab/ with IPC-2581 and ODB++ (one step for the board and one that repeats it), assembly/ with parts list, pick and place (R1 on the second board is R1_2) and a STEP model, docs/panel.pdf. left_out names what is missing in them"},"overwrite":{"type":"boolean"},"force":{"type":"boolean","description":"Export even if the board is not ready or panel.check has errors"}},"required":["path"],"additionalProperties":false}"#
    ),
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "panel.set" => parse(v).and_then(|q| set(next, q)),
        "panel.auto" => parse(v).and_then(|q| auto(next, q)),
        "panel.check" => parse::<Empty>(v).and_then(|_| {
            board(next)?;
            Ok(report(&cc_fab::panel_plan(next).map_err(failed)?))
        }),
        "panel.remove" => parse::<Empty>(v).map(|_| {
            if next.panel.is_some() {
                Arc::make_mut(next).panel = None;
            }
            json!({})
        }),
        "export.panel" => parse(v).and_then(|q| export(next, q, access)),
        _ => return None,
    })
}
fn report(plan: &cc_fab::Plan) -> Value {
    json!({"panel": plan.panel, "size": plan.size, "boards": plan.boards.len(), "utilisation": plan.used, "findings": plan.findings})
}
/// The panel with the given fields changed; it is not in the project yet.
fn changed(p: &Project, q: Set) -> Res<Panel> {
    board(p)?;
    let mut out = match p.panel {
        Some(old) => old,
        None => cc_fab::panel_default(p).map_err(failed)?,
    };
    if let Some(s) = q.separation.filter(|s| *s != out.separation) {
        out.separation = s;
        out.gap = match s {
            Separation::VScore => Nm(0),
            Separation::Tabs => Panel::default().gap,
        };
    }
    fn put<T>(to: &mut T, v: Option<T>) {
        if let Some(v) = v {
            *to = v;
        }
    }
    put(&mut out.columns, q.columns);
    put(&mut out.rows, q.rows);
    put(&mut out.gap, q.gap);
    put(&mut out.turn, q.turn);
    put(&mut out.tooling, q.tooling);
    put(&mut out.fiducials, q.fiducials);
    put(&mut out.text, q.text);
    if let Some(r) = q.rails {
        put(&mut out.rails.top, r.top);
        put(&mut out.rails.bottom, r.bottom);
        put(&mut out.rails.left, r.left);
        put(&mut out.rails.right, r.right);
    }
    if let Some(t) = q.tabs {
        put(&mut out.tabs.width, t.width);
        put(&mut out.tabs.count, t.count);
        put(&mut out.tabs.hole, t.hole);
        put(&mut out.tabs.pitch, t.pitch);
    }
    out.limit = q.limit.or(out.limit);
    Ok(out)
}
fn keep(next: &mut Arc<Project>, panel: Panel) -> Res<Value> {
    Arc::make_mut(next).panel = Some(panel);
    // An arrangement that cannot be made is refused here.
    Ok(report(&cc_fab::panel_plan(next).map_err(failed)?))
}
fn set(next: &mut Arc<Project>, q: Set) -> Res<Value> {
    let panel = changed(next, q)?;
    keep(next, panel)
}
fn auto(next: &mut Arc<Project>, q: Set) -> Res<Value> {
    for (name, v) in [("columns", q.columns), ("rows", q.rows)] {
        if v.is_some() {
            return Err(bad(
                name,
                format!("panel.auto finds the {name} itself; use panel.set to choose them"),
            ));
        }
    }
    let limit = q.limit.ok_or_else(|| {
        bad(
            "limit",
            "Give the largest panel, such as {\"x\": 100000000, \"y\": 100000000}",
        )
    })?;
    let panel = changed(next, q)?;
    let panel = cc_fab::panel_auto(next, panel, limit).map_err(failed)?;
    keep(next, panel)
}
type Files = Vec<(String, Vec<u8>)>;
/// The files of the panel, named below a folder of their own. `export.all` can add them to the rest.
/// Last come sentences about what is not in them.
pub(crate) fn files(
    p: &Project,
    force: bool,
    access: &Access,
) -> Res<(cc_fab::Plan, Files, Vec<String>)> {
    board(p)?;
    let (plan, mut files) = cc_fab::panel_files(p).map_err(failed)?;
    if !force && let Some(first) = plan.errors().next() {
        return Err(err(
            "not_ready",
            format!(
                "The panel is not ready: {} (errors: {}); see panel.check. Or pass force: true to export anyway",
                first.message,
                plan.errors().count()
            ),
        ));
    }
    let missing = plan.findings.iter().filter(|f| f.code == "panel.exchange");
    let mut left_out: Vec<String> = missing.map(|f| format!("fab: {}", f.message)).collect();
    // Nobody makes the panel from this one, so it never holds back the rest.
    let name = "assembly/panel.step";
    let whole = cc_fab::panel_board(p).map_err(failed)?;
    match step(p, &whole, access, true, false) {
        Ok(made) => {
            // Every copy lacks the same models; the first one tells.
            let first = made.missing.iter().filter_map(|m| {
                let part = m.designator.strip_suffix("_1")?;
                Some(format!("{name}: {part} is not in it, {}", m.reason))
            });
            left_out.extend(first);
            left_out.extend(made.notes.iter().map(|n| format!("{name}: {n}")));
            if !plan.score.is_empty() {
                left_out.push(format!("{name}: the V-score grooves are not cut"));
            }
            files.push((name.into(), made.bytes));
        }
        Err(e) if e.code == "cancelled" => return Err(e),
        Err(e) => left_out.push(format!("{name}: {}", e.message)),
    }
    Ok((plan, files, left_out))
}
fn export(p: &Project, q: ExportP, access: &Access) -> Res<Value> {
    board(p)?;
    let state = State::of(p, &cc_drc::Drc::new(p), access)?;
    if !q.force {
        state.ready()?;
    }
    let (plan, files, left_out) = files(p, q.force, access)?;
    let dir = access.check(&q.path)?;
    let folders = ["gerber", "fab", "assembly", "docs"];
    let made = write_folder(access, &dir, files, &folders, q.overwrite)?;
    let mut out = report(&plan);
    out["files"] = made["files"].clone();
    out["other_files"] = made["other_files"].clone();
    out["left_out"] = json!(left_out);
    state.tell(&mut out);
    if let Some(text) = unknown_parts(p) {
        out["parts_note"] = json!(text);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    #[test]
    fn a_panel_is_set_filled_checked_and_exported() {
        let mut s = Session::new(samples::divider());
        s.execute("route.auto", &json!({})).unwrap();
        assert!(
            s.execute("panel.check", &json!({}))
                .unwrap_err()
                .message
                .contains("panel.set")
        );
        let depth = s.undo_depth();
        let v = s
            .execute(
                "panel.set",
                &json!({"columns": 3, "rails": {"left": 6_000_000}}),
            )
            .unwrap();
        assert_eq!((v["boards"].as_u64(), s.undo_depth()), (Some(6), depth + 1));
        let q = s.project().panel.unwrap();
        // What was not given is the default, also inside `rails`.
        assert_eq!(
            (q.separation, q.rails.top, q.rails.left),
            (Separation::VScore, Nm(5_000_000), Nm(6_000_000))
        );
        for (wrong, text) in [
            (json!({"rows": 0}), "1 to 400"),
            (json!({"rails": {"middle": 1}}), "middle"),
            (json!({"separation": "saw"}), "v_score"),
            (json!({"separation": "tabs", "gap": 100}), "router"),
            (
                json!({"separation": "tabs", "tabs": {"pitch": 500_000}}),
                "distance",
            ),
        ] {
            let e = s.execute("panel.set", &wrong).unwrap_err();
            assert!(e.message.contains(text), "{e:?}");
        }
        assert_eq!(s.project().panel, Some(q));
        assert!(
            s.execute("panel.auto", &json!({"rows": 2}))
                .unwrap_err()
                .message
                .contains("panel.set")
        );
        assert_eq!(
            s.execute("panel.auto", &json!({}))
                .unwrap_err()
                .field
                .as_deref(),
            Some("limit")
        );
        let limit = json!({"limit": {"x": 100_000_000, "y": 100_000_000}, "separation": "tabs"});
        let v = s.execute("panel.auto", &limit).unwrap();
        assert!(
            v["boards"].as_u64() >= Some(2) && v["utilisation"].as_f64() > Some(0.4),
            "{v}"
        );
        assert_eq!(s.project().panel.unwrap().gap, Nm(2_000_000));

        // It is in the file, and a project without a panel does not mention one.
        let dir = std::env::temp_dir().join(format!("cc-panel-{}", std::process::id()));
        let saved = s.execute("project.save", &json!({"path": dir.join("p")}));
        saved.unwrap();
        assert_eq!(io::load(&dir.join("p")).unwrap().panel, s.project().panel);
        let out = json!({"path": dir.join("fab")});
        let v = s.execute("export.panel", &out).unwrap();
        assert!(
            v["files"]
                .as_array()
                .unwrap()
                .contains(&json!("gerber/drill-npth.drl")),
            "{v}"
        );
        assert_eq!(s.execute("export.panel", &out).unwrap_err().code, "exists");
        // Too large for the fab.
        s.execute("panel.set", &json!({"rows": 9})).unwrap();
        let mut out = json!({"path": dir.join("fab"), "overwrite": true});
        let e = s.execute("export.panel", &out).unwrap_err();
        assert!(
            e.code == "not_ready" && e.message.contains("larger than"),
            "{e:?}"
        );
        out["force"] = json!(true);
        std::fs::write(dir.join("fab/gerber/v-score.gbr"), "old").unwrap();
        let v = s.execute("export.panel", &out).unwrap();
        assert_eq!(v["other_files"], json!(["gerber/v-score.gbr"]));
        s.execute("panel.remove", &json!({})).unwrap();
        s.execute("project.save", &json!({"path": dir.join("q")}))
            .unwrap();
        let text = std::fs::read_to_string(dir.join("q/project.ccraft")).unwrap();
        assert!(!text.contains("panel"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_panel_is_one_body_with_the_models_of_every_copy() {
        let dir = std::env::temp_dir().join(format!("cc-panel-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The bare board serves as the model of R1.
        let mut s = Session::new(samples::divider());
        s.execute("route.auto", &json!({})).unwrap();
        let model = dir.join("model.step");
        let v = json!({"path": model, "parts": false});
        s.execute("export.step", &v).unwrap();
        let mut p = (**s.project()).clone();
        let b = p.board.as_mut().unwrap();
        let f = b
            .footprints
            .values_mut()
            .find(|f| f.designator == "R1")
            .unwrap();
        f.footprint.models = vec![Model3d {
            path: model.display().to_string(),
            offset: [0.0; 3],
            scale: [1.0; 3],
            rotate: [0.0; 3],
        }];
        let mut s = Session::new(p);
        for (separation, holes) in [("tabs", true), ("v_score", false)] {
            let v = json!({"separation": separation, "columns": 2, "rows": 1, "turn": true});
            let size = s.execute("panel.set", &v).unwrap()["size"].clone();
            let out = dir.join(separation);
            let v = s
                .execute("export.panel", &json!({"path": out, "force": true}))
                .unwrap();
            let left = v["left_out"].to_string();
            // Told once for both copies, and nothing about the part that has a model.
            assert_eq!(left.matches("R2 is not in it").count(), 1, "{left}");
            assert!(
                !left.contains("R1 ") && left.contains("grooves") != holes,
                "{left}"
            );
            let file = out.join("assembly/panel.step");
            let text = std::fs::read_to_string(&file).unwrap();
            assert_eq!(text.matches("'R1_1'").count() > 0, text.contains("'R1_2'"));
            let all = cc_step::read(&file, 0.05).unwrap();
            let span = |k: usize| {
                let v = || {
                    all.iter()
                        .flat_map(|t| t.at.iter().map(move |q| f64::from(q[k])))
                };
                (v().fold(f64::MAX, f64::min), v().fold(f64::MIN, f64::max))
            };
            // The plate itself is as large as the panel; the models reach further.
            let plate = |k: usize| size[["x", "y"][k]].as_f64().unwrap() / 1e6;
            assert!(
                span(0).1 - span(0).0 >= plate(0) - 0.01
                    && span(1).1 - span(1).0 >= plate(1) - 0.01
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_panel_is_as_ready_as_its_board() {
        let dir = std::env::temp_dir().join(format!("cc-panel-ready-{}", std::process::id()));
        // Nothing is routed yet.
        let mut s = Session::new(samples::divider());
        let open = s.execute("drc.run", &json!({})).unwrap()["unrouted"].clone();
        assert!(open.as_u64() > Some(0));
        s.execute("panel.set", &json!({})).unwrap();
        let mut q = json!({"path": dir});
        let e = s.execute("export.panel", &q).unwrap_err();
        assert!(
            e.code == "not_ready" && e.message.contains("unrouted connections"),
            "{e:?}"
        );
        assert!(!dir.exists());
        q["force"] = json!(true);
        let v = s.execute("export.panel", &q).unwrap();
        assert_eq!(v["unrouted"], open);
        // This one has no force, so its answer says it.
        let q = json!({"path": dir.join("g")});
        let v = s.execute("export.gerber", &q).unwrap();
        assert_eq!((&v["unrouted"], &v["drc_errors"]), (&open, &json!(0)));
        assert!(v["note"].as_str().unwrap().contains("not ready"), "{v}");
        // Without a schematic the lists say what they lack.
        let mut p = (**s.project()).clone();
        p.sheets.clear();
        let b = p.board.as_mut().unwrap();
        b.footprints.values_mut().for_each(|f| f.symbol = None);
        let v = Session::new(p).execute("export.bom", &json!({})).unwrap();
        let note = v["note"].as_str().unwrap();
        assert!(note.contains("no value") && note.contains("R1"), "{v}");
        assert!(v["csv"].as_str().unwrap().contains("R1"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
