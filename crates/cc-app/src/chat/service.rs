//! Services with an API key: the form that sets one up, and the keychain that keeps its key.
use super::Chat;
use crate::prefs::Prefs;
use cc_llm::{Choice, SERVICES, Service};
use cc_look::text::t;
use cc_ui::forms;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub struct Form {
    /// Index into the agents.
    pub at: usize,
    choice: Choice,
    key: String,
    /// The address before the user changed it.
    was: String,
    pub problem: Option<String>,
}
/// The answer of the keychain, which may ask the user first: for which agent, and its key.
pub type Waiting = Receiver<Answer>;
type Answer = Result<Option<String>, String>;

pub fn of(name: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|s| s.name == name)
}
/// The services as agents: our own program, which talks to them.
pub fn agents() -> impl Iterator<Item = cc_agent::AgentKind> {
    let program = super::program();
    SERVICES.iter().map(move |s| cc_agent::AgentKind {
        name: s.name,
        path: Some(program.clone()),
        ..Default::default()
    })
}
#[cfg(not(test))]
use cc_llm::keys;

/// Where a service is. A preferences file may come from someone else, and must not send a key to another place.
pub fn address<'a>(s: &'a Service, choice: &'a Choice) -> &'a str {
    if s.keys.is_empty() {
        &choice.url
    } else {
        s.url
    }
}
/// The name of a key in the keychain. The key of the user's own service belongs to its address.
fn account(s: &Service, url: &str) -> String {
    if s.url.is_empty() {
        url.into()
    } else {
        s.name.into()
    }
}
/// The user picked a service. It connects at once if it was set up before; otherwise the form opens.
pub fn pick(chat: &mut Chat, p: &Prefs, at: usize, s: &Service, ctx: &egui::Context) {
    chat.form = None;
    let Some(choice) = p.services.get(s.name) else {
        open(chat, p, at, s, None);
        return;
    };
    let name = account(s, &choice.url);
    let key = choice.key;
    ask(chat, at, ctx, move || match key {
        true => keys::load(&name).map_err(|e| format!("The keychain did not give the key: {e}")),
        false => Ok(None),
    });
}
/// Asks the keychain on a thread of its own: it takes a second, or asks the user first.
fn ask(
    chat: &mut Chat,
    at: usize,
    ctx: &egui::Context,
    work: impl FnOnce() -> Answer + Send + 'static,
) {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    chat.waiting = Some((at, rx));
}
pub fn open(chat: &mut Chat, p: &Prefs, at: usize, s: &Service, problem: Option<String>) {
    let mut choice = p.services.get(s.name).cloned().unwrap_or_default();
    if choice.url.is_empty() {
        choice.url = s.url.into();
    }
    chat.form = Some(Form {
        at,
        was: choice.url.clone(),
        choice,
        key: String::new(),
        problem,
    });
}
/// The agent that can start and its key, once the keychain has answered.
pub fn poll(chat: &mut Chat, p: &Prefs) -> Option<(usize, String)> {
    let (at, rx) = chat.waiting.as_ref()?;
    let at = *at;
    let answer = match rx.try_recv() {
        Ok(a) => a,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("The keychain did not answer.".into()),
    };
    chat.waiting = None;
    let s = of(chat.agents.as_ref()?.get(at)?.name)?;
    match answer {
        Ok(key) if key.is_some() || s.keys.is_empty() => {
            return Some((at, key.unwrap_or_default()));
        }
        Ok(_) => open(chat, p, at, s, None),
        Err(e) => open(chat, p, at, s, Some(e)),
    }
    None
}
/// Draws the form, if it is open. It goes on once there is enough to connect.
pub fn show(ui: &mut egui::Ui, chat: &mut Chat, p: &mut Prefs) {
    let Some(form) = &mut chat.form else { return };
    let agents = chat.agents.as_deref().unwrap_or_default();
    let Some(s) = agents.get(form.at).and_then(|a| of(a.name)) else {
        return;
    };
    let (mut close, mut go) = (false, None::<(usize, String)>);
    cc_ui::dock::rows(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        forms::heading(
            ui,
            &if s.url.is_empty() {
                "Connect another service".into()
            } else {
                format!("Connect {}", s.name)
            },
        );
        let text = if s.url.starts_with("http://localhost") {
            "It runs on this computer, so nothing leaves it. Start it first."
        } else {
            "Your messages, and what the assistant reads of the project, go to this service. It bills your own account."
        };
        ui.add(egui::Label::new(t(text)).wrap());
        if let Some(e) = &form.problem {
            let text = egui::RichText::new(e).color(cc_look::Tokens::get(ui.ctx()).error);
            ui.add(egui::Label::new(text).wrap());
        }
        let own = s.url.is_empty();
        if own || s.keys.is_empty() {
            forms::text_row(ui, t("Address"), &mut form.choice.url);
        }
        if own {
            forms::text_row(ui, t("Model"), &mut form.choice.model);
        }
        let mut enter = false;
        if own || !s.keys.is_empty() {
            let hint = match () {
                () if form.choice.key => "Saved",
                () if own => "Optional",
                () => "",
            };
            enter = forms::secret_row(ui, t("API key"), hint, &mut form.key);
            ui.add(
                egui::Label::new(t(
                    "The key is kept in the keychain of your system, not in the project.",
                ))
                .wrap(),
            );
        }
        if !s.keys.is_empty() {
            ui.hyperlink_to(t("Get a key"), s.keys);
        }
        ui.horizontal(|ui| {
            let connect = forms::push_button(ui, t("Connect"), true) || enter;
            close = forms::push_button(ui, t("Cancel"), false);
            if form.choice.key && forms::push_button(ui, t("Forget the key"), false) {
                form.problem = keys::forget(&account(s, &form.was)).err();
                if form.problem.is_none() {
                    p.services.remove(s.name);
                    close = true;
                }
            }
            if connect && !close {
                match check(form, s) {
                    Ok(key) => {
                        p.services.insert(s.name.into(), form.choice.clone());
                        go = Some((form.at, key));
                    }
                    Err(e) => form.problem = Some(e),
                }
            }
        });
    });
    if close || go.is_some() {
        chat.form = None;
    }
    match go {
        Some((at, key)) if key.is_empty() => pick(chat, p, at, s, ui.ctx()),
        Some((at, key)) => {
            let name = account(s, p.services.get(s.name).map_or("", |c| &c.url));
            ask(chat, at, ui.ctx(), move || {
                let saved = keys::save(&name, &key);
                saved.map_err(|e| format!("The keychain did not take the key: {e}"))?;
                Ok(Some(key))
            });
        }
        None => {}
    }
}
/// Checks what was entered. Returns the new key if there is one.
fn check(form: &mut Form, s: &Service) -> Result<String, String> {
    let url = form.choice.url.trim().trim_end_matches('/').to_owned();
    let key = form.key.trim().to_owned();
    // The key of an earlier address is not for this one.
    let moved = s.url.is_empty() && url != form.was;
    let kept = form.choice.key && !moved;
    if key.is_empty() && !kept && !s.keys.is_empty() {
        return Err("Enter the API key first.".into());
    }
    if !key.chars().all(|c| c.is_ascii_graphic()) {
        return Err("This is not a key: it has spaces or special characters in it.".into());
    }
    cc_llm::check(&url, if kept { "kept" } else { &key })?;
    form.choice = Choice {
        url,
        model: form.choice.model.trim().to_owned(),
        key: kept || !key.is_empty(),
    };
    Ok(key)
}
/// Tests never touch the keychain of whoever runs them.
#[cfg(test)]
pub mod keys {
    use std::{collections::BTreeMap, sync::Mutex};
    static KEYS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    pub fn load(s: &str) -> Result<Option<String>, String> {
        Ok(KEYS.lock().unwrap().get(s).cloned())
    }
    pub fn save(s: &str, key: &str) -> Result<(), String> {
        KEYS.lock().unwrap().insert(s.into(), key.into());
        Ok(())
    }
    pub fn forget(s: &str) -> Result<(), String> {
        KEYS.lock().unwrap().remove(s);
        Ok(())
    }
}
