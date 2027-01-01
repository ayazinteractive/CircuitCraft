//! The agent between the app and a model: ACP (version 1) on one side, a service on the other. It works with the tools
//! of CircuitCraft and nothing else, so everything it does passes the app's permission gate.
use crate::http::{self, Failure, STOPPED};
use crate::wire::{Answer, Call, Model, Outcome, Piece, Protocol, Turn};
use crate::{Choice, KEY_ENV, SERVICES, check};
use cc_mcp::{Host, bridge::Remote, bridge::TOKEN_ENV};
use cc_model::Cancel;
use serde_json::{Value, json};
use std::io::Write;
use std::sync::mpsc::channel;

const AUTH_REQUIRED: i64 = -32000;
/// Answers of the model to one message of the user.
const STEPS: usize = 200;
/// Bytes of a tool's answer that the model gets, and that the app shows.
const LONGEST: usize = 200_000;
const SHOWN: usize = 4000;

/// Runs until the app closes the input. The key comes in `KEY_ENV`.
pub fn serve(service: &str, choice: Choice) -> Result<(), String> {
    let Some(s) = SERVICES.iter().find(|s| s.name == service) else {
        let all = SERVICES.map(|s| s.name).join(", ");
        return Err(format!("Unknown service: {service}. Use one of {all}"));
    };
    let url = if choice.url.is_empty() {
        s.url
    } else {
        &choice.url
    };
    let key = std::env::var(KEY_ENV).unwrap_or_default();
    check(url, &key)?;
    let agent = Agent {
        protocol: s.protocol,
        url: url.trim_end_matches('/').to_owned(),
        key,
        wanted: choice.model,
        usual: s.model,
        models: Vec::new(),
        model: Model::default(),
        system: String::new(),
        tools: Vec::new(),
        turns: Vec::new(),
        host: None,
        out: std::io::stdout(),
    };
    let lines = std::iter::from_fn(|| {
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) => None,
            r => Some(r.map(|_| line)),
        }
    });
    agent.run(lines, connect)
}
/// The app's own MCP server is one process away. We are that server's program, so we take its way to the app.
fn connect(servers: &Value) -> Result<Remote, String> {
    let s = &servers[0];
    let env = s["env"].as_array().into_iter().flatten();
    let token = env
        .filter(|e| e["name"] == TOKEN_ENV)
        .find_map(|e| e["value"].as_str());
    match (s["args"][2].as_str(), token) {
        (Some(addr), Some(token)) => Remote::connect(addr, token),
        _ => Err("This agent works only inside CircuitCraft.".into()),
    }
}

struct Agent<H, W> {
    protocol: Protocol,
    url: String,
    key: String,
    /// The model the user chose, and the one to begin with.
    wanted: String,
    usual: &'static str,
    models: Vec<Model>,
    model: Model,
    system: String,
    tools: Vec<Value>,
    /// The conversation. It only grows: services check that nothing before an answer was changed.
    /// shortcut: a very long one ends with the service's own error, summarize it when that happens in practice.
    turns: Vec<Turn>,
    host: Option<H>,
    out: W,
}
/// At most `n` bytes of `s`.
fn cut(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_owned();
    }
    format!("{}… (cut)", &s[..s.floor_char_boundary(n)])
}
impl<H: Host, W: Write> Agent<H, W> {
    fn run(
        mut self,
        lines: impl Iterator<Item = std::io::Result<String>> + Send,
        open: impl Fn(&Value) -> Result<H, String>,
    ) -> Result<(), String> {
        let (tx, rx) = channel::<(Value, Cancel)>();
        std::thread::scope(|scope| {
            // A stop has to be heard while an answer is on its way.
            scope.spawn(move || {
                let mut stop = Cancel::default();
                for line in lines.map_while(Result::ok) {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if msg["method"] == "session/cancel" {
                        stop.cancel();
                        continue;
                    }
                    if msg["method"] == "session/prompt" {
                        stop = Cancel::default();
                    }
                    if tx.send((msg, stop.clone())).is_err() {
                        return;
                    }
                }
                stop.cancel();
            });
            for (msg, stop) in rx {
                let Some(id) = msg.get("id") else { continue };
                let reply = match self.answer(&msg, &stop, &open) {
                    Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
                    Err((code, why)) => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": why}})
                    }
                };
                // Nobody listens any more.
                if self.write(&reply).is_err() {
                    break;
                }
            }
        });
        Ok(())
    }
    fn write(&mut self, v: &Value) -> std::io::Result<()> {
        writeln!(self.out, "{v}")?;
        self.out.flush()
    }
    fn tell(&mut self, update: &Value) {
        let params = json!({"sessionId": "1", "update": update});
        let _ =
            self.write(&json!({"jsonrpc": "2.0", "method": "session/update", "params": params}));
    }
    fn answer(
        &mut self,
        msg: &Value,
        stop: &Cancel,
        open: &impl Fn(&Value) -> Result<H, String>,
    ) -> Result<Value, (i64, String)> {
        let params = &msg["params"];
        let failed = |f: Failure| match f {
            Failure::Key(why) => (AUTH_REQUIRED, why),
            Failure::Other(why) => (-32603, why),
        };
        match msg["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({"protocolVersion": 1, "agentCapabilities": {
                "promptCapabilities": {"image": true}, "sessionCapabilities": {"systemPrompt": {}}}})),
            "session/new" => {
                self.pick(stop).map_err(failed)?;
                let mut host = open(&params["mcpServers"]).map_err(|e| (-32603, e))?;
                let mut ask = |method: &str| {
                    let m = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {}});
                    let r = cc_mcp::handle(&mut host, &m.to_string()).unwrap_or_default();
                    serde_json::from_str::<Value>(&r).unwrap_or_default()["result"].take()
                };
                let guide = ask("initialize")["instructions"].take();
                let place = &params["systemPrompt"]["content"][0]["text"];
                let parts = [place, &guide].map(|p| p.as_str().unwrap_or_default());
                self.system = parts.join("\n\n");
                self.tools = match ask("tools/list")["tools"].take() {
                    Value::Array(a) => a,
                    _ => Vec::new(),
                };
                self.host = Some(host);
                self.turns.clear();
                Ok(json!({"sessionId": "1", "configOptions": self.options()}))
            }
            "session/set_config_option" => {
                let to = self.models.iter().find(|m| params["value"] == m.id);
                self.model = to
                    .ok_or((-32602, "There is no such model.".to_owned()))?
                    .clone();
                Ok(json!({"configOptions": self.options()}))
            }
            "session/prompt" => {
                let before = self.turns.len();
                self.turns.push(said(&params["prompt"]));
                let out = self.work(stop);
                // A message without any answer is asked again as a whole.
                if out.is_err() && self.turns.len() == before + 1 {
                    self.turns.truncate(before);
                }
                match out {
                    Ok(why) => Ok(json!({"stopReason": why})),
                    Err(_) if stop.is_cancelled() => Ok(json!({"stopReason": "cancelled"})),
                    Err(f) => Err(failed(f)),
                }
            }
            _ => Err((-32601, "Method not found".into())),
        }
    }
    /// Asks the service for its models and takes one. This also shows whether it accepts the key.
    fn pick(&mut self, stop: &Cancel) -> Result<(), Failure> {
        let mut all = Vec::new();
        let url = match self.protocol {
            Protocol::Anthropic => format!("{}/models?limit=1000", self.url),
            _ => format!("{}/models", self.url),
        };
        match http::get(&url, &self.protocol.headers(&self.key), stop) {
            Ok(v) => all = self.protocol.models(&v),
            // A service without a list still works if the user names a model.
            Err(Failure::Other(_)) if !self.wanted.is_empty() => {}
            Err(e) => return Err(e),
        }
        if !self.wanted.is_empty() && !all.iter().any(|m| m.id == self.wanted) {
            let (id, name) = (self.wanted.clone(), self.wanted.clone());
            all.insert(
                0,
                Model {
                    id,
                    name,
                    ..Default::default()
                },
            );
        }
        let named = |id: &str| all.iter().find(|m| m.id == id);
        let found = named(&self.wanted)
            .or_else(|| named(self.usual))
            .or(all.first());
        self.model = found.cloned().ok_or_else(|| {
            Failure::Other(
                "The service has no model that can work here. Install or enable one first.".into(),
            )
        })?;
        self.models = all;
        Ok(())
    }
    fn options(&self) -> Value {
        let all: Vec<Value> = self
            .models
            .iter()
            .map(|m| json!({"value": m.id, "name": m.name}))
            .collect();
        json!([{"id": "model", "name": "Model", "category": "model", "type": "select",
            "currentValue": self.model.id, "options": all}])
    }
    /// Lets the model answer and use tools until it is done.
    fn work(&mut self, stop: &Cancel) -> Result<&'static str, Failure> {
        for _ in 0..STEPS {
            let (raw, calls, why) = self.ask(stop)?;
            if !raw.is_empty() {
                self.turns.push(Turn::Model(raw));
            }
            if calls.is_empty() {
                return Ok(if why == "tool_use" { "end_turn" } else { why });
            }
            let results = calls.iter().map(|c| self.call(c, stop)).collect();
            // Every call gets its result, also after a stop: services insist on that.
            self.turns.push(Turn::Results(results));
            if stop.is_cancelled() {
                return Err(Failure::Other(STOPPED.into()));
            }
        }
        Ok("max_turn_requests")
    }
    fn ask(&mut self, stop: &Cancel) -> Result<(Vec<Value>, Vec<Call>, &'static str), Failure> {
        let p = self.protocol;
        let body = p.body(&self.model, &self.system, &self.tools, &self.turns);
        let url = format!("{}/{}", self.url, p.path());
        let mut answer = Answer::new(p);
        // Each answer is a message of its own.
        let id = format!("m{}", self.turns.len());
        http::stream(&url, &p.headers(&self.key), &body, stop, |e| {
            let (piece, last) = answer.take(e)?;
            let (kind, text) = match piece {
                Piece::Text(t) => ("agent_message_chunk", t),
                Piece::Thought(t) => ("agent_thought_chunk", t),
                Piece::Nothing => return Ok(last),
            };
            self.tell(&json!({"sessionUpdate": kind, "messageId": id, "content": {"type": "text", "text": text}}));
            Ok(last)
        })?;
        let calls = answer.calls()?;
        if answer.used > 0 && self.model.room > 0 {
            self.tell(&json!({"sessionUpdate": "usage_update", "used": answer.used, "size": self.model.room}));
        }
        Ok((answer.raw, calls, answer.stop))
    }
    fn call(&mut self, c: &Call, stop: &Cancel) -> Outcome {
        // Services number their calls anew in every answer.
        let id = format!("{}-{}", self.turns.len(), c.id);
        let title = format!("mcp__circuitcraft__{}", c.name);
        self.tell(
            &json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": title, "kind": "other",
            "status": "in_progress", "rawInput": c.args}),
        );
        let mut out = Outcome {
            id: c.id.clone(),
            text: String::new(),
            images: Vec::new(),
            failed: true,
        };
        match (&c.args, &mut self.host) {
            _ if stop.is_cancelled() => out.text = "The user stopped this turn.".into(),
            (Some(args), Some(host)) => {
                host.stop_with(stop.clone());
                let m = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": c.name, "arguments": args}});
                let r = cc_mcp::handle(host, &m.to_string()).unwrap_or_default();
                let r: Value = serde_json::from_str(&r).unwrap_or_default();
                out.failed = r["result"]["isError"] != false;
                for part in r["result"]["content"].as_array().into_iter().flatten() {
                    out.text += part["text"].as_str().unwrap_or_default();
                    out.images.extend(part["data"].as_str().map(str::to_owned));
                }
                if let Some(why) = r["error"]["message"].as_str() {
                    why.clone_into(&mut out.text);
                }
                out.text = cut(&out.text, LONGEST);
            }
            _ => {
                out.text =
                    "The arguments are not a JSON object. Nothing was run; send the call again."
                        .into()
            }
        }
        let status = if out.failed { "failed" } else { "completed" };
        let text = json!({"type": "text", "text": cut(&out.text, SHOWN)});
        self.tell(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status,
            "content": [{"type": "content", "content": text}]}),
        );
        out
    }
}
/// The user's message from its blocks.
fn said(blocks: &Value) -> Turn {
    let blocks = blocks.as_array().map(Vec::as_slice).unwrap_or_default();
    let text: Vec<&str> = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
    let images = blocks.iter().filter_map(|b| b["data"].as_str());
    Turn::User {
        text: text.join("\n\n"),
        images: images.map(str::to_owned).collect(),
    }
}

#[cfg(test)]
mod tests;
