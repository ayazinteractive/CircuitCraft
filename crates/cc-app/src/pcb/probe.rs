//! What the track or pair being drawn would do to the board, tried on a copy away from the UI thread.
use super::tools;
use crate::state::AppState;
use cc_model::*;
use serde_json::json;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

type Key = (Arc<Project>, LayerId, Vec<Pt>, Nm);
/// The board with the pushed tracks or the new pair, or why it cannot go there.
type Outcome = Result<Option<Arc<Project>>, String>;
#[derive(Default)]
pub struct Probe {
    job: Option<(Key, Receiver<Outcome>)>,
    done: Option<Key>,
}
fn same(a: &Key, b: &Key) -> bool {
    Arc::ptr_eq(&a.0, &b.0) && (a.1, &a.2, a.3) == (b.1, &b.2, b.3)
}
impl Probe {
    /// Call every frame. At most one worker runs; the next one starts with the newest path.
    pub fn poll(&mut self, ctx: &egui::Context, s: &mut AppState) {
        let path = s.board.track_path().map(|mut v| {
            v.dedup();
            v
        });
        let pair = s.board.tool == "pair";
        let on = pair || s.board.tool == "track" && s.prefs.push;
        let Some(path) = path.filter(|v| on && v.len() > 1) else {
            (self.done, s.board.preview, s.board.blocked) = (None, None, None);
            return;
        };
        let p = s.session.project().clone();
        if s.board.preview.is_some() && self.done.as_ref().is_none_or(|k| !Arc::ptr_eq(&k.0, &p)) {
            s.board.preview = None;
        }
        if let Some((_, rx)) = &self.job {
            let r = match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Ok(None),
                Ok(r) => r,
            };
            let key = self.job.take().map(|j| j.0);
            if key.as_ref().is_some_and(|k| Arc::ptr_eq(&k.0, &p)) {
                (s.board.preview, s.board.blocked) = match r {
                    Ok(v) => (v, None),
                    Err(e) => (None, Some(e)),
                };
            }
            self.done = key;
        }
        let key = (p.clone(), s.board.active, path, s.board.width);
        if self.done.as_ref().is_some_and(|k| same(k, &key)) {
            return;
        }
        let net = p.board.as_ref().and_then(|b| s.board.track_net(b));
        let (id, q) = match s.board.nets.as_slice() {
            [a, b] if pair => {
                let q = json!({"a": a, "b": b, "layer": key.1, "path": &key.2});
                ("route.pair".into(), q)
            }
            _ => tools::track_command(s, key.1, &net, &key.2),
        };
        let (tx, rx) = channel();
        let (mut copy, wake) = (s.session.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = copy.execute(&id, &q).map_err(|e| e.message).map(|v| {
                let moved = v["moved"].as_u64().unwrap_or(0) > 0;
                (pair || moved).then(|| without(&p, copy.project(), (!pair).then_some(&net), &v))
            });
            let _ = tx.send(r);
            wake.request_repaint();
        });
        self.job = Some((key, rx));
    }
}
/// The new board without the track of `net`, which the canvas draws. The copper areas stay as they are.
fn without(
    old: &Project,
    new: &Arc<Project>,
    net: Option<&Option<NetName>>,
    v: &serde_json::Value,
) -> Arc<Project> {
    let mut p = (**new).clone();
    if let (Some(b), Some(was)) = (&mut p.board, &old.board) {
        let ids = serde_json::from_value::<Vec<TrackId>>(v["ids"].clone());
        for id in ids.unwrap_or_default() {
            // The pushed tracks are new too, but on other nets.
            if b.tracks.get(&id).is_some_and(|t| net == Some(&t.net)) {
                b.tracks.remove(&id);
            }
        }
        b.zones = was.zones.clone();
    }
    Arc::new(p)
}
