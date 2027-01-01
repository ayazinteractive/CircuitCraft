use super::*;
use cc_mcp::Local;
use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

type Asked = Arc<Mutex<Vec<(String, Value)>>>;
/// A service that gives the answers in turn and keeps what it was asked. An empty answer never ends.
fn service(answers: Vec<(u16, String)>) -> (String, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    std::thread::spawn(move || {
        for (status, text) in answers {
            let (mut c, _) = listener.accept().unwrap();
            let mut input = BufReader::new(c.try_clone().unwrap());
            let (mut head, mut size) = (String::new(), 0);
            loop {
                let mut line = String::new();
                input.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    size = n.trim().parse().unwrap();
                }
                head += &line;
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; size];
            input.read_exact(&mut body).unwrap();
            let body = serde_json::from_slice(&body).unwrap_or_default();
            kept.lock().unwrap().push((head, body));
            if text.is_empty() {
                write!(c, "HTTP/1.1 200 OK\r\n\r\n").unwrap();
                std::thread::sleep(std::time::Duration::from_secs(20));
            }
            write!(
                c,
                "HTTP/1.1 {status} X\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
    });
    (url, asked)
}
fn events(all: &[Value]) -> String {
    all.iter()
        .map(|e| format!("event: x\ndata: {e}\n\n"))
        .collect()
}
fn list(ids: &[&str]) -> (u16, String) {
    let all: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
    (200, json!({"data": all}).to_string())
}
/// Runs the agent with these messages of the app and returns what it says.
fn talk(protocol: Protocol, url: &str, lines: impl Iterator<Item = Value> + Send) -> Vec<Value> {
    let out = Arc::new(Mutex::new(Vec::<u8>::new()));
    // The input stays open until every request has its answer: its end would stop the work.
    let heard = out.clone();
    let (mut lines, mut asked) = (lines, 0);
    let lines = std::iter::from_fn(move || {
        let next = lines.next();
        asked += usize::from(next.as_ref().is_some_and(|m| m.get("id").is_some()));
        for _ in 0..1000 {
            let done = String::from_utf8_lossy(&heard.lock().unwrap())
                .lines()
                .filter(|l| !l.contains("\"method\""))
                .count();
            if next.is_some() || done >= asked {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        next
    });
    struct Out(Arc<Mutex<Vec<u8>>>);
    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let agent = Agent {
        protocol,
        url: url.into(),
        key: "secret".into(),
        wanted: String::new(),
        usual: "b",
        models: Vec::new(),
        model: Model::default(),
        system: String::new(),
        tools: Vec::new(),
        turns: Vec::new(),
        host: None,
        out: Out(out.clone()),
    };
    let lines = lines.map(|v| Ok(v.to_string()));
    let local = |_: &Value| {
        Ok(Local {
            session: cc_engine::Session::new(cc_model::Project::default()),
            access: Default::default(),
        })
    };
    agent.run(lines, local).unwrap();
    let out = out.lock().unwrap();
    let text = std::str::from_utf8(&out).unwrap();
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}
fn start() -> Vec<Value> {
    vec![
        json!({"id": 0, "method": "initialize", "params": {}}),
        json!({"id": 1, "method": "session/new", "params": {"systemPrompt": {"content": [{"text": "PLACE"}]}}}),
    ]
}
fn prompt(id: u32, text: &str) -> Value {
    json!({"id": id, "method": "session/prompt", "params": {"prompt": [
        {"type": "text", "text": text}, {"type": "image", "data": "AAAA"}]}})
}
/// The same conversation with every kind of service: a look at the commands, then a word.
#[test]
fn every_kind_of_service_uses_a_tool_and_answers() {
    let args = ["{\"query\":", "\"route\"}"];
    let anthropic = [
        events(&[
            json!({"type": "message_start", "message": {"usage": {"input_tokens": 5}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "hm"}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "t1", "name": "find_commands", "input": {}}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": args[0]}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": args[1]}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 5}}),
            json!({"type": "message_stop"}),
        ]),
        events(&[
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Done"}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
            json!({"type": "message_stop"}),
        ]),
    ];
    let responses = [
        events(&[
            json!({"type": "response.output_item.done", "item": {"type": "reasoning", "encrypted_content": "sig"}}),
            json!({"type": "response.output_item.done", "item": {"type": "function_call", "call_id": "t1", "name": "find_commands", "arguments": args.concat()}}),
            json!({"type": "response.completed", "response": {"error": null, "usage": {"total_tokens": 10}}}),
        ]),
        events(&[
            json!({"type": "response.output_text.delta", "delta": "Done"}),
            json!({"type": "response.output_item.done", "item": {"type": "message", "content": []}}),
            json!({"type": "response.completed", "response": {"error": null}}),
        ]),
    ];
    let call = |v: Value| json!({"choices": [{"delta": {"tool_calls": [v]}}]});
    let chat = [
        events(&[
            json!({"choices": [{"delta": {"role": "assistant", "reasoning_content": "hm"}}]}),
            call(
                json!({"index": 0, "id": "t1", "type": "function", "extra_content": "sig", "function": {"name": "find_commands", "arguments": ""}}),
            ),
            call(json!({"index": 0, "function": {"arguments": args[0]}})),
            call(json!({"index": 0, "function": {"arguments": args[1]}})),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
        ]) + "data: [DONE]\n\n",
        events(&[
            json!({"choices": [{"delta": {"content": "Done"}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
        ]),
    ];
    for (protocol, [first, second]) in [
        (Protocol::Anthropic, anthropic),
        (Protocol::Responses, responses),
        (Protocol::Chat, chat),
    ] {
        let models = if protocol == Protocol::Responses {
            ["gpt-a", "gpt-5"]
        } else {
            ["a", "b"]
        };
        let (url, asked) = service(vec![list(&models), (200, first), (200, second)]);
        let said = talk(
            protocol,
            &url,
            start().into_iter().chain([prompt(2, "Route it")]),
        );
        let all = json!(said).to_string();
        let last = said.last().unwrap();
        assert_eq!(
            last["result"]["stopReason"], "end_turn",
            "{protocol:?} {all}"
        );
        assert!(all.contains("\"Done\""), "{protocol:?} {all}");
        let update = said.iter().map(|m| &m["params"]["update"]);
        let done = update.clone().find(|u| u["status"] == "completed");
        let done = done.unwrap_or_else(|| panic!("{protocol:?} {all}"));
        assert!(done.to_string().contains("route.auto"), "{done}");
        assert!(!all.contains("secret"));

        let asked = asked.lock().unwrap();
        assert!(asked.iter().all(|(head, _)| head.contains("secret")));
        let (a, b) = (asked[1].1.to_string(), asked[2].1.to_string());
        for part in [
            "PLACE",
            "Way of working",
            "describe_command",
            "AAAA",
            "Route it",
        ] {
            assert!(a.contains(part), "{protocol:?} {part}");
        }
        // The service gets its own words back, and the result under the name of the call.
        assert!(
            b.contains("sig") && b.matches("\"t1\"").count() == 2,
            "{protocol:?} {b}"
        );
        assert!(b.contains("route.auto"), "{protocol:?}");
        let key = if protocol == Protocol::Responses {
            "input"
        } else {
            "messages"
        };
        let (old, new) = (
            asked[1].1[key].as_array().unwrap(),
            asked[2].1[key].as_array().unwrap(),
        );
        assert!(
            new.starts_with(old),
            "{protocol:?}: the conversation only grows"
        );
    }
}
#[test]
fn a_refused_key_asks_for_another_one() {
    let why = json!({"error": {"message": "invalid x-api-key"}}).to_string();
    let (url, _) = service(vec![(401, why)]);
    let said = talk(Protocol::Anthropic, &url, start().into_iter());
    assert_eq!(said[1]["error"]["code"], AUTH_REQUIRED);
    let why = said[1]["error"]["message"].as_str().unwrap();
    assert!(why.contains("invalid x-api-key"), "{why}");
}
#[test]
fn a_busy_service_is_asked_again_and_a_broken_answer_runs_nothing() {
    let call = json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "x", "function": {"name": "check", "arguments": "{}"}}]}}]});
    let (url, asked) = service(vec![
        list(&["b"]),
        (503, String::from("no")),
        (200, events(&[call])),
    ]);
    let said = talk(
        Protocol::Chat,
        &url,
        start().into_iter().chain([prompt(2, "go")]),
    );
    let all = json!(said).to_string();
    assert_eq!(asked.lock().unwrap().len(), 3);
    assert!(
        all.contains("broke off") && !all.contains("tool_call"),
        "{all}"
    );
}
#[test]
fn a_stop_does_not_wait_for_the_service() {
    let (url, _) = service(vec![list(&["b"]), (200, String::new())]);
    let began = std::time::Instant::now();
    let stop = std::iter::once_with(|| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        json!({"method": "session/cancel"})
    });
    let said = talk(
        Protocol::Chat,
        &url,
        start().into_iter().chain([prompt(2, "go")]).chain(stop),
    );
    assert_eq!(said.last().unwrap()["result"]["stopReason"], "cancelled");
    assert!(began.elapsed().as_secs() < 10);
}
#[test]
fn a_hostile_stream_is_an_error_and_no_panic() {
    for (p, e) in [
        (
            Protocol::Anthropic,
            json!({"type": "content_block_start", "index": 99_999_999_999_u64, "content_block": 5}),
        ),
        (
            Protocol::Anthropic,
            json!({"type": "content_block_start", "index": 0, "content_block": "text"}),
        ),
        (
            Protocol::Anthropic,
            json!({"type": "content_block_delta", "index": 3, "delta": {"type": "text_delta", "text": "x"}}),
        ),
        (
            Protocol::Chat,
            json!({"choices": [{"delta": {"tool_calls": [{"index": 7, "function": 3}]}}]}),
        ),
        (
            Protocol::Chat,
            json!({"choices": [{"delta": {"tool_calls": [{"function": "x"}, 4, null]}}]}),
        ),
        (
            Protocol::Responses,
            json!({"type": "response.output_item.done", "item": "text"}),
        ),
        (
            Protocol::Responses,
            json!({"type": "response.failed", "response": {"error": {"message": "x"}}}),
        ),
    ] {
        let mut a = Answer::new(p);
        let _ = a.take(&e);
        let _ = a.take(&json!({"type": "message_stop"}));
        let _ = a.calls();
    }
}
