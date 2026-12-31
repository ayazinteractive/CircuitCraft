//! Parts on their way to a place: moved with their tracks, picked up one after another, or placed by the program.
use super::*;
use cc_engine::Access;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// What the preview of a drag was worked out for.
type Key = (Arc<Project>, Vec<Item>, Pt, bool);
struct Placing {
    base: Arc<Project>,
    cancel: Cancel,
    rx: Receiver<Result<(cc_engine::Session, Value), String>>,
}
#[derive(Default)]
pub struct Parts {
    preview: Option<(Key, Option<Arc<Project>>)>,
    job: Option<Placing>,
    /// The parts that follow the one at the pointer.
    queue: Vec<FootprintId>,
    /// Undo steps when the part at the pointer was picked up.
    depth: usize,
    /// The parts outside the board, and the project that is true for.
    unplaced: Option<(Arc<Project>, Arc<Vec<FootprintId>>)>,
    /// Alt is down: this time tracks do what the preference does not say.
    pub other: bool,
}
fn with_tracks(s: &AppState) -> bool {
    s.prefs.drag_tracks != local(|l| l.parts.other)
}
fn command(list: &[Item], by: Pt, turns: usize, tracks: bool) -> Value {
    json!({"items": list, "by": by, "quarter_turns": turns % 4, "tracks": tracks})
}
/// Says which pads lost their track.
pub fn tell(s: &mut AppState, v: &Value) {
    let names = v["left_behind"].as_array().into_iter().flatten();
    let names: Vec<_> = names.filter_map(Value::as_str).collect();
    if let [first, ..] = names.as_slice() {
        s.notice = Some(match names.len() {
            1 => format!("The track on {first} stayed where it was"),
            n => format!(
                "The tracks on {n} pads stayed where they were: {}",
                names[..n.min(4)].join(", ")
            ),
        });
    } else if let Some(open) = v["opened"].as_array() {
        let nets: Vec<_> = open.iter().filter_map(Value::as_str).collect();
        s.notice = Some(format!("A connection was cut: {}", nets.join(", ")));
    }
}
/// Moves and turns the items as one group. true: done.
pub fn shift(s: &mut AppState, list: &[Item], by: Pt, turns: usize) -> bool {
    if !list.iter().any(|i| matches!(i, Item::Footprint(_))) {
        return s
            .run("edit.move", json!({"items": list, "by": by}))
            .is_some();
    }
    let q = command(list, by, turns, with_tracks(s));
    let v = s.run("board.shift", q);
    if let Some(v) = &v {
        tell(s, v);
    }
    v.is_some()
}
/// Shows the board as the drag would leave it: the command itself runs on a copy.
pub fn preview(s: &mut AppState) {
    let list: Vec<Item> = items(s);
    let moved = |i: &Item| matches!(i, Item::Footprint(_));
    let by = s.board.offset().filter(|by| *by != Pt::default());
    let Some(by) = by.filter(|_| list.iter().any(moved)) else {
        s.board.clashes.clear();
        s.board.overlaps.clear();
        local(|l| l.parts.preview = None);
        return;
    };
    let key = (s.session.project().clone(), list, by, with_tracks(s));
    let known = local(|l| l.parts.preview.take()).filter(|((p, i, b, t), _)| {
        Arc::ptr_eq(p, &key.0) && (i, b, t) == (&key.1, &key.2, &key.3)
    });
    let shown = known.map(|k| k.1).unwrap_or_else(|| {
        let mut copy = s.session.clone();
        let v = copy
            .execute("board.shift", &command(&key.1, key.2, 0, key.3))
            .ok()?;
        let read = |k: &str| v[k].clone();
        s.board.clashes = serde_json::from_value(read("clashes")).unwrap_or_default();
        let pairs: Vec<[FootprintId; 2]> =
            serde_json::from_value(read("overlaps")).unwrap_or_default();
        s.board.overlaps = pairs.into_iter().flatten().collect();
        // The copper areas are poured when the part is down; until then their old copper is shown.
        let mut p = (**copy.project()).clone();
        if let (Some(b), Some(was)) = (&mut p.board, &key.0.board) {
            // Teardrops are made again too; the old ones would hang in the air.
            let nets: BTreeSet<_> = (key.1.iter())
                .filter_map(|i| match i {
                    Item::Footprint(id) => was.footprints.get(id),
                    _ => None,
                })
                .flat_map(|f| f.nets.values())
                .collect();
            let gone = |z: &Zone| z.net.as_ref().is_some_and(|n| nets.contains(n));
            b.zones.retain(|_, z| !(board::is_teardrop(z) && gone(z)));
            for (id, z) in &mut b.zones {
                if let Some(old) = was.zones.get(id).filter(|o| o.outline == z.outline) {
                    z.filled_at = old.filled_at;
                }
            }
        }
        Some(Arc::new(p))
    });
    s.board.preview = shown.clone();
    local(|l| l.parts.preview = Some((key, shown)));
}

/// The parts that are not on the board yet, in the order of the schematic.
pub fn unplaced(s: &AppState) -> Arc<Vec<FootprintId>> {
    let p = s.session.project();
    let known = local(|l| l.parts.unplaced.clone()).filter(|k| Arc::ptr_eq(&k.0, p));
    known.map(|k| k.1).unwrap_or_else(|| {
        let v = Arc::new(cc_engine::unplaced(p));
        local(|l| l.parts.unplaced = Some((p.clone(), v.clone())));
        v
    })
}
/// Hangs one part after the other on the pointer: `first`, or what is selected here or in the schematic, or all that
/// are not on the board yet.
pub fn pick_up(s: &mut AppState, first: Option<FootprintId>) {
    let all = unplaced(s);
    let p = s.session.project().clone();
    let own = footprints(s);
    let from_sheet: Vec<_> = crate::schematic::selected_here(s)
        .into_iter()
        .filter_map(|id| p.expanded().footprint_of(id))
        .collect();
    let some = |v: &[FootprintId]| -> Vec<FootprintId> {
        all.iter().filter(|id| v.contains(id)).copied().collect()
    };
    let mut queue = [some(&own), some(&from_sheet), all.to_vec()]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    if let Some(id) = first {
        // From this one on.
        let at = all.iter().position(|x| *x == id);
        queue = at.map_or(vec![id], |i| all[i..].to_vec());
    }
    if queue.is_empty() {
        s.notice = Some("Every part is on the board already".into());
        return;
    }
    queue.reverse();
    local(|l| l.parts.queue = queue);
    next(s);
}
/// Takes the next part of the queue, or ends the tool.
fn next(s: &mut AppState) {
    let b = s.session.project().board.clone();
    let there = |id: &FootprintId| {
        let f = b.as_ref().and_then(|b| b.footprints.get(id));
        f.is_some_and(|f| !f.locked)
    };
    let id = local(|l| std::iter::from_fn(|| l.parts.queue.pop()).find(there));
    match id {
        Some(id) => {
            tools::start(s, "place");
            local(|l| l.parts.depth = s.session.undo_depth());
            s.board.selected = vec![Item::Footprint(id)];
        }
        None => tools::stop(s),
    }
}
/// Puts the part at the pointer down.
pub fn put(s: &mut AppState, at: Pt) {
    let p = s.session.project().clone();
    let part = footprints(s).first().copied();
    let from = part.and_then(|id| Some((id, p.board.as_ref()?.footprints.get(&id)?.at)));
    if let Some((id, from)) = from
        && shift(s, &[Item::Footprint(id)], at - from, 0)
    {
        // Turned at the pointer and put down: one step.
        let start = local(|l| l.parts.depth);
        if s.session.undo_depth() > start + 1 {
            s.session.squash(start);
        }
        next(s);
    }
}
/// How many parts wait behind the one at the pointer.
pub fn waiting() -> usize {
    local(|l| l.parts.queue.len())
}

/// Starts the automatic placement of the selected parts, or of all that are free.
pub fn place(s: &mut AppState) {
    if s.work.is_some() || local(|l| l.parts.job.is_some()) {
        s.notice = Some("Another job is running. Wait for it to finish or cancel it.".into());
        return;
    }
    let mut q = json!({});
    let picked: Vec<_> = footprints(s).into_iter().map(Item::Footprint).collect();
    if !picked.is_empty() {
        q["items"] = json!(picked);
    }
    let (tx, rx) = channel();
    let cancel = Cancel::default();
    let access = Access {
        cancel: cancel.clone(),
        ..Default::default()
    };
    let mut copy = s.session.clone();
    std::thread::spawn(move || {
        let r = copy.execute_with("board.place", &q, &access);
        let _ = tx.send(r.map(|v| (copy, v)).map_err(|e| e.message));
    });
    let base = s.session.project().clone();
    local(|l| l.parts.job = Some(Placing { base, cancel, rx }));
}
/// "Placing…" or "Stopping…" while the job runs.
pub fn busy() -> Option<&'static str> {
    local(|l| {
        let j = l.parts.job.as_ref()?;
        let stopping = j.cancel.is_cancelled();
        Some(if stopping {
            "Stopping…"
        } else {
            "Placing… Click to cancel"
        })
    })
}
pub fn cancel() {
    local(|l| {
        if let Some(j) = &l.parts.job {
            j.cancel.cancel();
        }
    });
}
/// Takes over a finished placement. Call every frame.
pub fn poll(ctx: &egui::Context, s: &mut AppState) {
    let Some(job) = local(|l| l.parts.job.take()) else {
        return;
    };
    let r = match job.rx.try_recv() {
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
            local(|l| l.parts.job = Some(job));
            return;
        }
        Err(TryRecvError::Disconnected) => Err("The placement stopped unexpectedly".into()),
        Ok(r) => r,
    };
    let same = Arc::ptr_eq(&job.base, s.session.project());
    s.notice = Some(match r {
        _ if !same => "The project changed meanwhile. Place the parts again.".into(),
        Err(e) => e,
        Ok((done, v)) => {
            s.session = done;
            s.board.fitted = false;
            let names = |k: &str| {
                let v = v[k].as_array().into_iter().flatten();
                v.filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
            };
            let mut text = format!(
                "{} placed: a starting point to go on from by hand.",
                cc_look::text::count(v["placed"].as_u64().unwrap_or(0) as usize, "part")
            );
            let (left, stay) = (names("unplaced"), names("skipped"));
            if !left.is_empty() {
                text += &format!(" No room for {left}.");
            }
            if !stay.is_empty() {
                text += &format!(" Locked or with tracks, so not moved: {stay}.");
            }
            text
        }
    });
}

/// Selects everything of the same kind that is alike in one respect.
pub fn similar(s: &mut AppState, how: &str) {
    let p = s.session.project().clone();
    let Some(b) = &p.board else { return };
    let flat = p.expanded();
    let value = |f: &Placed| {
        let id = f.symbol?;
        let y = flat.sheets.values().find_map(|x| x.symbols.get(&id))?;
        y.fields.get("value").cloned()
    };
    let mut out: BTreeSet<Item> = s.board.selected.iter().cloned().collect();
    for item in &s.board.selected {
        match item {
            Item::Footprint(id) => {
                let Some(me) = b.footprints.get(id) else {
                    continue;
                };
                let mine = value(me);
                let like = |f: &Placed| match how {
                    "footprint" => f.footprint.name == me.footprint.name,
                    "value" => mine.is_some() && value(f) == mine,
                    "side" => f.back == me.back,
                    _ => false,
                };
                let all = b.footprints.iter().filter(|x| like(x.1));
                out.extend(all.map(|x| Item::Footprint(*x.0)));
            }
            Item::Track(id) => {
                let Some(me) = b.tracks.get(id) else { continue };
                let like = |t: &Track| match how {
                    "width" => t.width == me.width,
                    "layer" => t.layer == me.layer,
                    "net" => t.net == me.net,
                    _ => false,
                };
                let all = b.tracks.iter().filter(|x| like(x.1));
                out.extend(all.map(|x| Item::Track(*x.0)));
            }
            Item::Via(id) => {
                let Some(me) = b.vias.get(id) else { continue };
                let like = |v: &Via| match how {
                    "width" => (v.size, v.drill) == (me.size, me.drill),
                    "net" => v.net == me.net,
                    _ => false,
                };
                let all = b.vias.iter().filter(|x| like(x.1));
                out.extend(all.map(|x| Item::Via(*x.0)));
            }
            _ => {}
        }
    }
    s.board.selected = out.into_iter().collect();
}
