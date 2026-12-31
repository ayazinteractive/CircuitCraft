//! ACP (version 1) client: one JSON-RPC message per line over a child process's stdio.
use crate::{AgentKind, Entry};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

const INITIALIZE: u64 = 0;
const NEW_SESSION: u64 = 1;
const AUTH_REQUIRED: i64 = -32000;

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    /// allow_once, allow_always, reject_once, reject_always
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClientEvent {
    /// The session is open; `prompt` can be called now.
    Ready,
    /// `Entry::Agent` is a chunk of text; the UI joins consecutive chunks.
    Entry(Entry),
    Permission {
        id: String,
        title: String,
        kind: String,
        options: Vec<PermissionOption>,
    },
    TurnEnded(String),
    /// The agent entered or left plan mode.
    Planning(bool),
    NeedsLogin(String),
    Exited(String),
}

pub struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    cwd: PathBuf,
    mcp: Value,
    session: Option<String>,
    next_id: u64,
    turn: Option<u64>,
    permissions: Vec<Value>,
    tools: HashMap<String, (String, String)>,
    exited: bool,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

impl Client {
    /// `cwd` and `mcp_command` must be absolute paths. The handshake advances as `poll` is called.
    pub fn start(
        agent: &AgentKind,
        cwd: &Path,
        mcp_command: &str,
        mcp_args: &[String],
        mcp_env: &[(&str, &str)],
    ) -> io::Result<Self> {
        let env: Vec<Value> = mcp_env
            .iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect();
        let mut child = Command::new(agent.program)
            .args(agent.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other(
                "could not open the agent's stdio; start the agent again",
            ));
        };
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut client = Self {
            child,
            stdin,
            lines,
            cwd: cwd.to_owned(),
            mcp: json!([{"name": "circuitcraft", "command": mcp_command, "args": mcp_args, "env": env}]),
            session: None,
            next_id: NEW_SESSION + 1,
            turn: None,
            permissions: Vec::new(),
            tools: HashMap::new(),
            exited: false,
        };
        client.request(
            INITIALIZE,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false
                }
            }),
        )?;
        Ok(client)
    }

    // shortcut: writes block; needs a separate writer thread if an agent stops reading stdin and a message fills the pipe.
    fn send(&mut self, mut msg: Value) -> io::Result<()> {
        msg["jsonrpc"] = json!("2.0");
        writeln!(self.stdin, "{msg}")?;
        self.stdin.flush()
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> io::Result<()> {
        self.send(json!({"id": id, "method": method, "params": params}))
    }

    pub fn prompt(&mut self, prompt: &str) -> io::Result<()> {
        let Some(session) = self.session.clone() else {
            return Err(io::Error::other(
                "the agent session is not ready; wait for it to start or restart it",
            ));
        };
        if self.turn.is_some() {
            return Err(io::Error::other(
                "the agent is still working; wait for it to finish or cancel the turn",
            ));
        }
        let id = self.next_id;
        self.request(
            id,
            "session/prompt",
            json!({"sessionId": session, "prompt": [{"type": "text", "text": prompt}]}),
        )?;
        self.next_id += 1;
        self.turn = Some(id);
        Ok(())
    }

    /// Stops the turn; `TurnEnded` still reports the end.
    pub fn cancel(&mut self) -> io::Result<()> {
        let (Some(session), Some(_)) = (self.session.clone(), self.turn) else {
            return Ok(());
        };
        self.send(json!({"method": "session/cancel", "params": {"sessionId": session}}))?;
        for id in std::mem::take(&mut self.permissions) {
            self.send(json!({"id": id, "result": {"outcome": {"outcome": "cancelled"}}}))?;
        }
        Ok(())
    }

    /// `None` cancels the request. Fails if no such request is pending.
    pub fn answer_permission(&mut self, id: &str, option_id: Option<&str>) -> io::Result<()> {
        // `id` is the JSON text of the request id, so a string id carries its quotes.
        #[allow(clippy::cmp_owned)]
        let Some(at) = self.permissions.iter().position(|p| p.to_string() == id) else {
            return Err(io::Error::other(
                "this permission request is no longer pending",
            ));
        };
        let id = self.permissions.remove(at);
        let outcome = match option_id {
            Some(option) => json!({"outcome": "selected", "optionId": option}),
            None => json!({"outcome": "cancelled"}),
        };
        self.send(json!({"id": id, "result": {"outcome": outcome}}))
    }

    /// Never blocks; called every frame.
    pub fn poll(&mut self) -> Vec<ClientEvent> {
        let mut out = Vec::new();
        while !self.exited {
            match self.lines.try_recv() {
                Ok(line) => {
                    // A line that is not JSON is the agent's log output.
                    if let Ok(msg) = serde_json::from_str::<Value>(&line)
                        && let Err(e) = self.receive(&msg, &mut out)
                    {
                        out.push(ClientEvent::Entry(Entry::Notice(e.to_string())));
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.exited = true;
                    self.session = None;
                    self.turn = None;
                    self.permissions.clear();
                    let why = match self.child.try_wait() {
                        Ok(Some(status)) => status.to_string(),
                        _ => "the agent closed the connection".to_owned(),
                    };
                    out.push(ClientEvent::Exited(why));
                }
            }
        }
        out
    }

    fn receive(&mut self, msg: &Value, out: &mut Vec<ClientEvent>) -> io::Result<()> {
        let params = &msg["params"];
        match (msg["method"].as_str(), msg.get("id")) {
            (Some("session/update"), None) => self.update(&params["update"], out),
            (Some("session/request_permission"), Some(id)) => {
                let call = &params["toolCall"];
                let known = self.tools.get(&text(&call["toolCallId"]));
                let title = call["title"].as_str().map(str::to_owned);
                self.permissions.push(id.clone());
                out.push(ClientEvent::Permission {
                    id: id.to_string(),
                    title: title.or(known.map(|t| t.0.clone())).unwrap_or_default(),
                    kind: text(&call["kind"]),
                    options: params["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|o| PermissionOption {
                            id: text(&o["optionId"]),
                            name: text(&o["name"]),
                            kind: text(&o["kind"]),
                        })
                        .collect(),
                });
            }
            (Some(_), Some(id)) => {
                self.send(
                    json!({"id": id, "error": {"code": -32601, "message": "Method not found"}}),
                )?;
            }
            (None, Some(id)) => return self.response(id.as_u64(), msg, out),
            _ => {}
        }
        Ok(())
    }

    fn response(
        &mut self,
        id: Option<u64>,
        msg: &Value,
        out: &mut Vec<ClientEvent>,
    ) -> io::Result<()> {
        let is_turn = id.is_some() && id == self.turn;
        if is_turn {
            self.turn = None;
        }
        if let Some(error) = msg.get("error") {
            let why = text(&error["message"]);
            out.push(if error["code"].as_i64() == Some(AUTH_REQUIRED) {
                ClientEvent::NeedsLogin(why)
            } else {
                ClientEvent::Entry(Entry::Notice(why))
            });
            if is_turn {
                out.push(ClientEvent::TurnEnded("error".to_owned()));
            }
            return Ok(());
        }
        let result = &msg["result"];
        if is_turn {
            out.push(ClientEvent::TurnEnded(text(&result["stopReason"])));
        } else if id == Some(INITIALIZE) {
            if result["protocolVersion"].as_u64() != Some(1) {
                return Err(io::Error::other(
                    "the agent does not support ACP version 1; update the agent",
                ));
            }
            let params = json!({"cwd": self.cwd, "mcpServers": self.mcp});
            self.request(NEW_SESSION, "session/new", params)?;
        } else if id == Some(NEW_SESSION) {
            let Some(session) = result["sessionId"].as_str() else {
                return Err(io::Error::other(
                    "the agent returned no session id; restart or update the agent",
                ));
            };
            self.session = Some(session.to_owned());
            out.push(ClientEvent::Ready);
        }
        Ok(())
    }

    fn update(&mut self, update: &Value, out: &mut Vec<ClientEvent>) {
        match update["sessionUpdate"].as_str() {
            Some("current_mode_update") => {
                out.push(ClientEvent::Planning(update["currentModeId"] == "plan"));
            }
            Some("agent_message_chunk") => {
                if let Some(t) = update["content"]["text"].as_str() {
                    out.push(ClientEvent::Entry(Entry::Agent(t.to_owned())));
                }
            }
            Some("tool_call" | "tool_call_update") => {
                // An update carries only the changed fields.
                let tool = self
                    .tools
                    .entry(text(&update["toolCallId"]))
                    .or_insert_with(|| (String::new(), "pending".to_owned()));
                if let Some(title) = update["title"].as_str() {
                    tool.0 = title.to_owned();
                }
                if let Some(status) = update["status"].as_str() {
                    tool.1 = status.to_owned();
                }
                let (title, status) = tool.clone();
                out.push(ClientEvent::Entry(Entry::Tool { title, status }));
            }
            _ => {}
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn start(script: &'static [&'static str]) -> Client {
        let agent = AgentKind {
            name: "fake",
            program: "sh",
            args: script,
        };
        Client::start(
            &agent,
            Path::new("/"),
            "/bin/mcp",
            &["mcp".to_owned()],
            &[("K", "V")],
        )
        .unwrap()
    }

    fn until(c: &mut Client, done: impl Fn(&ClientEvent) -> bool) -> Vec<ClientEvent> {
        let (began, mut all) = (Instant::now(), Vec::new());
        while !all.iter().any(&done) {
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "timed out: {all:?}"
            );
            all.extend(c.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    // Each step checks the expected message; on a mismatch the agent exits and the test fails.
    const FAKE: &str = r#"
want() { read -r l; case "$l" in *"$1"*) ;; *) exit 9;; esac; }
want '"protocolVersion":1'
echo 'log line'
echo '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}'
want '"command":"/bin/mcp"'
echo '{"jsonrpc":"2.0","id":1,"result":{"sessionId":"s1"}}'
want '"text":"hello"'
echo '{"jsonrpc":"2.0","id":"f","method":"fs/read_text_file","params":{}}'
want '-32601'
echo '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi there"}}}}'
echo '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"t","title":"place"}}}'
echo '{"jsonrpc":"2.0","id":"p","method":"session/request_permission","params":{"toolCall":{"toolCallId":"t","kind":"edit"},"options":[{"optionId":"ok","name":"Allow","kind":"allow_once"}]}}'
want '"optionId":"ok"'
echo '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call_update","toolCallId":"t","status":"completed"}}}'
echo '{"jsonrpc":"2.0","id":2,"result":{"stopReason":"end_turn"}}'
want '"text":"two"'
echo '{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"toolCall":{"toolCallId":"t"},"options":[]}}'
want 'session/cancel'
want '"outcome":"cancelled"'
echo '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"cancelled"}}'
"#;

    #[test]
    fn full_conversation() {
        let mut c = start(&["-c", FAKE]);
        assert!(c.prompt("early").is_err());
        until(&mut c, |e| *e == ClientEvent::Ready);
        c.prompt("hello").unwrap();
        let seen = until(&mut c, |e| matches!(e, ClientEvent::Permission { .. }));
        assert!(seen.contains(&ClientEvent::Entry(Entry::Agent("hi there".into()))));
        let Some(ClientEvent::Permission {
            id, title, options, ..
        }) = seen.last()
        else {
            panic!("{seen:?}")
        };
        assert_eq!((title.as_str(), options[0].id.as_str()), ("place", "ok"));
        c.answer_permission(id, Some("ok")).unwrap();
        assert!(c.answer_permission(id, None).is_err());
        let seen = until(&mut c, |e| *e == ClientEvent::TurnEnded("end_turn".into()));
        assert!(seen.contains(&ClientEvent::Entry(Entry::Tool {
            title: "place".into(),
            status: "completed".into()
        })));
        c.prompt("two").unwrap();
        until(&mut c, |e| matches!(e, ClientEvent::Permission { .. }));
        c.cancel().unwrap();
        let seen = until(&mut c, |e| matches!(e, ClientEvent::Exited(_)));
        assert!(seen.contains(&ClientEvent::TurnEnded("cancelled".into())));
        assert!(c.prompt("late").is_err());
    }

    #[test]
    fn login_needed() {
        let mut c = start(&[
            "-c",
            r#"read l; echo '{"id":0,"result":{"protocolVersion":1}}'; read l; echo '{"id":1,"error":{"code":-32000,"message":"log in"}}'; read l"#,
        ]);
        until(&mut c, |e| *e == ClientEvent::NeedsLogin("log in".into()));
    }

    #[test]
    fn drop_kills() {
        let c = start(&["-c", "exec sleep 60"]);
        let pid = c.child.id().to_string();
        drop(c);
        let alive = Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status();
        assert!(!alive.unwrap().success());
    }
}
