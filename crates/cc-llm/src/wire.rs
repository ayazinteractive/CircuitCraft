//! The three ways services want to be spoken to. Each keeps an answer exactly as it came, because services want their
//! own words back: signatures, encrypted reasoning and fields we do not know.
use crate::http::{Failure, Headers};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// Messages of Anthropic.
    Anthropic,
    /// Responses of OpenAI.
    Responses,
    /// Chat Completions, which most other services and local models understand.
    Chat,
}
use Protocol::{Anthropic, Chat, Responses};

pub enum Turn {
    User {
        text: String,
        images: Vec<String>,
    },
    /// The model's answer in the form of the service.
    Model(Vec<Value>),
    Results(Vec<Outcome>),
}
pub struct Outcome {
    pub id: String,
    pub text: String,
    pub images: Vec<String>,
    pub failed: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// `None` if what the model wrote is no JSON object.
    pub args: Option<Value>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// Tokens of a conversation and of an answer; 0 if the service does not say.
    pub room: u64,
    pub answer: u64,
    /// Takes the setting for thinking.
    pub thinks: bool,
}
/// Something to show while the answer arrives.
#[derive(Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Thought(String),
    Nothing,
}

fn png(data: &str) -> String {
    format!("data:image/png;base64,{data}")
}
impl Protocol {
    pub fn headers(self, key: &str) -> Headers {
        match self {
            Anthropic => vec![
                ("x-api-key", key.to_owned()),
                ("anthropic-version", "2026-10-21".to_owned()),
            ],
            _ if key.is_empty() => Vec::new(),
            _ => vec![("authorization", format!("Bearer {key}"))],
        }
    }
    pub fn path(self) -> &'static str {
        match self {
            Anthropic => "messages",
            Responses => "responses",
            Chat => "chat/completions",
        }
    }
    /// The models on the service's list that can hold a conversation.
    pub fn models(self, v: &Value) -> Vec<Model> {
        let all = v["data"].as_array().into_iter().flatten();
        let mut all: Vec<(i64, Model)> = all
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                let id = id.strip_prefix("models/").unwrap_or(id);
                let name = m["display_name"].as_str().or(m["name"].as_str());
                let number = |keys: &[&str]| keys.iter().find_map(|k| m[k].as_u64()).unwrap_or(0);
                let model = Model {
                    id: id.to_owned(),
                    name: name.unwrap_or(id).to_owned(),
                    room: number(&["max_input_tokens", "context_length", "context_window"]),
                    answer: number(&["max_tokens"]),
                    thinks: m["capabilities"]["thinking"]["types"]["adaptive"]["supported"] == true,
                };
                Some((m["created"].as_i64().unwrap_or(0), model))
            })
            .filter(|(_, m)| match self {
                Anthropic => true,
                Responses => talks(&m.id),
                Chat => !OTHER.iter().any(|w| m.id.contains(w)),
            })
            .collect();
        if self == Responses {
            all.sort_by_key(|x| std::cmp::Reverse(x.0));
        }
        all.into_iter().map(|x| x.1).collect()
    }
    /// `tools` are those of an MCP server.
    pub fn body(self, model: &Model, system: &str, tools: &[Value], turns: &[Turn]) -> Value {
        let messages: Vec<Value> = turns.iter().flat_map(|t| self.turn(t)).collect();
        let tools: Vec<Value> = tools.iter().map(|t| self.tool(t)).collect();
        match self {
            Anthropic => {
                let answer = if model.answer == 0 {
                    8192
                } else {
                    model.answer
                };
                let mut body = json!({"model": model.id, "max_tokens": answer.min(64_000), "stream": true,
                    "system": system, "tools": tools, "messages": messages, "cache_control": {"type": "ephemeral"}});
                if model.thinks {
                    body["thinking"] = json!({"type": "adaptive", "display": "summarized"});
                }
                body
            }
            Responses => {
                let mut body = json!({"model": model.id, "stream": true, "store": false,
                    "instructions": system, "tools": tools, "input": messages});
                // The older ones do not reason and refuse to talk about it.
                if !["gpt-4", "gpt-3"]
                    .iter()
                    .any(|old| model.id.starts_with(old))
                {
                    body["include"] = json!(["reasoning.encrypted_content"]);
                }
                body
            }
            Chat => {
                let mut all = vec![json!({"role": "system", "content": system})];
                all.extend(messages);
                json!({"model": model.id, "stream": true, "tools": tools, "messages": all})
            }
        }
    }
    fn tool(self, t: &Value) -> Value {
        let (name, about, input) = (&t["name"], &t["description"], &t["inputSchema"]);
        match self {
            Anthropic => {
                json!({"name": name, "description": about, "input_schema": input, "eager_input_streaming": true})
            }
            Responses => {
                json!({"type": "function", "name": name, "description": about, "parameters": input, "strict": false})
            }
            Chat => {
                json!({"type": "function", "function": {"name": name, "description": about, "parameters": input}})
            }
        }
    }
    fn turn(self, t: &Turn) -> Vec<Value> {
        let picture = |data: &String| match self {
            Anthropic => {
                json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}})
            }
            Responses => json!({"type": "input_image", "image_url": png(data)}),
            Chat => json!({"type": "image_url", "image_url": {"url": png(data)}}),
        };
        let words = |text: &str| {
            let kind = if self == Responses {
                "input_text"
            } else {
                "text"
            };
            json!({"type": kind, "text": text})
        };
        match t {
            Turn::User { text, images } => {
                let mut content: Vec<Value> = images.iter().map(picture).collect();
                // Small local servers know only plain text.
                let content = if content.is_empty() {
                    json!(text)
                } else {
                    content.push(words(text));
                    json!(content)
                };
                vec![json!({"role": "user", "content": content})]
            }
            Turn::Model(raw) if self == Anthropic => {
                vec![json!({"role": "assistant", "content": raw})]
            }
            Turn::Model(raw) => raw.clone(),
            Turn::Results(all) => match self {
                Anthropic => {
                    let all = all.iter().map(|r| {
                        let mut content = vec![words(&r.text)];
                        content.extend(r.images.iter().map(picture));
                        json!({"type": "tool_result", "tool_use_id": r.id, "content": content, "is_error": r.failed})
                    });
                    vec![json!({"role": "user", "content": all.collect::<Vec<_>>()})]
                }
                Responses => {
                    let all = all.iter().map(|r| {
                        let mut out = vec![words(&r.text)];
                        out.extend(r.images.iter().map(picture));
                        json!({"type": "function_call_output", "call_id": r.id, "output": out})
                    });
                    all.collect()
                }
                Chat => {
                    let said = all
                        .iter()
                        .map(|r| json!({"role": "tool", "tool_call_id": r.id, "content": r.text}));
                    let mut out: Vec<Value> = said.collect();
                    // A tool answers in words only, so its pictures follow.
                    let mut seen: Vec<Value> =
                        all.iter().flat_map(|r| &r.images).map(picture).collect();
                    if !seen.is_empty() {
                        seen.push(words("The picture from the tool."));
                        out.push(json!({"role": "user", "content": seen}));
                    }
                    out
                }
            },
        }
    }
}
/// Words in the names of models that do something else.
const OTHER: [&str; 18] = [
    "audio",
    "realtime",
    "image",
    "tts",
    "transcribe",
    "-search",
    "-instruct-",
    "-live",
    "gpt-3",
    "embed",
    "whisper",
    "moderation",
    "-ocr",
    "veo-",
    "imagen",
    "rerank",
    "-guard",
    "robotics",
];
/// Can this model of OpenAI hold a conversation with tools?
fn talks(id: &str) -> bool {
    let reasons = id
        .strip_prefix('o')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    (id.starts_with("gpt-") || reasons) && !OTHER.iter().any(|w| id.contains(w))
}

/// Puts an answer together from the events of its stream.
pub struct Answer {
    protocol: Protocol,
    /// Blocks, items or the one message, as the service wants them back.
    pub raw: Vec<Value>,
    /// The input of each tool call while it arrives, by its place in `raw`.
    input: Vec<String>,
    /// Why the model stopped, in the words of ACP.
    pub stop: &'static str,
    /// The stream came to its end.
    whole: bool,
    /// Tokens of the whole conversation so far.
    pub used: u64,
}
fn add(v: &mut Value, more: &Value) {
    if let Some(more) = more.as_str() {
        let old = v.as_str().unwrap_or_default();
        *v = json!(format!("{old}{more}"));
    }
}
fn said(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
impl Answer {
    pub fn new(protocol: Protocol) -> Self {
        Answer {
            protocol,
            raw: Vec::new(),
            input: Vec::new(),
            stop: "end_turn",
            whole: false,
            used: 0,
        }
    }
    /// The place of a block. A service may not make us reserve room for a million of them.
    fn at(&mut self, i: &Value) -> Result<usize, Failure> {
        let i = usize::try_from(i.as_u64().unwrap_or(0)).unwrap_or(usize::MAX);
        if i > 1000 {
            return Err(Failure::Other(
                "The service sent an answer with too many parts.".into(),
            ));
        }
        if self.raw.len() <= i {
            self.raw.resize(i + 1, Value::Null);
        }
        if self.input.len() <= i {
            self.input.resize(i + 1, String::new());
        }
        Ok(i)
    }
    /// What to show of an event, and whether it was the last one.
    pub fn take(&mut self, e: &Value) -> Result<(Piece, bool), Failure> {
        let error = match &e["error"] {
            Value::Null => &e["response"]["error"],
            other => other,
        };
        if !error.is_null() || e["type"] == "error" {
            let why = [&error["message"], &e["message"], error];
            let why = why
                .iter()
                .find_map(|v| v.as_str())
                .unwrap_or("unknown error");
            return Err(Failure::Other(format!("The service stopped: {why}")));
        }
        let piece = match self.protocol {
            Anthropic => self.anthropic(e)?,
            Responses => self.responses(e),
            Chat => self.chat(e)?,
        };
        // After the last words of a chat comes the count of tokens, so that stream is read to its end.
        Ok((piece, self.whole && self.protocol != Chat))
    }
    fn anthropic(&mut self, e: &Value) -> Result<Piece, Failure> {
        let usage = |u: &Value| -> u64 {
            let keys = [
                "input_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ];
            keys.iter().filter_map(|k| u[k].as_u64()).sum()
        };
        match e["type"].as_str().unwrap_or_default() {
            "message_start" => self.used = usage(&e["message"]["usage"]),
            "content_block_start" => {
                let i = self.at(&e["index"])?;
                let block = &e["content_block"];
                self.raw[i] = if block.is_object() {
                    block.clone()
                } else {
                    json!({})
                };
            }
            "content_block_delta" => {
                let i = self.at(&e["index"])?;
                let (d, block) = (&e["delta"], &mut self.raw[i]);
                match d["type"].as_str().unwrap_or_default() {
                    "text_delta" => {
                        add(&mut block["text"], &d["text"]);
                        return Ok(Piece::Text(said(&d["text"])));
                    }
                    "thinking_delta" => {
                        add(&mut block["thinking"], &d["thinking"]);
                        return Ok(Piece::Thought(said(&d["thinking"])));
                    }
                    "signature_delta" => add(&mut block["signature"], &d["signature"]),
                    "input_json_delta" => self.input[i] += &said(&d["partial_json"]),
                    _ => {}
                }
            }
            "content_block_stop" => {
                let i = self.at(&e["index"])?;
                if self.raw[i]["type"] == "tool_use" && !self.input[i].is_empty() {
                    // The service wants an object back even if the model wrote something else.
                    self.raw[i]["input"] = object(&self.input[i]).unwrap_or(json!({}));
                }
            }
            "message_delta" => {
                self.used += e["usage"]["output_tokens"].as_u64().unwrap_or(0);
                self.stop = match e["delta"]["stop_reason"].as_str().unwrap_or_default() {
                    "max_tokens" | "model_context_window_exceeded" => "max_tokens",
                    "refusal" => "refusal",
                    "tool_use" => "tool_use",
                    _ => "end_turn",
                };
            }
            "message_stop" => self.whole = true,
            _ => {}
        }
        Ok(Piece::Nothing)
    }
    fn responses(&mut self, e: &Value) -> Piece {
        match e["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" => return Piece::Text(said(&e["delta"])),
            "response.refusal.delta" => {
                self.stop = "refusal";
                return Piece::Text(said(&e["delta"]));
            }
            "response.reasoning_summary_text.delta" => return Piece::Thought(said(&e["delta"])),
            "response.output_item.done" => {
                if e["item"]["type"] == "function_call" {
                    self.stop = "tool_use";
                }
                self.raw.push(e["item"].clone());
            }
            "response.completed" | "response.incomplete" => {
                self.whole = true;
                self.used = e["response"]["usage"]["total_tokens"].as_u64().unwrap_or(0);
                match e["response"]["incomplete_details"]["reason"].as_str() {
                    Some("max_output_tokens") => self.stop = "max_tokens",
                    Some(_) => self.stop = "refusal",
                    None => {}
                }
            }
            _ => {}
        }
        Piece::Nothing
    }
    fn chat(&mut self, e: &Value) -> Result<Piece, Failure> {
        if let Some(n) = e["usage"]["total_tokens"].as_u64() {
            self.used = n;
        }
        let choice = &e["choices"][0];
        if let Some(why) = choice["finish_reason"].as_str() {
            self.whole = true;
            self.stop = match why {
                "length" => "max_tokens",
                "content_filter" => "refusal",
                // Some say "stop" although they call a tool.
                _ => self.stop,
            };
        }
        let Some(delta) = choice["delta"].as_object() else {
            return Ok(Piece::Nothing);
        };
        if self.raw.is_empty() {
            self.raw = vec![json!({"role": "assistant", "content": null})];
        }
        for (i, c) in delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            // Without a number, a call with a name is a new one.
            let calls = self.raw[0]["tool_calls"].as_array().map_or(0, Vec::len);
            let new = c["function"]["name"]
                .as_str()
                .is_some_and(|n| !n.is_empty());
            let at = c["index"]
                .as_u64()
                .map(|n| usize::try_from(n).unwrap_or(usize::MAX));
            let at = at.unwrap_or(if new {
                calls
            } else {
                calls.saturating_sub(1) + i
            });
            if at > calls || at > 1000 {
                return Err(Failure::Other(
                    "The service sent a tool call out of order.".into(),
                ));
            }
            if at == calls {
                let first = json!({"type": "function", "function": {"name": "", "arguments": ""}});
                match self.raw[0]["tool_calls"].as_array_mut() {
                    Some(a) => a.push(first),
                    None => self.raw[0]["tool_calls"] = json!([first]),
                }
            }
            self.stop = "tool_use";
            let call = &mut self.raw[0]["tool_calls"][at];
            for (k, v) in c.as_object().into_iter().flatten() {
                match k.as_str() {
                    "index" => {}
                    "function" => {
                        add(&mut call["function"]["name"], &v["name"]);
                        add(&mut call["function"]["arguments"], &v["arguments"]);
                    }
                    _ if v.is_null() || v == "" => {}
                    _ => call[k] = v.clone(),
                }
            }
        }
        let message = &mut self.raw[0];
        let mut piece = Piece::Nothing;
        for (k, v) in delta {
            match k.as_str() {
                "content" if v.as_str().is_some_and(|s| !s.is_empty()) => {
                    add(&mut message["content"], v);
                    piece = Piece::Text(said(v));
                }
                "reasoning_content" | "reasoning" if v.is_string() => {
                    add(&mut message[k], v);
                    if piece == Piece::Nothing && v != "" {
                        piece = Piece::Thought(said(v));
                    }
                }
                _ => {}
            }
        }
        Ok(piece)
    }
    /// The tool calls of a finished answer. One that broke off has none: half an order is not carried out.
    pub fn calls(&mut self) -> Result<Vec<Call>, Failure> {
        if !self.whole {
            return Err(Failure::Other("The answer broke off. Try again.".into()));
        }
        let call_of = |v: &Value| v["type"] == "tool_use" || v["type"] == "function_call";
        if self.stop != "tool_use" {
            // A call that was cut off gets no result, and the service does not take one without.
            self.raw.retain(|v| !v.is_null() && !call_of(v));
            if let Some(m) = self.raw.first_mut().and_then(Value::as_object_mut) {
                m.remove("tool_calls");
            }
            let says = |v: &Value| {
                ["text", "message"].iter().any(|t| v["type"] == *t) || v["content"].is_string()
            };
            if self.stop == "refusal" || !self.raw.iter().any(says) {
                self.raw.clear();
            }
            return Ok(Vec::new());
        }
        let call = |id: &Value, name: &Value, args: &Value| Call {
            id: said(id),
            name: said(name),
            args: object(args.as_str().unwrap_or_default()),
        };
        let calls = match self.protocol {
            Anthropic => {
                let parts = self.raw.iter().zip(&self.input);
                let parts = parts.filter(|(b, _)| b["type"] == "tool_use");
                parts
                    .map(|(b, input)| call(&b["id"], &b["name"], &json!(input)))
                    .collect()
            }
            Responses => {
                let items = self.raw.iter().filter(|i| i["type"] == "function_call");
                items
                    .map(|i| call(&i["call_id"], &i["name"], &i["arguments"]))
                    .collect()
            }
            Chat => {
                let mut out = Vec::new();
                let calls = self
                    .raw
                    .first_mut()
                    .and_then(|m| m["tool_calls"].as_array_mut());
                for (i, c) in calls.into_iter().flatten().enumerate() {
                    // Some local servers give no name to a call, and the answer needs one.
                    if c["id"].as_str().is_none_or(str::is_empty) {
                        c["id"] = json!(format!("call_{i}"));
                    }
                    let f = &c["function"];
                    out.push(call(&c["id"], &f["name"], &f["arguments"]));
                }
                out
            }
        };
        self.raw.retain(|v| !v.is_null());
        Ok(calls)
    }
}
/// The object in `text`; a call without arguments may leave it empty.
fn object(text: &str) -> Option<Value> {
    if text.trim().is_empty() {
        return Some(Value::Object(Map::new()));
    }
    serde_json::from_str(text).ok().filter(Value::is_object)
}
