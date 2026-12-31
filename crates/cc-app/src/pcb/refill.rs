//! Zones are poured again by themselves after an edit, away from the UI thread and in the undo step of that edit.
use super::{parts, stale};
use crate::state::AppState;
use cc_canvas::board;
use cc_engine::{Access, Session};
use cc_model::*;
use serde_json::json;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

type Outcome = Result<Session, String>;
#[derive(Default)]
pub struct Refill {
    job: Option<(Arc<Project>, Cancel, Receiver<Outcome>)>,
    /// It did not work for this project; the button in the status bar says why.
    failed: Option<Arc<Project>>,
}
impl Refill {
    /// Call every frame. true: zones are being poured.
    pub fn poll(&mut self, s: &mut AppState) -> bool {
        let p = s.session.project().clone();
        // Another job works on a copy of this project, and its result would be thrown away.
        let idle = s.work.is_none() && parts::busy().is_none();
        if let Some((base, cancel, rx)) = &self.job {
            if idle && Arc::ptr_eq(base, &p) {
                match rx.try_recv() {
                    Err(TryRecvError::Empty) => return true,
                    Ok(Ok(done)) => {
                        let (steps, saved) = (s.session.undo_depth(), !s.dirty());
                        s.session = done;
                        // Undo takes back the edit and its copper together.
                        if steps > 0 && s.session.undo_depth() > steps {
                            s.session.squash(steps - 1);
                        }
                        if saved {
                            // Copper is not written to the project's files.
                            s.saved_revision = s.session.revision();
                        }
                    }
                    Ok(Err(_)) | Err(TryRecvError::Disconnected) => self.failed = Some(p),
                }
            } else {
                cancel.cancel();
            }
            self.job = None;
            return self.poll(s);
        }
        let Some(b) = &p.board else { return false };
        // Not after an undo, where a new step would take away the redo, and not between the edits of the assistant,
        // which become one step when it is done. A project without a step was only opened.
        let edited = s.session.can_undo() && !s.session.can_redo();
        let may = edited && idle && !s.in_turn();
        let failed = self.failed.as_ref().is_some_and(|f| Arc::ptr_eq(f, &p));
        if !stale(b) || !may || failed || s.board.dragging() {
            return false;
        }
        let mut cmds = vec![("pour.fill".to_string(), json!({}))];
        if b.zones.values().any(board::is_teardrop) {
            cmds.insert(0, ("route.teardrops".into(), json!({"enable": true})));
        }
        let (tx, rx) = channel();
        let (cancel, mut copy) = (Cancel::default(), s.session.clone());
        let access = Access {
            cancel: cancel.clone(),
            ..Default::default()
        };
        std::thread::spawn(move || {
            let r = copy.batch_with(&cmds, &access);
            let _ = tx.send(r.map(|_| copy).map_err(|e| e.message));
        });
        self.job = Some((p, cancel, rx));
        true
    }
}
