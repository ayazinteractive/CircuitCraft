//! The assistant at work, seen by a user: a service that answers by a script, our agent between it and the window, and
//! the pointer that shows each change.
use super::drive::User;
use super::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

/// A Chat Completions service that answers with these in turn. Returns its address and what it is asked.
fn service(answers: Vec<Value>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    let models =
        json!({"data": [{"id": "small", "context_length": 100_000}, {"id": "large"}]}).to_string();
    let answers = answers.into_iter().map(|d| {
        let end = json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"total_tokens": 12_000}});
        format!("data: {}\n\ndata: {end}\n\ndata: [DONE]\n\n", json!({"choices": [{"delta": d}]}))
    });
    let all: Vec<String> = std::iter::once(models).chain(answers).collect();
    std::thread::spawn(move || {
        for text in all {
            let (mut c, _) = listener.accept().unwrap();
            let mut input = BufReader::new(c.try_clone().unwrap());
            let mut size = 0;
            loop {
                let mut line = String::new();
                input.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    size = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; size];
            input.read_exact(&mut body).unwrap();
            kept.lock()
                .unwrap()
                .push(serde_json::from_slice(&body).unwrap_or_default());
            write!(
                c,
                "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
    });
    (url, asked)
}
fn call(id: &str, params: Value) -> Value {
    let args = json!({"id": id, "params": params}).to_string();
    json!({"tool_calls": [{"index": 0, "id": "c", "type": "function", "function": {"name": "call_command", "arguments": args}}]})
}
#[test]
fn a_service_draws_and_the_pointer_shows_it() {
    // Built together with the program; a test of this crate alone may not find it.
    let cli = std::env::current_exe().unwrap();
    let cli = cli.parent().unwrap().parent().unwrap();
    let cli = cli.join(format!("circuitcraft-cli{}", std::env::consts::EXE_SUFFIX));
    if !cli.exists() {
        return;
    }
    let project = cc_model::samples::divider();
    let r1 = project.board.as_ref().unwrap().footprints.values();
    let r1 = r1.clone().find(|f| f.designator == "R1").unwrap().at;
    let to = json!({"x": r1.x.0 + 2_000_000, "y": r1.y.0 + 3_000_000});
    let r2 = &project.sheets[&project.root].symbols;
    let r2 = r2.values().find(|y| y.designator == "R2").unwrap().at;
    // Beside the sheet on the screen.
    let c9 = json!({"x": r2.x.0 + 20_320_000, "y": r2.y.0});
    let (url, asked) = service(vec![
        call(
            "schematic.place",
            json!({"part": "C", "designator": "C9", "at": c9}),
        ),
        call(
            "schematic.net",
            json!({"name": "out", "pins": ["C9.1", "R1.2"]}),
        ),
        call("board.move", json!({"id": "R1", "to": to})),
        json!({"content": "I added C9 and moved R1 on the board."}),
    ]);
    let mut u = User::new(project);
    u.app.command("app.assistant");
    u.app.s.chat.agents = Some(crate::chat::only_services(&cli));
    u.wait(0.2);
    u.shot("choose");
    u.click_text("Ollama");
    u.wait(0.1);
    let own = cc_llm::SERVICES
        .iter()
        .position(|s| s.url.is_empty())
        .unwrap();
    u.app.s.prefs.services.insert(
        "Another service".into(),
        cc_llm::Choice {
            url,
            ..Default::default()
        },
    );
    crate::chat::open_form(&mut u.app.s, 0);
    u.wait(0.2);
    u.shot("key");
    u.click_text("Cancel");
    crate::chat::open_form(&mut u.app.s, own);
    u.wait(0.2);
    u.shot("own");
    u.click_text("Connect");
    let wait = |u: &mut User, what: &str, done: &dyn Fn(&App) -> bool| {
        let began = std::time::Instant::now();
        while !done(&u.app) {
            u.frame(Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(4));
            assert!(
                began.elapsed().as_secs() < 20,
                "{what}: {:?}",
                u.app.s.chat.entries
            );
        }
    };
    wait(&mut u, "ready", &|a| a.s.chat.is_ready());
    u.wait(0.2);
    let field = u.see("Message");
    u.click(field);
    u.type_text("Add a capacitor to the output and move R1");
    u.shot("ask");
    u.press(egui::Key::Enter);
    let labels = ["Place part", "Connect pins to net", "Move footprint"];
    for (n, name) in labels.into_iter().enumerate() {
        wait(&mut u, name, &|a| a.s.pointer.presses_for(name));
        u.wait(0.1);
        u.shot(name);
        // It shows the change before it is made.
        let p = u.app.s.session.project();
        let there = p.sheets[&p.root]
            .symbols
            .values()
            .any(|y| y.designator == "C9");
        assert_eq!(there, n > 0);
    }
    assert_eq!(u.app.workspace, 1, "the view went along to the board");
    wait(&mut u, "end", &|a| !a.s.chat.working());
    u.wait(0.3);
    u.shot("done");
    let p = u.app.s.session.project();
    let moved = p
        .board
        .as_ref()
        .unwrap()
        .footprints
        .values()
        .any(|f| json!(f.at) == to);
    assert!(moved, "{:?}", u.app.s.chat.entries);
    let failed =
        |e: &cc_agent::Entry| matches!(e, cc_agent::Entry::Tool(c) if c.status != "completed");
    assert!(
        !u.app.s.chat.entries.iter().any(failed),
        "{:?}",
        u.app.s.chat.entries
    );
    u.see("I added C9 and moved R1 on the board.");
    // All of it is one undo step.
    assert_eq!(u.app.s.session.undo_depth(), 1);
    let asked = asked.lock().unwrap();
    assert!(
        asked[1].to_string().contains("the schematic editor"),
        "{}",
        asked[1]["messages"]
    );
    u.wait(6.0);
    u.shot("gone");
}
