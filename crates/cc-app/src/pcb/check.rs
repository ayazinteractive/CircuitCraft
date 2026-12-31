//! DRC, ratsnest and net list, computed on a snapshot away from the UI thread.
use cc_engine::{Access, Session};
use cc_model::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

type Drc = Result<Vec<Finding>, String>;
pub struct Report {
    pub rats: cc_canvas::board::Rats,
    pub nets: BTreeSet<NetName>,
    pub ground: Option<NetName>,
    pub findings: Drc,
}
struct Job {
    base: Arc<Project>,
    cancel: Cancel,
    rx: Receiver<Report>,
}
/// At most one worker runs. A project change cancels it, and the next one starts on the newest snapshot.
#[derive(Default)]
pub struct Check {
    job: Option<Job>,
    done: Option<Arc<Project>>,
}
impl Check {
    /// Does the last report describe this project?
    pub fn is_current(&self, p: &Arc<Project>) -> bool {
        self.done.as_ref().is_some_and(|d| Arc::ptr_eq(d, p))
    }
    /// Forgets the last report, so the next `poll` checks again.
    pub fn restart(&mut self) {
        self.done = None;
        if let Some(j) = &self.job {
            j.cancel.cancel();
        }
    }
    /// Call every frame. Returns a report once, and only for the session's present project.
    pub fn poll(&mut self, session: &Session) -> Option<Report> {
        let p = session.project();
        if let Some(j) = &self.job {
            if !Arc::ptr_eq(&j.base, p) {
                j.cancel.cancel();
            }
            let got = match j.rx.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
                Ok(r) => Some(r),
            };
            // A cancelled DRC returns only part of the findings.
            let valid = !j.cancel.is_cancelled();
            self.job = None;
            if valid {
                self.done = Some(p.clone());
                return Some(got.unwrap_or_else(|| Report {
                    rats: Default::default(),
                    nets: Default::default(),
                    ground: None,
                    findings: Err("The check stopped unexpectedly. Run DRC again.".into()),
                }));
            }
        }
        if !self.is_current(p) {
            let (tx, rx) = channel();
            let (cancel, copy) = (Cancel::default(), session.clone());
            self.job = Some(Job {
                base: p.clone(),
                cancel: cancel.clone(),
                rx,
            });
            std::thread::spawn(move || {
                let _ = tx.send(compute(copy, cancel));
            });
        }
        None
    }
}

pub fn ground(p: &Project) -> Option<NetName> {
    let nets = cc_net::extract(p).0;
    nets.into_iter().find(|n| n.is_ground).map(|n| n.name)
}

fn compute(mut s: Session, cancel: Cancel) -> Report {
    let p = s.project().clone();
    let mut r = Report {
        rats: Default::default(),
        nets: Default::default(),
        ground: ground(&p),
        findings: Ok(Vec::new()),
    };
    let Some(b) = &p.board else { return r };
    r.nets = b
        .footprints
        .values()
        .flat_map(|f| f.nets.values().cloned())
        .collect();
    let access = Access {
        cancel: cancel.clone(),
        ..Default::default()
    };
    r.findings = s
        .execute_with("drc.run", &json!({}), &access)
        .map_err(|e| e.message)
        .and_then(|v| {
            serde_json::from_value(v["findings"].clone())
                .map_err(|e| format!("Could not read the DRC result: {e}"))
        });
    if !cancel.is_cancelled() {
        r.rats = Arc::new(cc_canvas::board::ratsnest(b));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait(c: &mut Check, s: &Session) -> Report {
        for _ in 0..1000 {
            if let Some(r) = c.poll(s) {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the check did not finish");
    }
    #[test]
    fn only_the_newest_snapshot_is_reported() {
        let mut s = Session::new(samples::divider());
        let mut c = Check::default();
        assert!(c.poll(&s).is_none());
        let first = c.job.as_ref().unwrap().cancel.clone();
        // The first worker has surely finished, but its board is out of date by then.
        std::thread::sleep(std::time::Duration::from_millis(300));
        s.execute(
            "board.outline",
            &json!({"width": 1_000_000, "height": 1_000_000}),
        )
        .unwrap();
        assert!(!c.is_current(s.project()));
        let r = wait(&mut c, &s);
        assert!(first.is_cancelled() && c.is_current(s.project()));
        // Parts lie outside the tiny outline, so the report is about the new board.
        let direct = s.execute("drc.run", &json!({})).unwrap();
        assert_eq!(json!(r.findings.unwrap()), direct["findings"]);
        assert_eq!(
            *r.rats,
            cc_canvas::board::ratsnest(s.project().board.as_ref().unwrap())
        );
        assert!(!r.nets.is_empty() && r.ground.is_some());
        assert!(c.poll(&s).is_none() && c.job.is_none());
        c.restart();
        wait(&mut c, &s);
    }
}
