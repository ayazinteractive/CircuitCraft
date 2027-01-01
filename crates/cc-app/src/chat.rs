//! The assistant panel: one agent, one conversation per project, and the gate its tool calls go through.
mod service;
use crate::pointer;
use crate::state::{AppState, Done, Workspace};
use cc_agent::client::{Attachment, Setting, SignIn};
use cc_agent::gate::{self, Mode, Verdict};
use cc_agent::{Call, Client, ClientEvent, Entry, PermissionOption};
use cc_engine::Access;
use cc_mcp::bridge::{Request, Server, TOKEN_ENV};
use cc_model::{Cancel, Project, SheetId};
use cc_ui::chat::{Event, Item};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub const MODES: [(&str, Mode); 3] = [
    ("Ask first", Mode::AskFirst),
    ("Make edits", Mode::MakeEdits),
    ("Do everything", Mode::DoEverything),
];
/// What the user can attach to a message.
const ATTACH: [&str; 3] = [
    "ERC and DRC findings",
    "Picture of the sheet",
    "Picture of the board",
];
/// Entries of a conversation that are kept on disk, and while the app runs.
const KEPT: usize = 400;
const MOST: usize = 1000;
/// Bytes of text in one entry; what follows starts another one.
const LONG: usize = 100_000;
/// Answers to a permission request that get a button.
const ANSWERS: usize = 8;
/// Seconds a question has to stand still before a click counts.
const SETTLE: f64 = 0.5;
const STOPPED: &str = "The user stopped this turn";

#[derive(Default)]
pub struct Chat {
    pub open: bool,
    pub draft: String,
    pub entries: Vec<Entry>,
    /// The number of the first entry: it grows as old ones go, so that a row keeps its number.
    first: usize,
    /// The agents we know; searched for when the panel opens.
    pub agents: Option<Vec<cc_agent::AgentKind>>,
    /// Index of the agent in use or used last.
    agent: Option<usize>,
    client: Option<Client>,
    ready: bool,
    busy: bool,
    stopping: bool,
    permissions: Vec<Permission>,
    /// The agent's tools reach the open project through this bridge.
    server: Option<Server>,
    /// The tool call waiting for the user's approval.
    asking: Option<Request>,
    /// The tool call that runs: cancelled when the agent no longer wants it.
    running: Option<Cancel>,
    planning: bool,
    /// The folder the agent's file commands can access.
    root: Option<PathBuf>,
    /// Why the agent needs a sign-in, and its own ways to do it.
    login: Option<(String, Vec<SignIn>)>,
    signing_in: bool,
    settings: Vec<Setting>,
    show_settings: bool,
    /// The service being set up, and the one whose key the keychain is asked for.
    form: Option<service::Form>,
    waiting: Option<(usize, service::Waiting)>,
    commands: Vec<(String, String)>,
    usage: String,
    attached: Vec<Attachment>,
    /// What is open and selected as the message is sent.
    screen: String,
    /// The last message, to send it again after a failure.
    last: Option<(String, Vec<Attachment>)>,
    failed: bool,
    /// Send the last message again as soon as the agent is ready.
    resend: bool,
    /// The project revision right after the last answer, while its changes are one undo step on top.
    undo: Option<u64>,
    /// The project before the answer in progress.
    before: Option<Arc<Project>>,
    /// The user changed the project during the answer.
    mixed: bool,
    /// The project as the last answer left it, once the user has undone that.
    undone: Option<Arc<Project>>,
    /// The project this conversation belongs to: its main sheet and its folder.
    project: Option<(SheetId, Option<PathBuf>)>,
    /// Where the project was just saved. Only this tells "Save as" from opening a copy of the folder.
    pub saved: Option<PathBuf>,
    /// The agent's own command opens another project, so the conversation goes along.
    moves: bool,
    /// The agent's name for the conversation, to go on with it later.
    session: Option<String>,
    /// Where conversations are kept; tests set it.
    store: Option<PathBuf>,
}
/// A conversation on disk. It is kept with the user's preferences and not in the project's folder, which others get.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    path: PathBuf,
    agent: String,
    session: Option<String>,
    entries: Vec<Entry>,
}
/// Our program for agents. It is beside this one.
fn program() -> PathBuf {
    let name = format!("circuitcraft-cli{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe().map_or(name.clone().into(), |p| p.with_file_name(name))
}
/// The agents on this computer, and the services with a key.
fn look() -> Vec<cc_agent::AgentKind> {
    let mut all = cc_agent::discover();
    all.extend(service::agents());
    all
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
    text: String,
    options: Vec<PermissionOption>,
    /// It became another one while it was on the screen.
    changed: bool,
}
/// The words of a button for an answer the agent offers, and its place. What it does comes from its kind; the name
/// the agent gave it is only quoted.
fn answer(o: &PermissionOption, all: &[PermissionOption]) -> (u8, &'static str) {
    // One id with two meanings: the agent reads it as it likes.
    if all.iter().any(|x| x.id == o.id && x.kind != o.kind) {
        return (4, "May allow");
    }
    match o.kind.as_str() {
        "allow_once" => (0, "Allow once"),
        "allow_always" => (1, "Always allow"),
        "reject_once" => (2, "Reject"),
        "reject_always" => (3, "Always reject"),
        _ => (4, "May allow"),
    }
}
/// A request of the agent's tools as text, command by command.
fn requested(r: &Request) -> String {
    let all = r.commands.iter().map(|(id, p)| format!("{id} {p}"));
    cc_agent::client::visible(&all.collect::<Vec<_>>().join("\n"))
}
pub(crate) fn label(id: &str) -> &str {
    let found = cc_engine::commands().iter().find(|c| c.id == id);
    found.map_or(id, |c| c.label)
}
/// The name of a tool call in the conversation: a tool of ours in plain words, everything else as the agent calls it.
/// Only a whole name counts, and never for a kind that acts outside the app. Permission requests do not use it.
fn title(call: &Call) -> String {
    let name = &call.title;
    let bare = name.strip_prefix("Tool: ").unwrap_or(name);
    let tool = ["mcp__circuitcraft__", "circuitcraft/"];
    let tool = tool.iter().find_map(|p| bare.strip_prefix(p));
    let word = |t: &&str| {
        !t.is_empty()
            && t.bytes()
                .all(|b| b.is_ascii_lowercase() || b"_0123456789".contains(&b))
    };
    let ours = ["read", "search", "think", "other"].contains(&&*call.kind);
    let Some(tool) = tool.filter(word).filter(|_| ours) else {
        return name.clone();
    };
    let input = call.detail.lines().next().unwrap_or_default();
    let input: serde_json::Value = serde_json::from_str(input).unwrap_or_default();
    // Some agents put the arguments one level down.
    let input = input.get("arguments").unwrap_or(&input);
    match tool {
        "call_command" => match input["id"].as_str() {
            Some(id) => label(id).to_owned(),
            None => "Run a command".into(),
        },
        "batch" => match input["commands"].as_array().map(Vec::len) {
            Some(n) => format!("Run {n} commands"),
            None => "Run commands".into(),
        },
        tool => {
            let mut words = tool.replace('_', " ");
            if let Some(first) = words.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            words
        }
    }
}
impl Chat {
    fn note(&mut self, text: impl Into<String>) {
        let e = Entry::Notice(text.into());
        if self.entries.last() != Some(&e) {
            self.entries.push(e);
        }
    }
    fn push(&mut self, e: Entry) {
        let turn = self
            .entries
            .iter()
            .rposition(|e| matches!(e, Entry::User(_)));
        let turn = self.entries.iter_mut().skip(turn.unwrap_or(0));
        match e {
            Entry::Agent(new) => match self.entries.last_mut() {
                Some(Entry::Agent(text)) if text.len() < LONG => text.push_str(&new),
                _ if new.trim().is_empty() => {}
                _ => self.entries.push(Entry::Agent(new.trim_start().into())),
            },
            Entry::Thought(new) => match self.entries.last_mut() {
                Some(Entry::Thought(text)) if text.len() < LONG => text.push_str(&new),
                _ if new.trim().is_empty() => {}
                _ => self.entries.push(Entry::Thought(new.trim_start().into())),
            },
            // A change of the same tool call or plan does not add a new row.
            Entry::Tool(new) => {
                let old = turn.filter_map(|e| match e {
                    Entry::Tool(c) if c.id == new.id => Some(c),
                    _ => None,
                });
                match old.last() {
                    Some(old) => *old = new,
                    None => self.entries.push(Entry::Tool(new)),
                }
            }
            Entry::Plan(new) => {
                let old = turn.filter_map(|e| match e {
                    Entry::Plan(p) => Some(p),
                    _ => None,
                });
                match old.last() {
                    Some(old) => *old = new,
                    None if new.is_empty() => {}
                    None => self.entries.push(Entry::Plan(new)),
                }
            }
            e => self.entries.push(e),
        }
    }
    /// Forgets the oldest entries of a long conversation.
    fn trim(&mut self) {
        let old = self.entries.len().saturating_sub(MOST);
        self.entries.drain(..old);
        self.first += old;
    }
    /// The entries give way to others.
    fn clear(&mut self) {
        self.first += self.entries.len();
        self.entries.clear();
    }
    /// The agent works on a message.
    pub(crate) fn working(&self) -> bool {
        self.busy
    }
    pub(crate) fn name(&self) -> &'static str {
        let agents = self.agents.as_deref().unwrap_or_default();
        let agent = self.agent.and_then(|i| agents.get(i));
        agent.map_or("the agent", |a| a.name)
    }
    /// The turn is over: nothing waits or runs any more.
    fn rest(&mut self) {
        self.busy = false;
        self.stopping = false;
        self.asking = None;
        self.permissions.clear();
        for e in &mut self.entries {
            if let Entry::Tool(c) = e
                && ["pending", "in_progress"].contains(&&*c.status)
            {
                c.status = "cancelled".into();
            }
        }
    }
    fn disconnect(&mut self) {
        self.rest();
        // What still runs belongs to nobody.
        if let Some(c) = &self.running {
            c.cancel();
        }
        if let Some(client) = self.client.take() {
            // The agent gets a moment to leave by itself; the window does not wait for that.
            std::thread::spawn(move || drop(client));
        }
        self.server = None;
        self.ready = false;
        self.planning = false;
        self.login = None;
        self.signing_in = false;
        self.settings.clear();
        self.commands.clear();
        self.usage.clear();
    }
    /// Called only when the user picks an agent.
    fn connect(&mut self, i: usize, dir: &Path, ctx: &egui::Context) {
        let agent = self.agents.as_ref().and_then(|a| a.get(i));
        let own = agent.filter(|a| service::of(a.name).is_some());
        let cli = own.and_then(|a| a.path.clone()).unwrap_or_else(program);
        if cli.exists() {
            return self.connect_with(i, dir, &cli, ctx);
        }
        self.note(format!(
            "{} is missing. Reinstall or rebuild CircuitCraft.",
            cli.display()
        ));
    }
    fn connect_with(&mut self, i: usize, dir: &Path, cli: &Path, ctx: &egui::Context) {
        let Some(agent) = self.agents.as_ref().and_then(|a| a.get(i)).cloned() else {
            return;
        };
        self.disconnect();
        // Another agent does not know the session of this one.
        let earlier = self.session.take().filter(|_| self.agent == Some(i));
        let (wake, wake_too) = (ctx.clone(), ctx.clone());
        let started = (|| {
            std::fs::create_dir_all(dir)?;
            let server = Server::start(move || wake.request_repaint())?;
            let args = ["mcp", "--connect", &server.addr().to_string()].map(str::to_owned);
            let env = [(TOKEN_ENV, server.token())];
            let mcp = (&*cli.to_string_lossy(), &args[..], &env[..]);
            let wake = move || wake_too.request_repaint();
            Ok::<_, std::io::Error>((Client::start(&agent, dir, mcp, earlier, wake)?, server))
        })();
        self.agent = Some(i);
        match started {
            Ok((client, server)) => {
                self.client = Some(client);
                self.server = Some(server);
                self.root = Some(dir.to_owned());
            }
            Err(e) => {
                self.resend = false;
                self.note(format!("Could not start {}: {e}", agent.name));
            }
        }
    }
    fn send(&mut self) {
        let text = self.draft.trim().to_owned();
        let with = std::mem::take(&mut self.attached);
        let names: Vec<&str> = with.iter().map(Attachment::name).collect();
        let shown = match names.join(", ") {
            n if n.is_empty() => text.clone(),
            n => format!("{text}\n\nAttached: {n}"),
        };
        if self.prompt(&text, &with) {
            self.entries.push(Entry::User(shown));
            self.draft.clear();
            self.last = Some((text, with));
        } else {
            self.attached = with;
        }
    }
    fn prompt(&mut self, text: &str, with: &[Attachment]) -> bool {
        let mut with = with.to_vec();
        if self.undone.is_some() {
            with.push(Attachment::Text {
                name: "Note".into(),
                text: "The user has undone all changes your last answer made to the project. Files it wrote are still there.".into(),
            });
        }
        if !self.screen.is_empty() {
            with.push(Attachment::Text {
                name: "Screen".into(),
                text: std::mem::take(&mut self.screen),
            });
        }
        let sent = match &mut self.client {
            Some(c) => c.prompt(text, &with).map_err(|e| e.to_string()),
            None => Err("Connect to an agent first.".into()),
        };
        self.failed = false;
        match sent {
            Ok(()) => {
                self.busy = true;
                self.undone = None;
                (self.before, self.mixed) = (None, false);
                true
            }
            Err(e) => {
                self.note(e);
                false
            }
        }
    }
    /// The file of the conversation about the project in `path`.
    fn file(&self, path: &Path) -> Option<PathBuf> {
        let dir = match &self.store {
            Some(d) => d.clone(),
            None if cfg!(test) => return None,
            None => crate::prefs::default_path()?.with_file_name("conversations"),
        };
        // FNV-1a: the same in every version, unlike the hash of the standard library.
        let bytes = path.as_os_str().as_encoded_bytes();
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        });
        Some(dir.join(format!("{hash:016x}.json")))
    }
    fn save(&mut self) {
        let path = self.project.as_ref().and_then(|p| p.1.clone());
        let Some((path, file)) = path.and_then(|p| Some((p.clone(), self.file(&p)?))) else {
            return;
        };
        let agents = self.agents.as_deref().unwrap_or_default();
        let agent = self.agent.and_then(|i| agents.get(i));
        let skip = self.entries.len().saturating_sub(KEPT);
        let kept = Kept {
            path,
            agent: agent.map(|a| a.name.to_owned()).unwrap_or_default(),
            session: self.session.clone(),
            entries: self.entries.iter().skip(skip).cloned().collect(),
        };
        let written = if kept.entries.is_empty() {
            match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            write_private(&file, &json!(kept).to_string())
        };
        if let Err(e) = written {
            self.note(format!("The conversation could not be saved: {e}"));
        }
    }
    fn load(&self, path: &Path) -> Kept {
        let text = self.file(path).and_then(|f| std::fs::read(f).ok());
        let kept: Kept = text
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
        // Another path with the same hash.
        if kept.path == path {
            kept
        } else {
            Kept::default()
        }
    }
}
/// Writes a file only this user can read, whole or not at all.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = file.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&part)?.write_all(text.as_bytes())?;
    std::fs::rename(part, file)
}
/// Is there an agent to ask? For buttons that lead here.
pub fn installed(s: &mut AppState) -> bool {
    let agents = s.chat.agents.get_or_insert_with(look);
    agents.iter().any(|a| a.path.is_some())
}
/// Opens the panel with a finding attached and a question the user can change and send.
pub fn ask_about(ctx: &egui::Context, s: &mut AppState, finding: &str) {
    s.chat.open = true;
    s.chat.attached.push(Attachment::Text {
        name: "Finding".into(),
        text: finding.into(),
    });
    if s.chat.draft.trim().is_empty() {
        s.chat.draft = "What does this mean, and how do I fix it?".into();
    }
    cc_ui::chat::focus(ctx);
}
/// The right-click menu of a finding; none without an agent to ask.
pub fn ask_menu(row: &egui::Response, s: &mut AppState, finding: &str) {
    if !installed(s) {
        return;
    }
    row.context_menu(|ui| {
        cc_look::Tokens::menu(ui);
        ui.set_min_width(200.0);
        if ui.button("Ask about this").clicked() {
            ask_about(ui.ctx(), s, finding);
            ui.close();
        }
    });
}
fn selected(s: &AppState) -> &[cc_model::Item] {
    match s.here {
        Workspace::Schematic => &s.schematic.selected,
        Workspace::Pcb => &s.board.selected,
        _ => &[],
    }
}
/// What is open and selected, for a line in the panel and for the agent.
fn screen(s: &AppState) -> (String, String) {
    let p = s.session.project();
    let (mut short, mut long) = match s.here {
        Workspace::Schematic => {
            let sheet = p.sheets.get(&s.schematic.sheet).map_or("", |x| &x.name);
            (
                format!("sheet {sheet}"),
                format!("the schematic editor with the sheet {}", json!(sheet)),
            )
        }
        Workspace::Pcb => ("board".to_owned(), "the board editor".to_owned()),
        Workspace::Simulate => ("simulation".to_owned(), "the simulation".to_owned()),
        Workspace::View3d => ("3D view".to_owned(), "the 3D view of the board".to_owned()),
        Workspace::Library => ("library".to_owned(), "the library".to_owned()),
    };
    long.insert_str(0, "Open: ");
    let picked = selection(s);
    if !picked.is_empty() {
        let names: Vec<&str> = selected(s)
            .iter()
            .filter_map(|i| designator(p, i))
            .take(4)
            .collect();
        let count = selected(s).len();
        let names = match names.len() {
            0 => format!("{count} selected"),
            n if n < count => format!("{} and {} more", names.join(", "), count - n),
            _ => names.join(", "),
        };
        short += &format!(" · {names}");
        long += &format!("\nSelected, which is what \"this\" means:\n{picked}");
    }
    (short, long)
}
fn designator<'a>(p: &'a Project, item: &cc_model::Item) -> Option<&'a str> {
    match item {
        cc_model::Item::Symbol(sheet, id) => {
            p.sheets.get(sheet)?.symbols.get(id).map(|x| &*x.designator)
        }
        cc_model::Item::Footprint(id) | cc_model::Item::Pad(id, _) => {
            p.board.as_ref()?.footprints.get(id).map(|x| &*x.designator)
        }
        _ => None,
    }
}
/// The selected things by the names that commands take.
fn selection(s: &AppState) -> String {
    let p: &Project = s.session.project();
    let mut out = Vec::new();
    for item in selected(s) {
        let mut line = json!(item);
        if let Some(name) = designator(p, item) {
            line = json!({"designator": name, "item": line});
        }
        out.push(line.to_string());
        if out.len() == 200 {
            out.push("and more".into());
            break;
        }
    }
    out.join("\n")
}
fn attach(s: &mut AppState, what: usize) {
    let name = ATTACH.get(what).copied().unwrap_or_default();
    let picture = |what: &str| {
        let sheet = json!(s.schematic.sheet);
        let mut ask = json!({"what": what});
        if what == "schematic" && s.session.project().sheets.contains_key(&s.schematic.sheet) {
            ask["sheet"] = sheet;
        }
        let mut copy = s.session.clone();
        let view = copy.execute("view.svg", &ask)?;
        let base64 = cc_mcp::png(&view)?;
        Ok::<_, cc_engine::CommandError>(Attachment::Png {
            name: name.into(),
            base64,
        })
    };
    let text = |text| Attachment::Text {
        name: name.into(),
        text,
    };
    let made = match what {
        0 => {
            let mut copy = s.session.clone();
            let mut out = String::new();
            for id in ["erc.run", "drc.run"] {
                // A project without a board has no DRC.
                if let Ok(v) = copy.execute(id, &json!({})) {
                    let v = cc_mcp::shorten(id, v);
                    out += &format!("{}: {v}\n", label(id));
                }
            }
            Ok(text(out))
        }
        1 => picture("schematic").map_err(|e| e.message),
        _ => picture("board").map_err(|e| e.message),
    };
    match made {
        Ok(a) => {
            s.chat.attached.retain(|x| x.name() != a.name());
            s.chat.attached.push(a);
        }
        Err(e) => s.warn(e),
    }
}
/// Called every frame, even while the panel is closed.
pub fn poll(ctx: &egui::Context, s: &mut AppState) {
    follow(s);
    if let Some((i, key)) = service::poll(&mut s.chat, &s.prefs) {
        start(ctx, s, i, Some(key));
    }
    let (now, by_agent) = (s.session.project().clone(), s.in_turn());
    if s.chat.busy {
        let before = s.chat.before.get_or_insert_with(|| now.clone());
        s.chat.mixed |= !by_agent && !Arc::ptr_eq(before, &now);
    }
    tools(ctx, s);
    // A tool call that is still running belongs to the turn that started it.
    if !s.chat.busy && s.work.is_none() && !s.pointer.busy() {
        s.end_turn();
        // Offered only if one step brings back exactly what was there before the answer.
        if let Some(before) = s.chat.before.take()
            && by_agent
            && !std::mem::take(&mut s.chat.mixed)
            && !Arc::ptr_eq(&before, &now)
        {
            let mut copy = s.session.clone();
            let back = copy.execute("edit.undo", &json!({})).is_ok();
            if back && *copy.project() == before {
                s.chat.undo = Some(s.session.revision());
            }
        }
    }
    let chat = &mut s.chat;
    let Some(client) = &mut chat.client else {
        return;
    };
    let mut refused = None;
    for event in client.poll() {
        match event {
            ClientEvent::Ready { resumed } => {
                chat.ready = true;
                chat.signing_in = false;
                chat.login = None;
                let session = chat.client.as_ref().and_then(Client::session);
                chat.session = session.map(str::to_owned);
                let resend = std::mem::take(&mut chat.resend);
                let said = |e: &Entry| matches!(e, Entry::User(_) | Entry::Agent(_));
                if !resumed && !resend && chat.entries.iter().any(said) {
                    chat.note(format!(
                        "{} does not remember the conversation above.",
                        chat.name()
                    ));
                }
                if resend && let Some((text, with)) = chat.last.clone() {
                    chat.prompt(&text, &with);
                }
            }
            ClientEvent::Entry(e) => chat.push(e),
            ClientEvent::Permission { id, text, options } => {
                chat.open = true;
                let old = chat.permissions.iter_mut().find(|p| p.id == id);
                let changed = old.is_some();
                let new = Permission {
                    id,
                    text,
                    options,
                    changed,
                };
                match old {
                    Some(p) => *p = new,
                    None => chat.permissions.push(new),
                }
            }
            ClientEvent::PermissionGone(id) => chat.permissions.retain(|p| p.id != id),
            ClientEvent::Planning(on) => chat.planning = on,
            ClientEvent::Settings(all) => chat.settings = all,
            ClientEvent::Commands(all) => chat.commands = all,
            ClientEvent::Usage { used, size, cost } => {
                let part = (used * 100).checked_div(size);
                let part = part.map(|p| format!("{p}% of its memory used"));
                let all = [part.unwrap_or_default(), cost];
                let all: Vec<&str> = all.iter().map(|s| s.trim()).collect();
                chat.usage = all.join(" · ").trim_matches([' ', '·']).to_owned();
            }
            ClientEvent::TurnEnded(why) => {
                chat.rest();
                match why.as_str() {
                    "end_turn" => {}
                    "cancelled" => chat.note("Stopped."),
                    "max_tokens" => {
                        chat.note("The answer was cut off at the agent's length limit. Send “go on” to continue.")
                    }
                    "max_turn_requests" => {
                        chat.note("The agent reached its limit of steps for one message. Send “go on” to continue.")
                    }
                    "refusal" => chat.note(
                        "The agent declined to answer. Start a new conversation or ask in another way.",
                    ),
                    "error" => chat.failed = true,
                    other => chat.note(format!("The agent ended its turn: {other}")),
                }
                chat.save();
            }
            ClientEvent::NeedsLogin { why, .. } if service::of(chat.name()).is_some() => {
                refused = Some(why);
            }
            ClientEvent::NeedsLogin { why, methods } => {
                chat.signing_in = false;
                chat.open = true;
                chat.login = Some((why, methods));
            }
            ClientEvent::Exited(why) => {
                // What was lost can be asked again.
                let lost = chat.busy || std::mem::take(&mut chat.resend);
                chat.note(format!("{} stopped: {why}", chat.name()));
                chat.disconnect();
                chat.failed = lost && chat.last.is_some();
                chat.save();
            }
        }
    }
    if let Some(why) = refused
        && let (Some(i), Some(x)) = (chat.agent, service::of(chat.name()))
    {
        chat.disconnect();
        chat.open = true;
        service::open(chat, &s.prefs, i, x, Some(why));
    }
    chat.trim();
    let pause = if chat.busy { 100 } else { 500 };
    ctx.request_repaint_after(std::time::Duration::from_millis(pause));
}
/// Keeps the conversation with its project: another project has another conversation, and an agent that was started
/// for the old one must not change the new one.
fn follow(s: &mut AppState) {
    let now = (s.session.project().root, s.path.clone());
    let chat = &mut s.chat;
    let saved = chat.saved.take();
    if chat.project.as_ref() != Some(&now) {
        let new = now.1.clone();
        let first = chat.project.is_none();
        // A copy of the folder has the same main sheet. It is another project unless we have just made it.
        let same = !chat.moves
            && saved.is_some()
            && saved == now.1
            && chat.project.as_ref().is_some_and(|old| old.0 == now.0);
        if first || !same {
            chat.save();
            let moves = chat.moves || first;
            if !moves {
                if chat.client.is_some() {
                    chat.note("The project was closed, so the agent was disconnected.");
                    chat.save();
                }
                chat.disconnect();
                chat.attached.clear();
                chat.last = None;
                chat.failed = false;
                chat.resend = false;
                chat.clear();
                chat.session = None;
            }
            chat.undo = None;
            chat.undone = None;
            let kept = new.map(|p| chat.load(&p)).unwrap_or_default();
            if chat.client.is_none() && !kept.agent.is_empty() {
                let agents = chat.agents.get_or_insert_with(look);
                chat.agent = agents.iter().position(|a| a.name == kept.agent);
                chat.session = kept.session;
            }
            // All rows get new numbers.
            chat.first += chat.entries.len() + kept.entries.len();
            chat.entries.splice(0..0, kept.entries);
        }
        chat.project = Some(now);
        if same {
            chat.save();
        }
    }
    if s.work.is_none() {
        s.chat.moves = false;
        s.chat.running = None;
    }
}
/// Passes the agent's tool call through the permission gate.
fn tools(ctx: &egui::Context, s: &mut AppState) {
    if let (Some(w), Some(c)) = (&s.work, &s.chat.running)
        && c.is_cancelled()
        && matches!(w.done(), Done::Agent(_))
    {
        w.cancel.cancel();
    }
    let gone = |r: &Request| r.cancel.is_cancelled();
    if s.chat.asking.as_ref().is_some_and(gone) {
        s.chat.asking = None;
    }
    if let Some(r) = pointer::step(ctx, s) {
        carry_out(s, r);
    }
    if (s.chat.stopping || s.chat.server.is_none())
        && let Some(r) = s.pointer.stop()
    {
        r.refuse(STOPPED);
    }
    loop {
        let waits = s.work.is_some() || s.chat.asking.is_some() || s.pointer.busy();
        if waits && !s.chat.stopping {
            return;
        }
        let Some(request) = s.chat.server.as_ref().and_then(Server::try_recv) else {
            return;
        };
        if s.chat.stopping {
            request.refuse(STOPPED);
            continue;
        }
        if gone(&request) {
            continue;
        }
        // A bad value in the preferences file gets the strictest mode.
        let mode = MODES
            .get(s.prefs.permission)
            .map_or(Mode::AskFirst, |m| m.1);
        match verdict(mode, s.chat.planning, &request.commands) {
            Verdict::Allow => launch(ctx, s, request),
            Verdict::Refuse => {
                let what = names(&request);
                s.chat.note(format!(
                    "Refused: {what}. The agent is in plan mode, which changes nothing. Change its mode to go on."
                ));
                request
                    .refuse("The project cannot be changed in plan mode. Leave plan mode first.");
            }
            Verdict::Ask if requested(&request).len() > cc_agent::client::LONGEST => {
                s.chat
                    .note("Refused: a request that is too long to show to you.");
                request.refuse("The request is too long to show to the user. Split it.");
            }
            Verdict::Ask => {
                s.chat.open = true;
                s.chat.asking = Some(request);
            }
        }
    }
}
/// The commands of a request by their labels.
fn names(r: &Request) -> String {
    let mut all: Vec<&str> = r.commands.iter().map(|c| label(&c.0)).collect();
    all.dedup();
    let more = all.len().saturating_sub(3);
    all.truncate(3);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    all.join(", ") + &more
}
fn launch(ctx: &egui::Context, s: &mut AppState, request: Request) {
    if let Some(r) = pointer::start(ctx, s, request) {
        carry_out(s, r);
    }
}
fn carry_out(s: &mut AppState, request: Request) {
    if request.cancel.is_cancelled() {
        return;
    }
    // The project may have been saved elsewhere since the agent started.
    let roots = s.chat.root.iter().chain(&s.path).cloned().collect();
    let access = Access {
        roots: Some(roots),
        ..Default::default()
    };
    let (cmds, batch) = (request.commands.clone(), request.batch);
    s.chat.running = Some(request.cancel.clone());
    s.chat.moves = cmds.iter().any(|c| {
        let replaces = ["new", "open", "sample", "import_kicad"];
        c.0.strip_prefix("project.")
            .is_some_and(|c| replaces.contains(&c))
    });
    s.start("Assistant…", cmds, batch, access, Done::Agent(request));
}
/// A request in full, in a box that scrolls and says so.
fn whole(ui: &mut egui::Ui, text: &str) {
    let area = egui::ScrollArea::vertical()
        .id_salt(("cc_request", text))
        .max_height(180.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
        });
    if area.content_size.y > area.inner_rect.height() + 1.0 {
        let hint = "There is more. Scroll to read all of it.";
        cc_ui::dock::note(ui, cc_ui::shell::Tone::Warning, hint);
    }
}
/// Has the question been on the screen for a moment, unchanged and in the same place? A click that was meant for what
/// was there before must not answer it.
fn settled(ui: &egui::Ui, question: impl std::hash::Hash) -> bool {
    use std::hash::{Hash as _, Hasher as _};
    let mut hash = std::hash::DefaultHasher::new();
    (question, ui.cursor().top().to_bits()).hash(&mut hash);
    let (now, new) = (ui.input(|i| i.time), hash.finish());
    let since = ui.data_mut(|d| {
        let kept = d.get_temp_mut_or(settle_id(), (new, now));
        if kept.0 != new {
            *kept = (new, now);
        }
        kept.1
    });
    let left = since + SETTLE - now;
    if left > 0.0 {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    left <= 0.0
}
fn settle_id() -> egui::Id {
    egui::Id::unique("cc_settled")
}
/// The next question starts anew, even if it is the same.
fn answered(ui: &egui::Ui) {
    ui.data_mut(|d| d.remove::<(u64, f64)>(settle_id()));
}
fn ask(ui: &mut egui::Ui, s: &mut AppState) {
    let Some(request) = &s.chat.asking else {
        return;
    };
    let mut answer = None;
    let what = names(request);
    egui::Frame::NONE.inner_margin(12.0).show(ui, |ui| {
        ui.label(format!("The assistant wants to: {what}"));
        let text = requested(request);
        whole(ui, &text);
        let ready = settled(ui, &text);
        ui.horizontal(|ui| {
            if !ready {
                ui.disable();
            }
            if cc_ui::forms::push_button(ui, "Allow", true) {
                answer = Some(true);
            }
            if cc_ui::forms::push_button(ui, "Deny", false) {
                answer = Some(false);
            }
        });
    });
    if answer.is_some() {
        answered(ui);
    }
    match (answer, answer.and_then(|_| s.chat.asking.take())) {
        (Some(true), Some(r)) => launch(ui.ctx(), s, r),
        (_, Some(r)) => {
            s.chat.note(format!("You denied: {what}"));
            r.refuse("The user denied this request");
        }
        _ => {}
    }
}
/// Permission is given only by the button the user clicks.
fn permission(ui: &mut egui::Ui, chat: &mut Chat) {
    let more = chat.permissions.len().saturating_sub(1);
    let Some(p) = chat.permissions.first() else {
        return;
    };
    let mut answer_id: Option<Option<String>> = None;
    egui::Frame::NONE.inner_margin(12.0).show(ui, |ui| {
        let more = if more > 0 {
            format!(" ({more} more after this)")
        } else {
            String::new()
        };
        let mut text = format!("{} asks for your permission{more}", chat.name());
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        ui.label(text);
        if p.changed {
            let text = "This request changed while it was shown. Read it again.";
            cc_ui::dock::note(ui, cc_ui::shell::Tone::Warning, text);
        }
        let mut options: Vec<_> = p.options.iter().collect();
        options.sort_by_key(|o| answer(o, &p.options).0);
        let mut text = p.text.clone();
        let hidden = options.len().saturating_sub(ANSWERS);
        if hidden > 0 {
            text += &format!("\n\n{hidden} more answers the agent offers are not shown.");
        }
        options.truncate(ANSWERS);
        let mut buttons = Vec::new();
        for o in options {
            let (place, verb) = answer(o, &p.options);
            let said = o.name.split_whitespace().collect::<Vec<_>>().join(" ");
            let known = verb.to_lowercase();
            let plain = |w: &str| known.split(' ').any(|k| k == w.to_lowercase());
            let name = if place < 4 && said.split(' ').all(|w| w.is_empty() || plain(w)) {
                verb.to_owned()
            } else if said.chars().count() > 28 {
                text += &format!("\n\n{verb}:\n{said}");
                format!("{verb}: “{}…”", said.chars().take(27).collect::<String>())
            } else {
                format!("{verb}: “{said}”")
            };
            buttons.push((name, o));
        }
        whole(ui, &text);
        let ready = settled(ui, (&p.id, &text));
        ui.horizontal_wrapped(|ui| {
            if !ready {
                ui.disable();
            }
            let main = buttons
                .iter()
                .position(|(_, o)| answer(o, &p.options).0 == 0);
            for (i, (name, o)) in buttons.iter().enumerate() {
                if cc_ui::forms::push_button(ui, name, main == Some(i)) {
                    answer_id = Some(Some(o.id.clone()));
                }
            }
            if cc_ui::forms::push_button(ui, "Cancel", false) {
                answer_id = Some(None);
            }
        });
    });
    if let Some(option) = answer_id {
        answered(ui);
        let p = chat.permissions.remove(0);
        if let Some(c) = &mut chat.client
            && let Err(e) = c.answer_permission(&p.id, option.as_deref())
        {
            chat.note(e.to_string());
        }
    }
}
/// What to do when the agent needs a sign-in. We never see a password: the agent does it, or the user in a terminal.
fn login(ui: &mut egui::Ui, chat: &mut Chat) -> Option<Event> {
    let (why, methods) = chat.login.as_ref()?;
    let agents = chat.agents.as_deref().unwrap_or_default();
    let agent = chat.agent.and_then(|i| agents.get(i));
    let (mut method, mut event) = (None, None);
    egui::Frame::NONE.inner_margin(12.0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        cc_ui::forms::heading(ui, &format!("Sign in to {}", chat.name()));
        ui.add(egui::Label::new(why).wrap());
        if chat.signing_in {
            ui.add(
                egui::Label::new(
                    "Finish the sign-in where the agent opened it, for example in your browser.",
                )
                .wrap(),
            );
        }
        ui.add_enabled_ui(!chat.signing_in, |ui| {
            for (i, m) in methods.iter().enumerate() {
                if cc_ui::forms::push_button(ui, &m.name, i == 0) {
                    method = Some(m.id.clone());
                }
                if !m.description.is_empty() {
                    ui.add(egui::Label::new(&m.description).wrap());
                }
            }
        });
        if let Some(a) = agent {
            let text = if methods.is_empty() {
                "Sign in with this command in a terminal, then connect again:"
            } else {
                "Or sign in with this command in a terminal and connect again:"
            };
            ui.add(egui::Label::new(text).wrap());
            cc_ui::chat::command_row(ui, a.name, a.login);
        }
        if cc_ui::forms::push_button(ui, "Connect again", methods.is_empty())
            && let Some(i) = chat.agent
        {
            event = Some(Event::Connect(i));
        }
    });
    if let (Some(id), Some(c)) = (method, &mut chat.client) {
        match c.sign_in(&id) {
            Ok(()) => chat.signing_in = true,
            Err(e) => chat.note(e.to_string()),
        }
    }
    event
}
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    let names = MODES.map(|m| m.0);
    cc_ui::dock::title(ui, "Assistant", None);
    service::show(ui, &mut s.chat, &mut s.prefs);
    if s.chat.form.is_some() {
        return;
    }
    let (sees, _) = screen(s);
    let chat = &mut s.chat;
    let mut set = None;
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(12, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            cc_ui::forms::choice_row(ui, "Permission", &names, &mut s.prefs.permission);
            for x in chat.settings.iter().filter(|_| chat.show_settings) {
                let names: Vec<&str> = x.choices.iter().map(|c| c.1.as_str()).collect();
                let now = x.choices.iter().position(|c| c.0 == x.now);
                let mut now = now.unwrap_or(usize::MAX);
                if cc_ui::forms::choice_row(ui, &x.name, &names, &mut now)
                    && let Some(c) = x.choices.get(now)
                {
                    set = Some((x.id.clone(), c.0.clone()));
                }
            }
        });
    if let (Some((id, value)), Some(c)) = (set, &mut chat.client) {
        match c.set(&id, &value) {
            Ok(()) => {
                // Our own agent forgets it with its process.
                if let Some(x) = s
                    .prefs
                    .services
                    .get_mut(chat.name())
                    .filter(|_| id == "model")
                {
                    x.model = value;
                }
            }
            Err(e) => chat.note(e.to_string()),
        }
    }
    let mut event = login(ui, chat);
    // One question at a time, so that none moves under the pointer.
    if s.work.is_none() && s.chat.asking.is_some() {
        ask(ui, s);
    } else {
        permission(ui, &mut s.chat);
    }
    let chat = &mut s.chat;
    let agents = chat.agents.get_or_insert_with(look);
    let agents: Vec<cc_ui::chat::Agent> = agents
        .iter()
        .map(|a| cc_ui::chat::Agent {
            name: a.name,
            install: a.path.is_none().then_some(a.install),
            service: service::of(a.name).is_some(),
            set_up: s.prefs.services.contains_key(a.name),
        })
        .collect();
    let any = agents.iter().any(|a| a.install.is_none() && !a.service);
    let connected = chat.client.is_some();
    let status = match () {
        () if chat.waiting.is_some() => "Waiting for the keychain…",
        () if !connected && any => {
            "These use the account you are signed in with on this computer, such as a Claude or ChatGPT subscription."
        }
        () if !connected => {
            "To use a Claude or ChatGPT subscription, install its agent. None was found on this computer."
        }
        () if chat.login.is_some() => "Sign-in needed",
        () if !chat.ready => "Connecting…",
        () if chat.stopping => "Stopping…",
        () if chat.planning => "Plan mode: changes nothing",
        () if chat.busy => "Working…",
        () if chat.usage.is_empty() => "Ready",
        () => &chat.usage,
    };
    let mut actions = Vec::new();
    if chat.failed && !chat.busy && !chat.resend && chat.login.is_none() {
        actions.push(("Try again", Event::Retry));
    }
    if !chat.busy && chat.undo == Some(s.session.revision()) {
        actions.push(("Undo the changes of this answer", Event::Undo));
    }
    let item = |i: usize| match chat.entries.get(i) {
        Some(Entry::User(t)) => Item::User(t),
        Some(Entry::Agent(t)) => Item::Agent(t),
        Some(Entry::Thought(t)) => Item::Thought(t),
        Some(Entry::Plan(p)) => Item::Plan(p),
        Some(Entry::Notice(t)) => Item::Notice(t),
        Some(Entry::Tool(c)) => Item::Tool {
            title: title(c).into(),
            status: &c.status,
            detail: &c.detail,
        },
        None => match actions.get(i - chat.entries.len()) {
            Some(a) => Item::Action(a.0, a.1),
            None => Item::Notice(""),
        },
    };
    let attached: Vec<&str> = chat.attached.iter().map(Attachment::name).collect();
    let view = cc_ui::chat::View {
        agents: &agents,
        agent: connected.then(|| chat.name()),
        status,
        settings: (!chat.settings.is_empty()).then_some(chat.show_settings),
        first: chat.first,
        count: chat.entries.len() + actions.len(),
        item: &item,
        commands: &chat.commands,
        attached: &attached,
        attach: &ATTACH,
        screen: &sees,
        busy: chat.busy,
        stopping: chat.stopping,
    };
    event = cc_ui::chat::chat(ui, &view, &mut chat.draft).or(event);
    if let Some(event) = event {
        act(ui.ctx(), s, event);
    }
}
fn connect(ctx: &egui::Context, s: &mut AppState, i: usize) {
    let agents = s.chat.agents.as_deref().unwrap_or_default();
    match agents.get(i).and_then(|a| service::of(a.name)) {
        Some(x) => service::pick(&mut s.chat, &s.prefs, i, x, ctx),
        None => start(ctx, s, i, None),
    }
}
/// Starts the agent; a service needs its key.
fn start(ctx: &egui::Context, s: &mut AppState, i: usize, key: Option<String>) {
    if let Some(key) = key
        && let Some(a) = s.chat.agents.as_mut().and_then(|a| a.get_mut(i))
    {
        let choice = s.prefs.services.get(a.name).cloned().unwrap_or_default();
        let url = service::of(a.name).map_or("", |x| service::address(x, &choice));
        a.more = vec!["agent".into(), a.name.into(), url.into(), choice.model];
        a.env = vec![(cc_llm::KEY_ENV, key)];
    }
    match s.path.clone().or_else(crate::state::projects_dir) {
        Some(dir) => s.chat.connect(i, &dir, ctx),
        None => s
            .chat
            .note("Could not connect: no home folder was found. Set HOME and try again."),
    }
}
fn act(ctx: &egui::Context, s: &mut AppState, event: Event) {
    let chat = &mut s.chat;
    // Done again since.
    let project = s.session.project();
    chat.undone.take_if(|was| Arc::ptr_eq(was, project));
    match event {
        Event::Connect(i) => connect(ctx, s, i),
        Event::SetUp(i) => {
            let agents = chat.agents.as_deref().unwrap_or_default();
            if let Some(x) = agents.get(i).and_then(|a| service::of(a.name)) {
                service::open(chat, &s.prefs, i, x, None);
            }
        }
        Event::Look => chat.agents = Some(look()),
        Event::Disconnect => {
            chat.disconnect();
            chat.save();
        }
        Event::New => {
            chat.clear();
            chat.session = None;
            chat.last = None;
            chat.failed = false;
            chat.save();
            // A new session comes with a new process: not every agent can hold two.
            if let Some(i) = chat.agent.filter(|_| chat.client.is_some()) {
                connect(ctx, s, i);
            }
        }
        Event::Settings => chat.show_settings = !chat.show_settings,
        Event::Send => {
            s.end_turn();
            s.pointer.away = false;
            s.chat.screen = screen(s).1;
            s.chat.send();
        }
        Event::Retry => {
            chat.failed = false;
            if chat.ready {
                if let Some((text, with)) = chat.last.clone() {
                    s.end_turn();
                    s.chat.prompt(&text, &with);
                }
            } else if let Some(i) = chat.agent {
                chat.resend = true;
                connect(ctx, s, i);
            }
        }
        Event::Undo => {
            let was = s.session.project().clone();
            if s.run("edit.undo", json!({})).is_some() {
                s.chat.undone = Some(was);
                s.chat
                    .note("The project is as it was before the last answer.");
                s.chat.save();
            }
        }
        Event::Attach(what) => attach(s, what),
        Event::Detach(i) => {
            if i < chat.attached.len() {
                chat.attached.remove(i);
            }
        }
        Event::Stop if chat.stopping => {
            chat.note("The agent was ended because it did not stop.");
            chat.disconnect();
            chat.save();
        }
        Event::Stop => {
            chat.stopping = true;
            if let Some(r) = chat.asking.take() {
                r.refuse(STOPPED);
            }
            if let Some(c) = &chat.running {
                c.cancel();
            }
            if let Some(c) = &mut chat.client {
                if let Err(e) = c.cancel() {
                    chat.note(e.to_string());
                }
                chat.permissions.clear();
            }
        }
    }
}
#[cfg(test)]
pub fn only_services(cli: &Path) -> Vec<cc_agent::AgentKind> {
    let path = Some(cli.to_owned());
    let all = service::agents();
    all.map(|a| cc_agent::AgentKind {
        path: path.clone(),
        ..a
    })
    .collect()
}
#[cfg(test)]
pub fn open_form(s: &mut AppState, at: usize) {
    s.chat.form = None;
    service::open(&mut s.chat, &s.prefs, at, &cc_llm::SERVICES[at], None);
}
#[cfg(test)]
impl Chat {
    pub fn is_ready(&self) -> bool {
        self.ready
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
        text: title.into(),
        changed: false,
        options: vec![
            option("allow_once", "Allow once"),
            option("allow_always", "Always allow"),
            option("reject_once", "Reject"),
        ],
    });
}
#[cfg(test)]
mod tests;
