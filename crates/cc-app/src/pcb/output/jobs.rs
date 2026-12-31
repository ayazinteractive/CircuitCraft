//! Named sets of outputs: made once, written with one click.
use super::chosen;
use crate::state::AppState;
use cc_model::*;
use cc_ui::{dock, forms, shell::Tone};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Form {
    /// The job that is changed or made, and the name it had.
    draft: Option<(Option<String>, OutputJob)>,
    problem: Option<(String, Option<(Go, &'static str)>)>,
    done: Option<String>,
    /// What changed since the last run, sentence by sentence.
    changes: Vec<String>,
}
#[derive(Clone, Debug, Default, PartialEq)]
struct Go {
    name: String,
    overwrite: bool,
    force: bool,
}
fn fresh(p: &Project) -> OutputJob {
    let taken = |n: &str| p.jobs.iter().any(|j| j.name.eq_ignore_ascii_case(n));
    let mut names =
        std::iter::once("Fabrication".to_owned()).chain((2..).map(|i| format!("Fabrication {i}")));
    OutputJob {
        name: names.find(|n| !taken(n)).unwrap_or_default(),
        what: [Output::Gerber, Output::Ipc356, Output::BoardPdf].into(),
        variant: None,
        folder: "{project}-{revision}/{job}".into(),
    }
}
fn save(s: &mut AppState, form: &mut Form) {
    let Some((old, job)) = &form.draft else {
        return;
    };
    let p = s.session.project();
    let variant = job.variant.and_then(|v| p.variants.get(&v));
    let mut q = json!({"name": old.as_ref().unwrap_or(&job.name), "what": job.what, "folder": job.folder,
        "variant": variant.map_or("", |v| v.name.as_str())});
    if old.is_some() {
        q["new_name"] = json!(job.name);
    }
    if s.run("job.set", q).is_some() {
        (form.draft, form.problem) = (None, None);
    } else {
        form.problem = Some((s.notice.take().unwrap_or_default(), None));
    }
}
fn edit(ui: &mut egui::Ui, p: &Project, job: &mut OutputJob) {
    forms::text_row(ui, "Name", &mut job.name);
    forms::text_row(ui, "Folder", &mut job.folder);
    dock::note(
        ui,
        Tone::Busy,
        "{project}, {job}, {revision}, {variant} and {date} are filled in.",
    );
    let ids: Vec<Option<VariantId>> = std::iter::once(None)
        .chain(p.variants.keys().copied().map(Some))
        .collect();
    let names: Vec<&str> = std::iter::once("Base design")
        .chain(p.variants.values().map(|v| v.name.as_str()))
        .collect();
    let mut i = ids.iter().position(|v| *v == job.variant).unwrap_or(0);
    if forms::choice_row(ui, "Variant", &names, &mut i) {
        job.variant = ids.get(i).copied().flatten();
    }
    ui.columns(2, |sides| {
        for (i, (o, name)) in Output::ALL.into_iter().enumerate() {
            let mut on = job.what.contains(&o);
            if forms::check_row(&mut sides[i % 2], name, &mut on) {
                if on {
                    job.what.insert(o);
                } else {
                    job.what.remove(&o);
                }
            }
        }
    });
}
/// The answer of `export.job` in the words of the window.
fn told(form: &mut Form, v: &Value) {
    let n = v["files"].as_array().map_or(0, Vec::len);
    let folder = v["folder"].as_str().unwrap_or_default();
    let n = cc_look::text::count(n, "file");
    form.done = Some(format!("{n} written to {folder}"));
    let all = |v: &Value| -> Vec<String> {
        let list = v.as_array().into_iter().flatten();
        list.filter_map(|l| Some(l.as_str()?.to_owned())).collect()
    };
    let c = &v["changes"];
    form.changes = ["order", "layers", "parts", "nets", "files"]
        .iter()
        .flat_map(|k| all(&c[*k]))
        .collect();
    if let Some(since) = c["since"].as_str() {
        let title = match form.changes.len() {
            0 => format!("Nothing changed since {since}"),
            n => format!("{} since {since}:", cc_look::text::count(n, "change")),
        };
        form.changes.insert(0, title);
    }
    let old = all(&v["other_files"]).into_iter();
    form.changes
        .extend(old.map(|l| format!("Still there from before: {l}")));
    form.changes.extend(
        all(&v["left_out"])
            .into_iter()
            .map(|l| format!("Not in it: {l}")),
    );
}
fn export(s: &mut AppState, form: &mut Form, typed: &str, go: Go) {
    (form.problem, form.done) = (None, None);
    form.changes.clear();
    let path = match chosen(s, typed, "jobs") {
        Ok(p) => p,
        Err(e) => return form.problem = Some((e, None)),
    };
    let q = json!({"name": go.name, "path": path, "overwrite": go.overwrite, "force": go.force});
    match s.session.execute("export.job", &q) {
        Ok(v) => told(form, &v),
        Err(e) => {
            let retry = match e.code.as_str() {
                "exists" => Some((
                    Go {
                        overwrite: true,
                        ..go
                    },
                    "Replace the files",
                )),
                "not_ready" => Some((Go { force: true, ..go }, "Export anyway")),
                _ => None,
            };
            let text = match e.code.as_str() {
                "exists" => "The folder of this job already has files.".into(),
                "not_ready" => {
                    "The board still has design rule errors or missing connections.".into()
                }
                _ => e.message,
            };
            form.problem = Some((text, retry));
        }
    }
}
/// `typed` is the folder that the jobs are written below; empty for the project's own.
pub fn show(ui: &mut egui::Ui, s: &mut AppState, form: &mut Form, typed: &str) {
    let p = s.session.project().clone();
    let (mut go, mut keep, mut leave) = (None, false, false);
    if let Some((old, job)) = &mut form.draft {
        let title = if old.is_some() {
            "Change the job"
        } else {
            "New job"
        };
        dock::section(ui, title, |ui| {
            edit(ui, &p, job);
            if let Some((e, _)) = &form.problem {
                dock::note(ui, Tone::Error, e);
            }
            ui.horizontal(|ui| {
                keep = forms::push_button(ui, "Save job", true);
                leave = forms::push_button(ui, "Cancel", false);
            });
        });
        if keep {
            save(s, form);
        } else if leave {
            (form.draft, form.problem) = (None, None);
        }
        return;
    }
    let mut gone = None;
    dock::section(ui, "Jobs", |ui| {
        if p.jobs.is_empty() {
            dock::note(
                ui,
                Tone::Busy,
                "A job is a set of outputs that is written with one click, such as everything for the fab.",
            );
        }
        let retry = matches!(form.problem, Some((_, Some(_))));
        for (i, j) in p.jobs.iter().enumerate() {
            let what = Output::ALL.iter().filter(|o| j.what.contains(&o.0));
            let what: Vec<&str> = what.map(|o| o.1).collect();
            forms::heading(ui, &j.name);
            forms::info_row(ui, "Files", &what.join("; "));
            let variant = j.variant.and_then(|v| p.variants.get(&v));
            if let Some(v) = variant {
                forms::info_row(ui, "Variant", &v.name);
            }
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    if forms::push_button(ui, "Run", i == 0 && !retry) {
                        go = Some(Go {
                            name: j.name.clone(),
                            ..Default::default()
                        });
                    }
                    if forms::push_button(ui, "Change…", false) {
                        form.draft = Some((Some(j.name.clone()), j.clone()));
                    }
                    if forms::push_button(ui, "Remove", false) {
                        gone = Some(j.name.clone());
                    }
                });
            });
        }
        if let Some((text, again)) = &form.problem {
            let tone = if again.is_some() {
                Tone::Warning
            } else {
                Tone::Error
            };
            dock::note(ui, tone, text);
            if let Some((g, label)) = again
                && forms::push_button(ui, label, true)
            {
                go = Some(g.clone());
            }
        }
        if let Some(text) = &form.done {
            dock::note(ui, Tone::Good, text);
        }
        const SHOWN: usize = 12;
        for l in form.changes.iter().take(SHOWN) {
            dock::note(ui, Tone::Busy, l);
        }
        if form.changes.len() > SHOWN {
            let more = form.changes.len() - SHOWN;
            dock::note(
                ui,
                Tone::Busy,
                &format!("and {more} more, see CHANGES.txt and README.txt"),
            );
        }
        if forms::push_button(ui, "New job…", p.jobs.is_empty()) {
            form.draft = Some((None, fresh(&p)));
        }
    });
    if form.draft.is_some() {
        (form.problem, form.done) = (None, None);
        form.changes.clear();
    }
    if let Some(name) = gone {
        s.run("job.remove", json!({"name": name}));
        (form.problem, form.done) = (None, None);
    }
    if let Some(go) = go {
        export(s, form, typed, go);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_is_made_run_and_run_again() {
        let dir = std::env::temp_dir().join(format!("cc-app-jobs-{}", std::process::id()));
        let to = dir.display().to_string();
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let mut f = Form::default();
        let job = fresh(s.session.project());
        f.draft = Some((
            None,
            OutputJob {
                folder: "{x}".into(),
                ..job.clone()
            },
        ));
        save(&mut s, &mut f);
        assert!(f.draft.is_some() && f.problem.take().unwrap().0.contains("{revision}"));
        f.draft = Some((None, job));
        save(&mut s, &mut f);
        assert!(f.draft.is_none(), "{:?}", f.problem);
        assert_eq!(fresh(s.session.project()).name, "Fabrication 2");
        let go = Go {
            name: "Fabrication".into(),
            ..Default::default()
        };
        export(&mut s, &mut f, &to, go);
        // The sample is not routed.
        let (_, again) = f.problem.clone().unwrap();
        let (force, label) = again.unwrap();
        assert!(force.force && label == "Export anyway" && !dir.exists());
        export(&mut s, &mut f, &to, force.clone());
        assert!(f.done.is_some() && f.changes.is_empty(), "{:?}", f.problem);
        export(&mut s, &mut f, &to, force);
        let over = f.problem.clone().unwrap().1.unwrap().0;
        assert!(over.overwrite && over.force);
        export(&mut s, &mut f, &to, over);
        assert!(
            f.changes[0].starts_with("Nothing changed since"),
            "{:?}",
            f.changes
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// The three tabs of the window by hand; `PCB_PICTURES` keeps what they look like.
    #[test]
    fn notes_and_jobs_by_hand() {
        use crate::pcb::tests::hand::Hand;
        let mut session = cc_engine::Session::new(samples::divider());
        let class = json!({"name": "Clock", "nets": ["in"], "limits": {}});
        session.execute("class.set", &class).unwrap();
        let mut h = Hand::pcb(AppState::new(session));
        h.act("window.output");
        h.wait(6);
        h.press("Fabrication notes");
        h.press("Clock");
        h.wait(3);
        assert!(h.sees("50 Ohm +/-10 %"), "{}", h.all());
        assert_eq!(h.s.session.project().fabrication.impedance.len(), 1);
        h.shot("notes");
        h.press("Output jobs");
        h.press("New job…");
        h.shot("job-new");
        h.press("Save job");
        h.wait(3);
        assert_eq!(h.s.session.project().jobs.len(), 1, "{}", h.all());
        h.press("Run");
        assert!(h.sees("Export anyway"), "{}", h.all());
        h.shot("jobs");
    }
}
