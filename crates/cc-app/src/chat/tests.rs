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
    let tool = |id: &str, s: &str| {
        Entry::Tool(Call {
            id: id.into(),
            title: "erc".into(),
            status: s.into(),
            ..Default::default()
        })
    };
    for e in [
        Entry::User("go".into()),
        Entry::Agent("\n\na".into()),
        Entry::Agent("b".into()),
        tool("1", "pending"),
        tool("2", "pending"),
        Entry::Plan(vec![]),
        Entry::Plan(vec![("x".into(), "pending".into())]),
        Entry::Agent(" ".into()),
        tool("1", "completed"),
        Entry::Plan(vec![("x".into(), "completed".into())]),
        Entry::User("again".into()),
        tool("1", "pending"),
    ] {
        c.push(e);
    }
    c.rest();
    assert_eq!(
        c.entries,
        [
            Entry::User("go".into()),
            Entry::Agent("ab".into()),
            tool("1", "completed"),
            tool("2", "cancelled"),
            Entry::Plan(vec![("x".into(), "completed".into())]),
            Entry::User("again".into()),
            tool("1", "cancelled"),
        ]
    );
}
#[test]
fn tool_calls_have_names_a_user_knows() {
    let name = |title: &str, detail: &str| {
        super::title(&Call {
            title: title.into(),
            detail: detail.into(),
            ..Default::default()
        })
    };
    let place = label("schematic.place");
    assert_ne!(place, "schematic.place");
    let args = r#"{"id":"schematic.place","params":{}}"#;
    assert_eq!(name("mcp__circuitcraft__call_command", args), place);
    let deep = r#"{"server":"circuitcraft","arguments":{"id":"schematic.place"}}"#;
    assert_eq!(name("Tool: circuitcraft/call_command", deep), place);
    assert_eq!(
        name("mcp__circuitcraft__skill_reference", ""),
        "Skill reference"
    );
    assert_eq!(
        name("mcp__circuitcraft__batch", r#"{"commands":[1,2]}"#),
        "Run 2 commands"
    );
    assert_eq!(name("Read file", ""), "Read file");
    assert_eq!(name("circuitcraft", ""), "circuitcraft");
}

/// An agent for the tests: this program again, started with the name of the ignored test below. It speaks ACP on its
/// stdio and calls the app's tools over the bridge like `circuitcraft-cli mcp` does.
mod agent {
    use super::*;
    use cc_mcp::bridge::Remote;
    use serde_json::Value;
    use std::io::Write as _;

    fn read() -> Value {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
            std::process::exit(0);
        }
        serde_json::from_str(&line).unwrap()
    }
    fn write(v: Value) {
        let mut out = std::io::stdout();
        writeln!(out, "{v}").unwrap();
        out.flush().unwrap();
    }
    fn say(text: &str) {
        write(json!({"method": "session/update", "params": {"update":
            {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}}));
    }
    #[test]
    #[ignore = "an agent for the tests above"]
    fn works() {
        let mut tools: Option<Remote> = None;
        let mut before = String::new();
        loop {
            let ask = read();
            let params = &ask["params"];
            let result = match ask["method"].as_str().unwrap_or_default() {
                "initialize" => {
                    json!({"protocolVersion": 1, "agentCapabilities": {"sessionCapabilities": {"resume": {}}}})
                }
                "session/new" | "session/resume" => {
                    let mcp = &params["mcpServers"][0];
                    let text = |v: &Value| v.as_str().unwrap().to_owned();
                    let token = text(&mcp["env"][0]["value"]);
                    tools = Some(Remote::connect(&text(&mcp["args"][2]), &token).unwrap());
                    before = format!("{} ", ask["method"]);
                    json!({"sessionId": "s1"})
                }
                "session/prompt" => {
                    let said = params["prompt"].to_string();
                    let tools = tools.as_mut().unwrap();
                    let mut size = |w: i64| {
                        let (id, p) = outline(w);
                        tools.execute(id, &p).map(|_| ()).map_err(|e| e.code)
                    };
                    if said.contains("edit") {
                        let r = (size(61), size(62));
                        say(&format!("{before}{r:?}"));
                    }
                    if said.contains("undone") {
                        say("I know it is undone");
                    }
                    if said.contains("crash") {
                        eprintln!("no more memory");
                        std::process::exit(3);
                    }
                    if said.contains("freeze") {
                        loop {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                        }
                    }
                    json!({"stopReason": "end_turn"})
                }
                // The end of a turn that was stopped.
                _ => continue,
            };
            write(json!({"id": ask["id"], "result": result}));
        }
    }
}
/// The panel with an agent that can be started, driven without a window.
struct Desk {
    s: AppState,
    ctx: egui::Context,
    dir: PathBuf,
}
impl Desk {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cc-chat-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut desk = Desk {
            s: AppState::new(cc_engine::Session::new(cc_model::samples::divider())),
            ctx: egui::Context::default(),
            dir,
        };
        desk.s.path = Some(desk.dir.join("one"));
        desk.set_up();
        desk
    }
    fn set_up(&mut self) {
        self.s.chat.store = Some(self.dir.join("private"));
        self.s.chat.agents = Some(vec![cc_agent::AgentKind {
            name: "Fake",
            path: std::env::current_exe().ok(),
            args: &[
                "chat::tests::agent::works",
                "--exact",
                "--ignored",
                "--nocapture",
            ],
            ..Default::default()
        }]);
    }
    fn frame(&mut self) {
        self.s.poll_work();
        poll(&self.ctx, &mut self.s);
    }
    fn until(&mut self, done: impl Fn(&AppState) -> bool) {
        let began = std::time::Instant::now();
        while !done(&self.s) {
            self.frame();
            assert!(
                began.elapsed().as_secs() < 20,
                "timed out: {:?}",
                self.s.chat.entries
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    fn connect(&mut self) {
        let dir = self.s.path.clone().unwrap();
        self.s
            .chat
            .connect_with(0, &dir, Path::new("/no/cli"), &self.ctx);
        self.until(|s| s.chat.ready);
    }
    fn say(&mut self, text: &str) {
        self.s.chat.draft = text.into();
        act(&self.ctx, &mut self.s, Event::Send);
    }
    fn said(&self) -> String {
        let text = self.s.chat.entries.iter().filter_map(|e| match e {
            Entry::Agent(t) | Entry::Notice(t) => Some(t.as_str()),
            _ => None,
        });
        text.collect::<Vec<_>>().join("\n")
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
#[test]
fn a_conversation_edits_undoes_and_is_picked_up_again() {
    let mut d = Desk::new("whole");
    d.frame();
    let start = d.s.session.project().clone();
    d.connect();
    d.say("please edit");
    assert!(d.s.chat.busy && d.s.chat.draft.is_empty());
    d.until(|s| !s.chat.busy && s.chat.undo.is_some());
    assert!(d.said().contains("(Ok(()), Ok(()))"), "{}", d.said());
    assert_eq!(d.s.session.undo_depth(), 1);
    act(&d.ctx, &mut d.s, Event::Undo);
    assert_eq!(*d.s.session.project(), start);
    assert_ne!(d.s.chat.undo, Some(d.s.session.revision()));
    d.say("go on");
    d.until(|s| !s.chat.busy);
    assert!(d.said().contains("I know it is undone"));

    // Beside the preferences and only for this user, not in the project.
    let dir = d.dir.join("private");
    let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(std::fs::read_dir(d.dir.join("one")).unwrap().count(), 0);

    // The next day.
    let said = d.s.chat.entries.clone();
    let project = (**d.s.session.project()).clone();
    d.s = AppState::new(cc_engine::Session::new(project));
    d.s.path = Some(d.dir.join("one"));
    d.set_up();
    d.frame();
    assert_eq!(d.s.chat.entries, said);
    d.connect();
    assert_eq!(
        d.s.chat.entries, said,
        "nothing is said about a session that goes on"
    );
    d.say("edit");
    d.until(|s| !s.chat.busy);
    assert!(d.said().contains("session/resume"), "{}", d.said());
    // A new conversation forgets it, on disk as well.
    act(&d.ctx, &mut d.s, Event::Disconnect);
    act(&d.ctx, &mut d.s, Event::New);
    assert!(d.s.chat.entries.is_empty() && !file.path().exists());
}
#[test]
fn a_crash_keeps_the_edits_and_can_be_tried_again() {
    let mut d = Desk::new("crash");
    d.connect();
    d.say("edit, then crash");
    d.until(|s| s.chat.client.is_none());
    d.frame();
    let said = d.said();
    assert!(
        said.contains("Fake stopped") && said.contains("no more memory"),
        "{said}"
    );
    assert!(d.s.chat.failed && !d.s.chat.busy && d.s.work.is_none());
    assert_eq!(d.s.session.undo_depth(), 1);
    assert_eq!(d.s.chat.undo, Some(d.s.session.revision()));
    d.s.chat.last = Some(("edit".into(), Vec::new()));
    // As Retry does, with the program that is there in a test.
    d.s.chat.resend = true;
    d.connect();
    assert!(d.s.chat.busy);
    d.until(|s| !s.chat.busy);
    let users = d.s.chat.entries.iter();
    assert_eq!(users.filter(|e| matches!(e, Entry::User(_))).count(), 1);
}
#[test]
fn stop_refuses_what_waits_and_ends_an_agent_that_does_not_listen() {
    let mut d = Desk::new("stop");
    d.s.prefs.permission = 0;
    d.connect();
    d.say("edit, then freeze");
    d.until(|s| s.chat.asking.is_some());
    // Another client of the same agent has a call in the queue.
    let server = d.s.chat.server.as_ref().unwrap();
    let (addr, token) = (server.addr().to_string(), server.token().to_owned());
    let other = std::thread::spawn(move || {
        let mut r = cc_mcp::bridge::Remote::connect(&addr, &token).unwrap();
        let (id, p) = outline(70);
        r.execute(id, &p)
    });
    act(&d.ctx, &mut d.s, Event::Stop);
    while !other.is_finished() {
        d.frame();
    }
    assert_eq!(other.join().unwrap().unwrap_err().code, "refused");
    d.until(|s| {
        let refused = |e: &Entry| matches!(e, Entry::Agent(t) if t.contains(r#"Err("refused"), Err("refused")"#));
        s.chat.entries.iter().any(refused)
    });
    assert!(d.s.chat.busy && d.s.session.undo_depth() == 0);
    act(&d.ctx, &mut d.s, Event::Stop);
    assert!(!d.s.chat.busy && d.s.chat.client.is_none());
}
#[test]
fn an_agent_never_touches_the_project_opened_after_its_own() {
    let mut d = Desk::new("switch");
    d.s.prefs.permission = 0;
    d.connect();
    d.say("edit");
    d.until(|s| s.chat.asking.is_some());
    let other = cc_model::Project {
        root: SheetId::new(),
        ..Default::default()
    };
    d.s.session = cc_engine::Session::new(other.clone());
    d.s.path = Some(d.dir.join("two"));
    d.frame();
    assert!(d.s.chat.client.is_none() && d.s.chat.asking.is_none() && !d.s.chat.busy);
    assert!(d.s.chat.entries.is_empty(), "{:?}", d.s.chat.entries);
    for _ in 0..50 {
        d.frame();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(**d.s.session.project(), other);
    // Back in the first one its conversation is there again.
    d.s.session = cc_engine::Session::new(cc_model::samples::divider());
    d.s.path = Some(d.dir.join("one"));
    d.frame();
    assert!(matches!(&d.s.chat.entries[0], Entry::User(t) if t == "edit"));
    assert!(d.said().contains("disconnected"));
    // Saving under another name is no other project.
    d.connect();
    d.s.path = Some(d.dir.join("copy"));
    d.frame();
    assert!(d.s.chat.client.is_some() && !d.s.chat.entries.is_empty());
}
#[test]
fn an_agent_can_open_another_project_itself() {
    let mut d = Desk::new("moves");
    d.frame();
    d.s.prefs.permission = 2;
    d.s.chat.entries.push(Entry::User("make a new one".into()));
    let before = d.s.session.project().root;
    agent(&mut d.s, &[("project.new", json!({})), outline(61)]);
    assert_ne!(d.s.session.project().root, before);
    assert!(d.s.chat.server.is_some() && d.s.chat.entries.len() == 1);
}
#[test]
fn a_finding_waits_in_the_message_until_the_user_sends_it() {
    let mut d = Desk::new("finding");
    assert!(installed(&mut d.s));
    ask_about(&d.ctx, &mut d.s, "R1 pin 2 is not connected");
    assert!(d.s.chat.open && !d.s.chat.draft.is_empty() && d.s.chat.entries.is_empty());
    let id = *d.s.session.project().sheets[&d.s.session.project().root]
        .symbols
        .keys()
        .next()
        .unwrap();
    d.s.schematic.selected = vec![cc_model::Item::Symbol(d.s.session.project().root, id)];
    for i in 0..ATTACH.len() {
        act(&d.ctx, &mut d.s, Event::Attach(i));
    }
    assert_eq!(d.s.notice, None);
    let all = &d.s.chat.attached;
    assert_eq!(all.len(), 5);
    assert!(matches!(&all[1], Attachment::Text { text, .. } if text.contains("designator")));
    assert!(
        matches!(&all[2], Attachment::Text { text, .. } if text.contains("DRC") || text.contains("rules"))
    );
    assert!(matches!(&all[4], Attachment::Png { base64, .. } if base64.starts_with("iVBOR")));
    act(&d.ctx, &mut d.s, Event::Detach(0));
    d.connect();
    act(&d.ctx, &mut d.s, Event::Send);
    let shown = matches!(&d.s.chat.entries[0], Entry::User(t) if t.contains("Attached: Selection"));
    assert!(shown && d.s.chat.attached.is_empty());
}
/// `CC_CHAT=<folder>` writes every state of the panel as a picture, dark and light.
#[test]
fn every_state_of_the_panel_fits() {
    use crate::pcb::tests::pictures::{load, paint};
    use eframe::icon_data::IconDataExt as _;
    let kinds = |installed: bool| {
        let mut all = cc_agent::discover();
        for (i, a) in all.iter_mut().enumerate() {
            a.path = (installed && i < 2).then(|| "/x".into());
        }
        all
    };
    let call = |title: &str, status: &str, detail: &str| {
        Entry::Tool(Call {
            id: title.into(),
            title: title.into(),
            status: status.into(),
            detail: detail.into(),
            ..Default::default()
        })
    };
    let step = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let talk = || {
        vec![
            Entry::User("Add a decoupling capacitor to U1 and route the board.\n\nAttached: Selection, Picture of the board".into()),
            Entry::Thought("The supply pin is on the left side.".into()),
            Entry::Plan(vec![step("Place C3 next to the supply pin of the regulator and connect it to ground", "completed"), step("Route the board", "in_progress"), step("Check", "pending")]),
            Entry::Agent("I will place **C3** next to the supply pin.\n\n- 100 nF, 0402\n- net `VCC`".into()),
            call("mcp__circuitcraft__call_command", "completed", r#"{"id":"schematic.place","params":{"part":"C"}}"#),
            call("mcp__circuitcraft__autoroute", "in_progress", ""),
        ]
    };
    for light in [false, true] {
        for state in [
            "none",
            "installed",
            "talk",
            "after",
            "login",
            "permission",
            "refused",
        ] {
            let mut s = AppState::new(cc_engine::Session::new(cc_model::samples::divider()));
            let c = &mut s.chat;
            c.agents = Some(kinds(state != "none"));
            if !["none", "installed"].contains(&state) {
                // A process that says nothing; the state is set by hand.
                let quiet = cc_agent::AgentKind {
                    name: "Claude",
                    path: std::env::current_exe().ok(),
                    args: &["--list", "--quiet"],
                    ..Default::default()
                };
                let mcp: (&str, &[String], &[(&str, &str)]) = ("/x", &[], &[]);
                let dir = std::env::temp_dir();
                c.client = Some(Client::start(&quiet, &dir, mcp, None, || {}).unwrap());
                (c.agent, c.ready) = (Some(0), true);
                c.entries = talk();
            }
            match state {
                "talk" => {
                    c.busy = true;
                    c.commands = vec![step("review", "Look again"), step("reset", "Start over")];
                    c.draft = "/re".into();
                }
                "after" => {
                    c.rest();
                    c.entries.push(Entry::Notice(
                        "Claude stopped: exit status: 1\nThe service is overloaded".into(),
                    ));
                    c.failed = true;
                    c.undo = Some(s.session.revision());
                    c.usage = "26% of its memory used · 0.31 USD".into();
                    let text = |n: &str| Attachment::Text {
                        name: n.into(),
                        text: String::new(),
                    };
                    c.attached = ATTACH.map(text).into();
                    c.draft = "Why is this net open?".into();
                }
                "login" => {
                    c.entries.clear();
                    let web = SignIn {
                        id: "w".into(),
                        name: "Sign in with the browser".into(),
                        description: "Opens a page of the provider".into(),
                    };
                    c.login = Some(("Authentication required".into(), vec![web]));
                }
                "permission" => {
                    wants(c, "Write to board.kicad_pcb");
                    c.permissions[0].call.detail = "/project/board.kicad_pcb\ncp a b".into();
                }
                "refused" => {
                    c.planning = true;
                    c.rest();
                    c.note("Refused: Autoroute. The agent is in plan mode, which changes nothing. Change its mode to go on.");
                }
                _ => {}
            }
            let ctx = egui::Context::default();
            cc_look::fonts::install(&ctx);
            let tokens = if light {
                cc_look::Tokens::light()
            } else {
                cc_look::Tokens::dark()
            };
            tokens.apply(&ctx);
            let size = egui::vec2(340.0, 640.0);
            let mut textures = crate::pcb::tests::pictures::Textures::new();
            let mut last = Vec::new();
            for i in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(f64::from(i)),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let fill = tokens.panel;
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE.fill(fill))
                        .show(ui, |ui| show(ui, &mut s));
                });
                load(&mut textures, &out.textures_delta);
                out.textures_delta.clear();
                last = out.shapes;
            }
            for c in &last {
                let area = c.shape.visual_bounding_rect();
                let seen = c
                    .clip_rect
                    .intersect(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
                let shown = area.is_finite()
                    && seen.intersects(area)
                    && matches!(c.shape, egui::Shape::Text(_));
                assert!(
                    !shown || (area.left() >= 0.0 && area.right() <= size.x + 0.5),
                    "{state}: {:?}",
                    c.shape
                );
            }
            if let Some(dir) = std::env::var_os("CC_CHAT") {
                let k = 2.0;
                let prims = ctx.tessellate(last, k);
                let (w, h) = ((size.x * k) as usize, (size.y * k) as usize);
                let rgba = paint(&prims, &textures, w, h, k);
                let icon = egui::IconData {
                    rgba,
                    width: w as u32,
                    height: h as u32,
                };
                let file = format!("{state}-{}.png", if light { "light" } else { "dark" });
                std::fs::write(PathBuf::from(dir).join(file), icon.to_png_bytes().unwrap())
                    .unwrap();
            }
        }
    }
}
