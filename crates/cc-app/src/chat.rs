use crate::state::{AppState, Done};
use cc_agent::gate::{self, Mode, Verdict};
use cc_agent::{Client, ClientEvent, Entry, PermissionOption};
use cc_engine::Access;
use cc_mcp::bridge::{Request, Server, TOKEN_ENV};
use cc_ui::chat::{Event, Item};
use std::path::Path;
pub const MODES: [(&str, Mode); 3] = [
    ("Ask first", Mode::AskFirst),
    ("Make edits", Mode::MakeEdits),
    ("Do everything", Mode::DoEverything),
];
#[derive(Default)]
pub struct Chat {
    pub open: bool,
    pub draft: String,
    pub entries: Vec<Entry>,
    /// Installed agents; searched for once, when the panel first opens.
    pub agents: Option<Vec<cc_agent::AgentKind>>,
    client: Option<Client>,
    ready: bool,
    busy: bool,
    permissions: Vec<Permission>,
    /// The agent's tools reach the open project through this bridge.
    server: Option<Server>,
    /// The tool call waiting for the user's approval.
    asking: Option<Request>,
    planning: bool,
    /// The folder the agent's file commands can access.
    root: Option<std::path::PathBuf>,
}
/// A batch gets the verdict of its strictest step. An unknown command does not run anyway.
fn verdict(mode: Mode, planning: bool, cmds: &[(String, serde_json::Value)]) -> Verdict {
    let each = || {
        cmds.iter()
            .filter_map(|(id, p)| cc_engine::effect(id, p))
            .map(|e| gate::decide(mode, planning, e))
    };
    if each().any(|v| v == Verdict::Refuse) {
        Verdict::Refuse
    } else if each().any(|v| v == Verdict::Ask) {
        Verdict::Ask
    } else {
        Verdict::Allow
    }
}
struct Permission {
    id: String,
    title: String,
    options: Vec<PermissionOption>,
}
impl Chat {
    fn note(&mut self, text: impl Into<String>) {
        self.entries.push(Entry::Notice(text.into()));
    }
    fn push(&mut self, e: Entry) {
        match (&e, self.entries.last_mut()) {
            (Entry::Agent(more), Some(Entry::Agent(text))) => {
                text.push_str(more);
                return;
            }
            // A status change of the same tool does not add a new row.
            (
                Entry::Tool { title, status },
                Some(Entry::Tool {
                    title: t,
                    status: s,
                }),
            ) if title == t && s != "completed" && s != "failed" => {
                s.clone_from(status);
                return;
            }
            _ => {}
        }
        self.entries.push(e);
    }
    fn disconnect(&mut self) {
        self.client = None;
        self.ready = false;
        self.busy = false;
        self.permissions.clear();
        self.planning = false;
        self.server = None;
        self.asking = None;
    }
    /// Called only when the user picks an agent under Connect.
    fn connect(&mut self, i: usize, dir: &Path, ctx: &egui::Context) {
        let Some(agent) = self.agents.as_ref().and_then(|a| a.get(i)).cloned() else {
            return;
        };
        self.disconnect();
        let wake = ctx.clone();
        let started = (|| {
            std::fs::create_dir_all(dir)?;
            let server = Server::start(move || wake.request_repaint())?;
            let cli = std::env::current_exe()?.with_file_name("circuitcraft-cli");
            if !cli.exists() {
                return Err(std::io::Error::other(format!(
                    "{} is missing. Reinstall or rebuild CircuitCraft.",
                    cli.display()
                )));
            }
            let args = ["mcp", "--connect", &server.addr().to_string()].map(str::to_owned);
            let env = [(TOKEN_ENV, server.token())];
            let client = Client::start(&agent, dir, &cli.to_string_lossy(), &args, &env)?;
            Ok((client, server))
        })();
        match started {
            Ok((client, server)) => {
                self.client = Some(client);
                self.server = Some(server);
                self.root = Some(dir.to_owned());
            }
            Err(e) => self.note(format!("Could not start {}: {e}", agent.name)),
        }
    }
    fn send(&mut self, text: String) {
        let sent = match &mut self.client {
            Some(c) => c.prompt(&text).map_err(|e| e.to_string()),
            None => Err("Connect to an agent first.".into()),
        };
        match sent {
            Ok(()) => {
                self.entries.push(Entry::User(text));
                self.draft.clear();
                self.busy = true;
            }
            Err(e) => {
                self.draft = text;
                self.note(e);
            }
        }
    }
}
/// Called every frame, even while the panel is closed.
pub fn poll(ctx: &egui::Context, s: &mut AppState) {
    tools(s);
    // A tool call that is still running belongs to the turn that started it.
    if !s.chat.busy && s.work.is_none() {
        s.end_turn();
    }
    let chat = &mut s.chat;
    let Some(client) = &mut chat.client else {
        return;
    };
    for event in client.poll() {
        match event {
            ClientEvent::Ready => chat.ready = true,
            ClientEvent::Entry(e) => chat.push(e),
            ClientEvent::Permission {
                id, title, options, ..
            } => {
                chat.open = true;
                chat.permissions.push(Permission { id, title, options });
            }
            ClientEvent::Planning(on) => chat.planning = on,
            ClientEvent::TurnEnded(_) => {
                chat.busy = false;
                chat.asking = None;
                chat.permissions.clear();
            }
            ClientEvent::NeedsLogin(why) => {
                chat.note(format!("Sign in to the agent, then connect again: {why}"));
                chat.disconnect();
            }
            ClientEvent::Exited(why) => {
                chat.note(format!("The agent stopped: {why}"));
                chat.disconnect();
            }
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}
/// Passes the agent's tool call through the permission gate.
fn tools(s: &mut AppState) {
    if s.work.is_some() || s.chat.asking.is_some() {
        return;
    }
    let Some(request) = s.chat.server.as_ref().and_then(Server::try_recv) else {
        return;
    };
    // A bad value in the preferences file gets the strictest mode.
    let mode = MODES
        .get(s.prefs.permission)
        .map_or(Mode::AskFirst, |m| m.1);
    match verdict(mode, s.chat.planning, &request.commands) {
        Verdict::Allow => launch(s, request),
        Verdict::Refuse => {
            request.refuse("The project cannot be changed in plan mode. Leave plan mode first.")
        }
        Verdict::Ask => {
            s.chat.open = true;
            s.chat.asking = Some(request);
        }
    }
}
fn launch(s: &mut AppState, request: Request) {
    let access = Access {
        roots: Some(s.chat.root.iter().cloned().collect()),
        ..Default::default()
    };
    let (cmds, batch) = (request.commands.clone(), request.batch);
    s.start("Assistant…", cmds, batch, access, Done::Agent(request));
}
fn ask(ui: &mut egui::Ui, s: &mut AppState) {
    let Some(request) = &s.chat.asking else {
        return;
    };
    let mut answer = None;
    egui::Frame::NONE.inner_margin(12.0).show(ui, |ui| {
        ui.label("The assistant wants to run:");
        egui::ScrollArea::vertical()
            .id_salt("cc_ask")
            .max_height(140.0)
            .show(ui, |ui| {
                for (id, p) in &request.commands {
                    ui.monospace(format!("{id} {p}"));
                }
            });
        ui.horizontal(|ui| {
            if cc_ui::forms::push_button(ui, "Allow", true) {
                answer = Some(true);
            }
            if cc_ui::forms::push_button(ui, "Deny", false) {
                answer = Some(false);
            }
        });
    });
    match (answer, answer.and_then(|_| s.chat.asking.take())) {
        (Some(true), Some(r)) => launch(s, r),
        (_, Some(r)) => r.refuse("The user denied this request"),
        _ => {}
    }
}
/// Permission is given only by the button the user clicks.
fn permission(ui: &mut egui::Ui, chat: &mut Chat) {
    let Some(p) = chat.permissions.first() else {
        return;
    };
    let mut answer: Option<Option<String>> = None;
    egui::Frame::NONE.inner_margin(12.0).show(ui, |ui| {
        ui.label(format!("Permission request: {}", p.title));
        ui.horizontal_wrapped(|ui| {
            for o in &p.options {
                if cc_ui::forms::push_button(ui, &o.name, false) {
                    answer = Some(Some(o.id.clone()));
                }
            }
            if cc_ui::forms::push_button(ui, "Cancel", false) {
                answer = Some(None);
            }
        });
    });
    if let Some(option) = answer {
        let p = chat.permissions.remove(0);
        if let Some(c) = &mut chat.client
            && let Err(e) = c.answer_permission(&p.id, option.as_deref())
        {
            chat.note(e.to_string());
        }
    }
}
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    let names = MODES.map(|m| m.0);
    cc_ui::dock::title(ui, "Assistant", None);
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(12, 0))
        .show(ui, |ui| {
            cc_ui::forms::choice_row(ui, "Permission", &names, &mut s.prefs.permission);
        });
    if s.work.is_none() {
        ask(ui, s);
    }
    permission(ui, &mut s.chat);
    let chat = &mut s.chat;
    let agents = chat.agents.get_or_insert_with(cc_agent::discover);
    let names: Vec<&str> = agents.iter().map(|a| a.name).collect();
    let items: Vec<Item> = chat.entries.iter().map(item).collect();
    let status = match (&chat.client, chat.ready) {
        (None, _) => "Not connected",
        (_, false) => "Connecting…",
        _ => "Connected",
    };
    match cc_ui::chat::chat(ui, &names, status, &items, &mut chat.draft, chat.busy) {
        Some(Event::Connect(i)) => match s.path.clone().or_else(crate::state::projects_dir) {
            Some(dir) => s.chat.connect(i, &dir, ui.ctx()),
            None => s
                .chat
                .note("Could not connect: no home folder was found. Set HOME and try again."),
        },
        Some(Event::Send(text)) => {
            s.end_turn();
            s.chat.send(text);
        }
        Some(Event::Stop) => {
            chat.asking = None;
            if let Some(w) = s
                .work
                .as_ref()
                .filter(|w| matches!(w.done(), Done::Agent(_)))
            {
                w.cancel.cancel();
            }
            if let Some(c) = &mut chat.client {
                if let Err(e) = c.cancel() {
                    chat.note(e.to_string());
                }
                chat.permissions.clear();
            }
        }
        None => {}
    }
}
fn item(e: &Entry) -> Item {
    match e {
        Entry::User(t) => Item::User(t.clone()),
        Entry::Agent(t) => Item::Agent(t.clone()),
        Entry::Tool { title, status } => Item::Tool {
            title: cc_engine::commands()
                .iter()
                .find(|c| c.id == title)
                .map_or(title.as_str(), |c| c.label)
                .into(),
            status: status.clone(),
        },
        Entry::Notice(t) => Item::Notice(t.clone()),
    }
}
/// A request that waits for an answer, for the pictures.
#[cfg(test)]
pub fn wants(chat: &mut Chat, title: &str) {
    let option = |id: &str, name: &str| PermissionOption {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
    };
    chat.permissions.push(Permission {
        id: "1".into(),
        title: title.into(),
        options: vec![
            option("allow_once", "Allow once"),
            option("allow_always", "Always allow"),
            option("reject_once", "Reject"),
        ],
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    use cc_mcp::Host as _;
    use serde_json::json;
    /// The path an agent takes: bridge → gate → open project.
    #[test]
    fn agent_edits_the_open_project_through_the_gate() {
        let mut s = AppState::new(cc_engine::Session::new(cc_model::samples::divider()));
        let server = Server::start(|| {}).unwrap();
        let (addr, token) = (server.addr().to_string(), server.token().to_owned());
        s.chat.server = Some(server);
        s.chat.root = Some(std::env::temp_dir());
        let agent = std::thread::spawn(move || {
            let mut r = cc_mcp::bridge::Remote::connect(&addr, &token).unwrap();
            let edit = r.execute("route.auto", &json!({}));
            let outside = r.execute("export.kicad_pcb", &json!({"path": "/etc/cc.kicad_pcb"}));
            let wipe = r.execute("project.new", &json!({}));
            (edit, outside, wipe)
        });
        let ctx = egui::Context::default();
        while !agent.is_finished() {
            s.poll_work();
            poll(&ctx, &mut s);
            if let Some(r) = s.chat.asking.take() {
                assert_eq!(r.commands[0].0, "project.new");
                r.refuse("no");
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let (edit, outside, wipe) = agent.join().unwrap();
        assert!(edit.is_ok());
        assert_eq!(outside.unwrap_err().code, "outside_allowed");
        assert_eq!(wipe.unwrap_err().code, "refused");
        let board = s.session.project().board.as_ref().unwrap();
        assert!(!board.tracks.is_empty());
        let plan = verdict(
            Mode::DoEverything,
            true,
            &[("route.auto".into(), json!({}))],
        );
        assert_eq!(plan, Verdict::Refuse);
        let over = json!({"path": "x", "overwrite": true});
        let over = verdict(Mode::MakeEdits, false, &[("export.gerber".into(), over)]);
        assert_eq!(over, Verdict::Ask);
    }
    /// Runs tool calls like an agent does and waits for them.
    fn agent(s: &mut AppState, calls: &[(&str, serde_json::Value)]) {
        let server = Server::start(|| {}).unwrap();
        let (addr, token) = (server.addr().to_string(), server.token().to_owned());
        s.chat.server = Some(server);
        s.chat.busy = true;
        let calls: Vec<_> = calls
            .iter()
            .map(|(id, p)| ((*id).to_owned(), p.clone()))
            .collect();
        let thread = std::thread::spawn(move || {
            let mut r = cc_mcp::bridge::Remote::connect(&addr, &token).unwrap();
            for (id, p) in calls {
                r.execute(&id, &p).unwrap();
            }
        });
        let ctx = egui::Context::default();
        while !thread.is_finished() {
            s.poll_work();
            poll(&ctx, s);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        thread.join().unwrap();
    }
    fn outline(width: i64) -> (&'static str, serde_json::Value) {
        let mm = 1_000_000;
        (
            "board.outline",
            json!({"width": width * mm, "height": 50 * mm}),
        )
    }
    #[test]
    fn one_message_is_one_undo_step() {
        let mut s = AppState::new(cc_engine::Session::new(cc_model::samples::divider()));
        let start = s.session.project().clone();
        agent(&mut s, &[outline(61), outline(62)]);
        // The agent can still undo a single step of its own.
        agent(&mut s, &[outline(63), ("edit.undo", json!({}))]);
        agent(&mut s, &[("erc.run", json!({})), outline(64)]);
        let first = s.session.project().clone();
        s.chat.busy = false;
        poll(&egui::Context::default(), &mut s);
        assert_eq!(s.session.undo_depth(), 1);
        // The next message is a step of its own.
        agent(&mut s, &[outline(65), outline(66)]);
        s.end_turn();
        assert_eq!(s.session.undo_depth(), 2);
        s.run("edit.undo", json!({}));
        assert_eq!(*s.session.project(), first);
        s.run("edit.undo", json!({}));
        assert_eq!(*s.session.project(), start);
    }
    #[test]
    fn edits_by_hand_stay_separate_from_the_agents_step() {
        let mut s = AppState::new(cc_engine::Session::new(cc_model::samples::divider()));
        let mut seen = vec![s.session.project().clone()];
        let hand = |s: &mut AppState, w| {
            let (id, p) = outline(w);
            s.run(id, p).unwrap();
        };
        hand(&mut s, 51);
        seen.push(s.session.project().clone());
        agent(&mut s, &[outline(61), outline(62)]);
        seen.push(s.session.project().clone());
        hand(&mut s, 71);
        hand(&mut s, 72);
        seen.push(s.session.project().clone());
        agent(&mut s, &[outline(63), outline(64)]);
        s.end_turn();
        assert_eq!(s.session.undo_depth(), 5);
        s.run("edit.undo", json!({}));
        assert_eq!(*s.session.project(), seen[3]);
        s.run("edit.undo", json!({}));
        s.run("edit.undo", json!({}));
        assert_eq!(*s.session.project(), seen[2]);
        s.run("edit.undo", json!({}));
        assert_eq!(*s.session.project(), seen[1]);
        s.run("edit.undo", json!({}));
        assert_eq!(*s.session.project(), seen[0]);
        // An undo in the middle of a turn takes back the whole turn so far.
        agent(&mut s, &[outline(65), outline(66)]);
        s.run("edit.undo", json!({}));
        assert_eq!(*s.session.project(), seen[0]);
    }
    #[test]
    fn chunks_and_tool_updates_merge() {
        let mut c = Chat::default();
        let tool = |s: &str| Entry::Tool {
            title: "erc".into(),
            status: s.into(),
        };
        c.push(Entry::Agent("a".into()));
        c.push(Entry::Agent("b".into()));
        c.push(tool("pending"));
        c.push(tool("completed"));
        c.push(tool("pending"));
        assert_eq!(
            c.entries,
            [
                Entry::Agent("ab".into()),
                tool("completed"),
                tool("pending")
            ]
        );
    }
}
