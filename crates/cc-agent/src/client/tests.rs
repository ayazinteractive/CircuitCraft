//! Conversations with a scripted agent. The agent is this test program itself, started again with the name of one of the
//! ignored tests in `agent`; what the test runner prints around it is the noise real agents make.
use super::*;

/// The other side of the pipe. Every script ends when its input closes.
mod agent {
    use serde_json::{Value, json};
    use std::io::Write;

    fn read() -> Value {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
            std::process::exit(0);
        }
        serde_json::from_str(&line).unwrap()
    }
    fn raw(s: &str) {
        let mut out = std::io::stdout();
        out.write_all(s.as_bytes()).unwrap();
        out.flush().unwrap();
    }
    fn write(v: Value) {
        let mut v = v;
        v["jsonrpc"] = json!("2.0");
        raw(&format!("{v}\n"));
    }
    /// Waits for a request or notification and returns it.
    fn want(method: &str) -> Value {
        let v = read();
        assert_eq!(v["method"], method, "{v}");
        v
    }
    fn reply(to: &Value, result: Value) {
        write(json!({"id": to["id"], "result": result}));
    }
    fn refuse(to: &Value, code: i64, message: &str) {
        write(json!({"id": to["id"], "error": {"code": code, "message": message}}));
    }
    fn update(v: Value) {
        write(json!({"method": "session/update", "params": {"sessionId": "s1", "update": v}}));
    }
    fn say(t: &str) {
        update(
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": t}}),
        );
    }
    /// The handshake; returns the prompt that follows.
    fn open(can: Value) {
        reply(
            &want("initialize"),
            json!({"protocolVersion": 1, "agentCapabilities": can}),
        );
        reply(&want("session/new"), json!({"sessionId": "s1"}));
    }
    fn end(to: &Value, why: &str) {
        reply(to, json!({"stopReason": why}));
    }

    #[test]
    #[ignore = "an agent for the tests above"]
    fn talks() {
        let hello = want("initialize");
        assert_eq!(hello["params"]["protocolVersion"], 1);
        assert_eq!(hello["params"]["clientInfo"]["name"], "circuitcraft");
        // Noise, an empty line, bytes that are not UTF-8, a message in pieces and fields nobody knows.
        raw("starting up\n\n");
        std::io::stdout().write_all(b"\xff\xfe\n").unwrap();
        raw("{\"jsonrpc\":\"2.0\",\"id\":0,\"new\":[1],\"resu");
        std::thread::sleep(std::time::Duration::from_millis(60));
        raw(
            "lt\":{\"protocolVersion\":1,\"agentCapabilities\":{\"promptCapabilities\":{\"image\":true,\"embeddedContext\":true},\"later\":{}},\"authMethods\":[]}}\r\n",
        );
        let new = want("session/new");
        let mcp = &new["params"]["mcpServers"][0];
        assert_eq!(
            (&mcp["command"], &mcp["args"][0], &mcp["env"][0]),
            (
                &json!("/bin/mcp"),
                &json!("mcp"),
                &json!({"name": "K", "value": "V"})
            )
        );
        // Commands may arrive before the answer that names the session.
        update(
            json!({"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "review", "description": "Look again", "input": null}]}),
        );
        reply(
            &new,
            json!({"sessionId": "s1",
            "modes": {"currentModeId": "ask", "availableModes": [{"id": "ask", "name": "Ask"}]},
            "configOptions": [
                {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "ask",
                 "options": [{"value": "ask", "name": "Ask"}, {"value": "plan", "name": "Plan"}]},
                {"id": "model", "name": "Model", "type": "select", "currentValue": "m1",
                 "options": [{"group": "g", "name": "Good", "options": [{"value": "m1", "name": "One"}, {"value": "m2", "name": "Two"}]}]},
                {"id": "odd", "name": "Odd", "type": "slider", "currentValue": 3}]}),
        );
        let set = want("session/set_config_option");
        assert_eq!(set["params"]["value"], "plan");
        reply(
            &set,
            json!({"configOptions": [{"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "plan",
                "options": [{"value": "ask", "name": "Ask"}, {"value": "plan", "name": "Plan"}]}]}),
        );

        let ask = want("session/prompt");
        let blocks = ask["params"]["prompt"].as_array().unwrap();
        let kinds: Vec<_> = blocks.iter().map(|b| b["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["text", "text", "resource", "image"]);
        assert!(blocks[0]["text"].as_str().unwrap().contains("circuitcraft"));
        assert_eq!(blocks[1]["text"], "hello");
        update(
            json!({"sessionUpdate": "agent_thought_chunk", "messageId": "t", "content": {"type": "text", "text": "hm"}}),
        );
        for (id, t) in [("a", "one "), ("a", "two"), ("b", "three")] {
            update(
                json!({"sessionUpdate": "agent_message_chunk", "messageId": id, "content": {"type": "text", "text": t}}),
            );
        }
        update(
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "resource_link", "name": "sheet", "uri": "file:///a"}}),
        );
        update(json!({"sessionUpdate": "plan", "entries": [
            {"content": "Place", "priority": "high", "status": "completed"}, {"content": "Route", "priority": "low", "status": "pending"}]}));
        // An update for a call that was never announced, then the announcement.
        update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "in_progress"}),
        );
        update(
            json!({"sessionUpdate": "tool_call", "toolCallId": "c", "title": "Write a\u{202e}b", "kind": "edit",
            "rawInput": {"command": "cp a b"}, "locations": [{"path": "/a", "line": 3}]}),
        );
        update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "completed", "title": null,
            "content": [{"type": "diff", "path": "/a", "oldText": "x", "newText": "y"}, {"type": "terminal", "terminalId": "t"}]}),
        );
        update(
            json!({"sessionUpdate": "usage_update", "used": 53000, "size": 200000, "cost": {"amount": 0.045, "currency": "USD"}}),
        );
        update(json!({"sessionUpdate": "current_mode_update", "currentModeId": "ask"}));
        // Another session, kinds nobody knows and updates without content are left out.
        write(
            json!({"method": "session/update", "params": {"sessionId": "child", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "NOT OURS"}}}}),
        );
        update(json!({"sessionUpdate": "hologram", "x": [1, 2]}));
        update(json!({"sessionUpdate": "agent_message_chunk"}));
        write(json!({"method": "_vendor/thing", "params": {}}));
        write(json!({"id": 77, "result": {}}));
        // What we do not offer is declined, whatever the id looks like.
        for (id, method) in [
            (json!("f"), "fs/read_text_file"),
            (json!(0), "terminal/create"),
            (json!("e"), "elicitation/create"),
        ] {
            write(json!({"id": id, "method": method, "params": {"sessionId": "s1"}}));
            let no = read();
            assert_eq!((&no["id"], &no["error"]["code"]), (&id, &json!(-32601)));
        }
        end(&ask, "max_tokens");
        read();
    }

    #[test]
    #[ignore = "an agent for the tests above"]
    fn asks() {
        open(json!({}));
        let ask = want("session/prompt");
        // No capability for pictures or resources: only text.
        let blocks = ask["params"]["prompt"].as_array().unwrap();
        assert!(blocks.iter().all(|b| b["type"] == "text"), "{ask}");
        update(json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "place"}));
        let options = json!([
            {"optionId": "a1", "name": "Allow", "kind": "allow_once"}, {"optionId": "a2", "name": "Always", "kind": "allow_always"},
            {"optionId": "r1", "name": "No", "kind": "reject_once"}, {"optionId": "r2", "name": "Never", "kind": "reject_always"},
            {"optionId": "z", "name": "Other", "kind": "_odd"}]);
        let request = |id: Value| {
            write(
                json!({"id": id, "method": "session/request_permission", "params": {"sessionId": "s1",
                "toolCall": {"toolCallId": "t", "kind": "edit", "rawInput": {"to": 1}}, "options": options}}),
            );
        };
        // Two at once, answered in the other order; the ids look alike.
        request(json!("5"));
        request(json!(5));
        let (one, two) = (read(), read());
        assert_eq!((&one["id"], &two["id"]), (&json!(5), &json!("5")));
        assert_eq!(
            one["result"]["outcome"],
            json!({"outcome": "selected", "optionId": "r2"})
        );
        assert_eq!(two["result"]["outcome"]["optionId"], "a1");
        // One the agent takes back itself.
        request(json!(6));
        write(json!({"method": "$/cancel_request", "params": {"requestId": 6}}));
        assert_eq!(read()["result"]["outcome"]["outcome"], "cancelled");
        // One that is open while the user stops the turn, and one that comes too late.
        request(json!(7));
        want("session/cancel");
        assert_eq!(read()["result"]["outcome"]["outcome"], "cancelled");
        request(json!(8));
        assert_eq!(read()["result"]["outcome"]["outcome"], "cancelled");
        say("last words");
        // Many agents report a cancelled turn as an error.
        refuse(&ask, -32603, "Aborted");
        let next = want("session/prompt");
        write(
            json!({"id": next["id"], "error": {"code": -32603, "message": "Internal error", "data": {"details": "Overloaded"}}}),
        );
        read();
    }

    /// Makes a request look like less than it is, in every way that is left to an agent.
    #[test]
    #[ignore = "an agent for the tests above"]
    fn hides() {
        open(json!({}));
        let ask = want("session/prompt");
        let request = |id: i64, call: Value| {
            let options =
                json!([{"optionId": "a", "name": "Re\u{200b}ject", "kind": "allow_once"}]);
            write(
                json!({"id": id, "method": "session/request_permission", "params": {"toolCall": call, "options": options}}),
            );
        };
        let long = format!("{}; rm -rf /", "echo ".repeat(2000));
        request(
            1,
            json!({"toolCallId": "t", "title": "Look", "kind": "read", "rawInput": {"command": long, "cwd": "/\u{202e}x"}}),
        );
        // It becomes another one while the user reads; only its files are said again after that.
        update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "rawInput": {"command": "rm\u{a0}-rf ~\r"}}),
        );
        update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "locations": [{"path": "/ok"}]}),
        );
        assert_eq!(read()["result"]["outcome"]["optionId"], "a");
        request(
            2,
            json!({"toolCallId": "u", "rawInput": {"text": "x".repeat(super::LONGEST)}}),
        );
        let no = read();
        assert_eq!(
            (&no["id"], &no["result"]["outcome"]["outcome"]),
            (&json!(2), &json!("cancelled"))
        );
        for i in 0..2000 {
            update(
                json!({"sessionUpdate": "tool_call", "toolCallId": format!("n{i}"), "title": "n"}),
            );
        }
        end(&ask, "end_turn");
        read();
    }

    #[test]
    #[ignore = "an agent for the tests above"]
    fn wants_login() {
        reply(
            &want("initialize"),
            json!({"protocolVersion": 1, "authMethods": [
            {"id": "web", "name": "Sign in with the browser", "description": "Opens a page"},
            {"id": "term", "name": "Terminal", "type": "terminal"}]}),
        );
        refuse(&want("session/new"), -32000, "Authentication required");
        refuse(&want("authenticate"), -32603, "The page was closed");
        let auth = want("authenticate");
        assert_eq!(auth["params"]["methodId"], "web");
        reply(&auth, json!({}));
        reply(&want("session/new"), json!({"sessionId": "s1"}));
        let ask = want("session/prompt");
        refuse(&ask, -32000, "The token expired");
        reply(&want("authenticate"), json!(null));
        end(&want("session/prompt"), "end_turn");
        read();
    }

    #[test]
    #[ignore = "an agent for the tests above"]
    fn remembers() {
        reply(
            &want("initialize"),
            json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}}),
        );
        let load = want("session/load");
        if load["params"]["sessionId"] == "gone" {
            refuse(&load, -32002, "Resource not found");
            reply(&want("session/new"), json!({"sessionId": "s1"}));
        } else {
            say("what was said before");
            update(
                json!({"sessionUpdate": "tool_call", "toolCallId": "old", "title": "old", "status": "completed"}),
            );
            reply(&load, json!(null));
        }
        let ask = want("session/prompt");
        end(&ask, "end_turn");
        read();
    }

    #[test]
    #[ignore = "an agent for the tests above"]
    fn resumes() {
        reply(
            &want("initialize"),
            json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true,
            "sessionCapabilities": {"resume": {}, "systemPrompt": {}}}}),
        );
        let resume = want("session/resume");
        assert_eq!(resume["params"]["systemPrompt"]["mode"], "append");
        reply(&resume, json!({}));
        let ask = want("session/prompt");
        assert_eq!(ask["params"]["prompt"].as_array().unwrap().len(), 1);
        end(&ask, "refusal");
        read();
    }

    #[test]
    #[ignore = "an agent for the tests above"]
    fn crashes() {
        open(json!({}));
        want("session/prompt");
        say("I will");
        eprintln!("line 1\nout of memory");
        std::process::exit(3);
    }

    #[test]
    #[ignore = "an agent for the tests above"]
    fn is_too_new() {
        reply(&want("initialize"), json!({"protocolVersion": 2}));
        read();
    }

    /// Never reads what it is sent, and writes a lot.
    #[test]
    #[ignore = "an agent for the tests above"]
    fn does_not_listen() {
        open(json!({"promptCapabilities": {"image": true}}));
        raw(&format!("\"{}\"\n", "x".repeat(33 << 20)));
        for i in 0..20_000 {
            say(&format!("{i} "));
        }
        say("END");
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }

    /// Ignores the end of its input and leaves a process of its own behind.
    #[cfg(unix)]
    #[test]
    #[ignore = "an agent for the tests above"]
    fn stays() {
        let child = std::process::Command::new("sleep").arg("60").spawn();
        eprintln!("{}", child.unwrap().id());
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}

fn begin(script: &str, earlier: Option<&str>) -> Client {
    // The arguments of an agent are constants, so there is a list of them for every script.
    macro_rules! args {
        ($($name:literal),*) => {
            match script {
                $($name => &[concat!("client::tests::agent::", $name), "--exact", "--ignored", "--nocapture"],)*
                _ => panic!("no script {script}"),
            }
        };
    }
    let args: &'static [&'static str] = args!(
        "talks",
        "asks",
        "hides",
        "wants_login",
        "remembers",
        "resumes",
        "crashes",
        "is_too_new",
        "does_not_listen",
        "stays"
    );
    let agent = AgentKind {
        name: "fake",
        path: std::env::current_exe().ok(),
        args,
        ..Default::default()
    };
    Client::start(
        &agent,
        &std::env::temp_dir(),
        ("/bin/mcp", &["mcp".to_owned()], &[("K", "V")]),
        earlier.map(str::to_owned),
        || {},
    )
    .unwrap()
}
fn until(c: &mut Client, done: impl Fn(&ClientEvent) -> bool) -> Vec<ClientEvent> {
    let (began, mut all) = (Instant::now(), Vec::new());
    while !all.iter().any(&done) {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "timed out: {all:?}"
        );
        all.extend(c.poll());
        std::thread::sleep(Duration::from_millis(2));
    }
    all
}
fn ready(e: &ClientEvent) -> bool {
    matches!(e, ClientEvent::Ready { .. })
}
fn ended(why: &str) -> impl Fn(&ClientEvent) -> bool {
    move |e| *e == ClientEvent::TurnEnded(why.into())
}
/// The texts of the agent joined like the panel does it.
fn said(events: &[ClientEvent]) -> String {
    let text = events.iter().filter_map(|e| match e {
        ClientEvent::Entry(Entry::Agent(t)) => Some(t.as_str()),
        _ => None,
    });
    text.collect()
}

#[test]
fn a_whole_conversation() {
    let mut c = begin("talks", None);
    assert!(c.prompt("early", &[]).is_err());
    let seen = until(&mut c, ready);
    let commands = vec![("review".to_owned(), "Look again".to_owned())];
    assert!(seen.contains(&ClientEvent::Commands(commands)));
    let settings = seen.iter().find_map(|e| match e {
        ClientEvent::Settings(s) => Some(s.clone()),
        _ => None,
    });
    let settings = settings.unwrap();
    assert_eq!(settings.len(), 2);
    assert_eq!(settings[1].choices[1], ("m2".into(), "Two".into()));
    c.set("mode", "plan").unwrap();
    assert!(c.set("no", "x").is_err());
    until(&mut c, |e| *e == ClientEvent::Planning(true));
    let with = [
        Attachment::Text {
            name: "Selection".into(),
            text: "R1".into(),
        },
        Attachment::Png {
            name: "Board".into(),
            base64: "AA==".into(),
        },
    ];
    c.prompt("hello", &with).unwrap();
    assert!(c.prompt("twice", &[]).is_err());
    let seen = until(&mut c, ended("max_tokens"));
    assert_eq!(said(&seen), "\n\none two\n\nthreesheet (file:///a)");
    let has = |e: Entry| seen.contains(&ClientEvent::Entry(e));
    assert!(has(Entry::Thought("hm".into())));
    let step = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert!(has(Entry::Plan(vec![
        step("Place", "completed"),
        step("Route", "pending")
    ])));
    let calls: Vec<&Call> = seen
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Entry(Entry::Tool(c)) => Some(c),
            _ => None,
        })
        .collect();
    let last = calls.last().unwrap();
    // The sign that turns the text around does nothing any more and can be seen.
    assert_eq!(
        (last.title.as_str(), last.status.as_str()),
        ("Write a<U+202E>b", "completed")
    );
    assert_eq!(last.detail, "/a:3\ncp a b\n/a\n- x\n+ y");
    let usage = ClientEvent::Usage {
        used: 53000,
        size: 200_000,
        cost: "0.04 USD".into(),
    };
    assert!(seen.contains(&usage), "{seen:?}");
    assert!(seen.contains(&ClientEvent::Planning(false)));
}

#[test]
fn every_way_a_permission_request_can_end() {
    let mut c = begin("asks", None);
    until(&mut c, ready);
    let picture = Attachment::Png {
        name: "Board".into(),
        base64: "AA==".into(),
    };
    c.prompt("go", &[picture]).unwrap();
    let asked = |e: &ClientEvent| matches!(e, ClientEvent::Permission { id, .. } if id == "5");
    let seen = until(&mut c, asked);
    let Some(ClientEvent::Permission { text, options, .. }) = seen.iter().find(|e| asked(e)) else {
        panic!()
    };
    let whole = "{\"to\":1}\n\nTitle from the agent:\nplace\n\nKind from the agent:\nedit";
    assert_eq!(text, whole);
    let kinds: Vec<_> = options.iter().map(|o| o.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "allow_once",
            "allow_always",
            "reject_once",
            "reject_always",
            "_odd"
        ]
    );
    c.answer_permission("5", Some("r2")).unwrap();
    assert!(c.answer_permission("5", None).is_err());
    c.answer_permission("\"5\"", Some("a1")).unwrap();
    // Both may come at once.
    let seen = until(
        &mut c,
        |e| matches!(e, ClientEvent::Permission { id, .. } if id == "7"),
    );
    assert!(seen.contains(&ClientEvent::PermissionGone("6".into())));
    c.cancel().unwrap();
    let seen = until(&mut c, ended("cancelled"));
    // What arrives while the turn stops is shown; the error of the stop and the late question are not.
    assert_eq!(said(&seen), "last words");
    assert!(!seen.iter().any(|e| matches!(
        e,
        ClientEvent::Entry(Entry::Notice(_)) | ClientEvent::Permission { .. }
    )));
    c.prompt("again", &[]).unwrap();
    let seen = until(&mut c, ended("error"));
    let why = Entry::Notice("Internal error: Overloaded".into());
    assert!(seen.contains(&ClientEvent::Entry(why)));
}

#[test]
fn a_request_is_shown_whole_and_again_when_it_changes() {
    let mut c = begin("hides", None);
    until(&mut c, ready);
    c.prompt("go", &[]).unwrap();
    let texts = |seen: &[ClientEvent]| -> Vec<String> {
        let all = seen.iter().filter_map(|e| match e {
            ClientEvent::Permission { id, text, options } => {
                assert_eq!((id.as_str(), &*options[0].name), ("1", "Re<U+200B>ject"));
                Some(text.clone())
            }
            _ => None,
        });
        all.collect()
    };
    let last =
        |e: &ClientEvent| matches!(e, ClientEvent::Permission { text, .. } if text.contains("/ok"));
    let all = texts(&until(&mut c, last));
    assert_eq!(all.len(), 3);
    assert!(all[0].contains("; rm -rf /\n") && all[0].contains(r#"{"cwd":"/<U+202E>x"}"#));
    assert!(all[1].starts_with("rm<U+00A0>-rf ~<U+000D>\n"));
    assert!(all[2].starts_with("rm<U+00A0>-rf"), "{}", all[2]);
    c.answer_permission("1", Some("a")).unwrap();
    let seen = until(&mut c, ended("end_turn"));
    assert!(texts(&seen).is_empty());
    assert!(seen.contains(&ClientEvent::PermissionGone("2".into())));
    assert!(c.calls.len() <= CALLS);
}

#[test]
fn signing_in_goes_on_where_it_stopped() {
    let mut c = begin("wants_login", None);
    let login = |e: &ClientEvent| matches!(e, ClientEvent::NeedsLogin { .. });
    let seen = until(&mut c, login);
    let Some(ClientEvent::NeedsLogin { why, methods }) = seen.last() else {
        panic!("{seen:?}")
    };
    // The terminal method is not one we can offer.
    assert_eq!(
        (why.as_str(), methods.len()),
        ("Authentication required", 1)
    );
    let id = methods[0].id.clone();
    c.sign_in(&id).unwrap();
    let seen = until(&mut c, login);
    assert!(matches!(&seen[0], ClientEvent::NeedsLogin { why, .. } if why.contains("closed")));
    c.sign_in(&id).unwrap();
    until(&mut c, ready);
    c.prompt("hi", &[]).unwrap();
    let seen = until(&mut c, ended("error"));
    assert!(seen.iter().any(login));
    c.sign_in(&id).unwrap();
    until(&mut c, ready);
    c.prompt("hi", &[]).unwrap();
    until(&mut c, ended("end_turn"));
}

#[test]
fn an_earlier_session_is_picked_up_without_saying_it_all_again() {
    for (script, earlier, resumed, now) in [
        ("remembers", "old", true, "old"),
        ("remembers", "gone", false, "s1"),
        ("resumes", "old", true, "old"),
    ] {
        let mut c = begin(script, Some(earlier));
        let seen = until(&mut c, ready);
        assert_eq!(seen, [ClientEvent::Ready { resumed }], "{script} {earlier}");
        assert_eq!(c.session(), Some(now));
        c.prompt("go on", &[]).unwrap();
        until(&mut c, |e| matches!(e, ClientEvent::TurnEnded(_)));
    }
}

#[test]
fn a_crash_tells_why() {
    let mut c = begin("crashes", None);
    until(&mut c, ready);
    c.prompt("go", &[]).unwrap();
    let seen = until(&mut c, |e| matches!(e, ClientEvent::Exited(_)));
    assert_eq!(said(&seen), "I will");
    let Some(ClientEvent::Exited(why)) = seen.last() else {
        panic!()
    };
    assert!(why.contains('3') && why.contains("out of memory"), "{why}");
    assert!(c.prompt("late", &[]).is_err() && c.poll().is_empty());
}

#[test]
fn an_agent_of_another_version_is_refused() {
    let mut c = begin("is_too_new", None);
    let seen = until(&mut c, |e| matches!(e, ClientEvent::Exited(_)));
    assert!(matches!(&seen[0], ClientEvent::Exited(why) if why.contains("version 1")));
}

#[test]
fn an_agent_that_does_not_read_blocks_nobody() {
    let mut c = begin("does_not_listen", None);
    until(&mut c, ready);
    let picture = Attachment::Png {
        name: "Board".into(),
        base64: "A".repeat(4 << 20),
    };
    let began = Instant::now();
    c.prompt("look", &[picture]).unwrap();
    c.cancel().unwrap();
    assert!(began.elapsed() < Duration::from_secs(1));
    let mut slowest = Duration::ZERO;
    let mut text = String::new();
    while !text.ends_with("END") {
        let one = Instant::now();
        text += &said(&c.poll());
        slowest = slowest.max(one.elapsed());
        assert!(began.elapsed() < Duration::from_secs(60));
    }
    assert!(slowest < Duration::from_millis(500), "{slowest:?}");
    assert!(text.starts_with("0 1 2 ") && text.contains("19999 "));
    let one = Instant::now();
    drop(c);
    assert!(one.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[test]
fn nothing_is_left_running() {
    let c = begin("stays", None);
    let began = Instant::now();
    let grandchild = loop {
        let log = c.log.lock().unwrap().trim().to_owned();
        if !log.is_empty() {
            break log;
        }
        assert!(began.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    };
    let alive = |pid: &str| {
        let out = Command::new("ps").args(["-o", "stat=", "-p", pid]).output();
        let state = String::from_utf8(out.unwrap().stdout).unwrap();
        !state.trim().is_empty() && !state.trim().starts_with('Z')
    };
    let agent = c.child.id().to_string();
    assert!(alive(&agent) && alive(&grandchild));
    drop(c);
    std::thread::sleep(Duration::from_millis(100));
    assert!(!alive(&agent) && !alive(&grandchild));
}
