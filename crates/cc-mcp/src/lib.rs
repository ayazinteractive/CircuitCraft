//! MCP server: one JSON-RPC 2.0 message per line over stdio.
pub mod bridge;
use cc_engine::{Access, CommandError, CommandSpec, Session, commands};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const MAX_MESSAGE: usize = 16 * 1024 * 1024;
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

type Outcome<T> = Result<T, CommandError>;
/// Where commands run: the session in this process or the running app.
pub trait Host {
    fn execute(&mut self, id: &str, params: &Value) -> Outcome<Value>;
    fn batch(&mut self, cmds: &[(String, Value)]) -> Outcome<Vec<Value>>;
}
/// A session that runs without a window.
pub struct Local {
    pub session: Session,
    pub access: Access,
}
impl Host for Local {
    fn execute(&mut self, id: &str, params: &Value) -> Outcome<Value> {
        self.session.execute_with(id, params, &self.access)
    }
    fn batch(&mut self, cmds: &[(String, Value)]) -> Outcome<Vec<Value>> {
        self.session.batch_with(cmds, &self.access)
    }
}

pub fn serve_stdio(mut s: impl Host) -> Result<(), String> {
    serve(&mut s, io::stdin().lock(), io::stdout().lock()).map_err(|e| e.to_string())
}

fn serve(s: &mut impl Host, mut input: impl BufRead, mut out: impl Write) -> io::Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let limit = MAX_MESSAGE as u64 + 1;
        if input.by_ref().take(limit).read_until(b'\n', &mut buf)? == 0 {
            return Ok(());
        }
        let reply = if buf.len() > MAX_MESSAGE && buf.last() != Some(&b'\n') {
            // Discard the rest of the line without buffering it.
            loop {
                buf.clear();
                let n = input.by_ref().take(65536).read_until(b'\n', &mut buf)?;
                if n == 0 || buf.last() == Some(&b'\n') {
                    break;
                }
            }
            Some(error(
                Value::Null,
                -32600,
                "Message exceeds the 16 MiB limit; split it into smaller ones",
            ))
        } else {
            match std::str::from_utf8(&buf) {
                Ok(line) if line.trim().is_empty() => None,
                Ok(line) => handle(s, line),
                Err(_) => Some(error(Value::Null, -32700, "Invalid UTF-8")),
            }
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
}

fn error(id: Value, code: i64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

/// Handles one JSON-RPC message; notifications get no reply.
pub fn handle(s: &mut impl Host, line: &str) -> Option<String> {
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(error(Value::Null, -32700, "Invalid JSON"));
    };
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str);
    let id_ok = matches!(id, None | Some(Value::String(_) | Value::Number(_)));
    let (Some(method), true, Some("2.0")) =
        (method, id_ok, msg.get("jsonrpc").and_then(Value::as_str))
    else {
        return Some(error(
            Value::Null,
            -32600,
            "Invalid request: expected a JSON-RPC 2.0 object with a method and a string or number id",
        ));
    };
    let id = id?;
    let params = &msg["params"];
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = if VERSIONS.contains(&asked) {
                asked
            } else {
                VERSIONS[0]
            };
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "circuitcraft", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Lengths are integers in nm and y points down. Find a command with find_commands first, then run it with call_command."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(error(id, -32602, "name is required"));
            };
            let args = match params.get("arguments") {
                None => json!({}),
                Some(a) if a.is_object() => a.clone(),
                Some(_) => return Some(error(id, -32602, "arguments must be an object")),
            };
            match call_tool(s, name, &args) {
                None => {
                    return Some(error(
                        id,
                        -32602,
                        &format!("Unknown tool: {name}. See tools/list"),
                    ));
                }
                Some(Ok(v)) => {
                    json!({"content": [{"type": "text", "text": v.to_string()}], "isError": false})
                }
                Some(Err(e)) => {
                    let v = json!({"code": e.code, "message": e.message, "field": e.field});
                    json!({"content": [{"type": "text", "text": v.to_string()}], "isError": true})
                }
            }
        }
        _ => return Some(error(id, -32601, &format!("Unknown method: {method}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
}

fn tools() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: Value| {
        json!({"name": name, "description": description, "inputSchema":
            {"type": "object", "properties": properties, "required": required, "additionalProperties": false}})
    };
    let text = json!({"type": "string"});
    let step = json!({"id": {"type": "string"}, "params": {"type": "object"}});
    json!([
        tool(
            "find_commands",
            "Search commands by words; an empty query returns all of them",
            json!({"query": text}),
            json!([])
        ),
        tool(
            "describe_command",
            "Get a command's input schema and effect",
            json!({"id": text}),
            json!(["id"])
        ),
        tool(
            "call_command",
            "Run one command",
            step.clone(),
            json!(["id"])
        ),
        tool(
            "batch",
            "Run several commands, all or nothing, as a single undo step",
            json!({"commands": {"type": "array", "items": {"type": "object", "properties": step, "required": ["id"]}}}),
            json!(["commands"])
        ),
        tool(
            "inspect_project",
            "Get a full summary of the project",
            json!({}),
            json!([])
        ),
        tool("check", "Run ERC and DRC", json!({}), json!([])),
        tool(
            "simulate",
            "Run a SPICE simulation",
            json!({"analysis": {}}),
            json!([])
        ),
        tool(
            "autoroute",
            "Autoroute the board",
            json!({"nets": {"type": "array", "items": text}, "seed": {"type": "integer"}}),
            json!([])
        ),
        tool(
            "search_parts",
            "Search the part library",
            json!({"query": text}),
            json!(["query"])
        ),
    ])
}

fn invalid(field: &str, message: &str) -> CommandError {
    CommandError {
        code: "invalid_params".into(),
        message: message.into(),
        field: Some(field.into()),
    }
}

fn describe(c: &CommandSpec) -> Value {
    json!({"id": c.id, "label": c.label, "shortcut": c.shortcut,
        "effect": format!("{:?}", c.effect).to_lowercase(),
        "input": serde_json::from_str::<Value>(c.input).unwrap_or_else(|_| json!(c.input))})
}

fn step(v: &Value) -> Result<(String, Value), CommandError> {
    let id = v["id"]
        .as_str()
        .ok_or_else(|| invalid("id", "id is required"))?;
    Ok((
        id.into(),
        v.get("params").cloned().unwrap_or_else(|| json!({})),
    ))
}

/// `None`: no such tool.
fn call_tool(s: &mut impl Host, name: &str, args: &Value) -> Option<Result<Value, CommandError>> {
    Some(match name {
        "find_commands" => {
            let query = args["query"].as_str().unwrap_or_default().to_lowercase();
            let found: Vec<Value> = commands()
                .iter()
                .filter(|c| {
                    let hay = format!("{} {}", c.id, c.label).to_lowercase();
                    query.split_whitespace().all(|w| hay.contains(w))
                })
                .map(describe)
                .collect();
            Ok(json!({"commands": found}))
        }
        "describe_command" => step(args).and_then(|(id, _)| {
            commands()
                .iter()
                .find(|c| c.id == id)
                .map(describe)
                .ok_or_else(|| {
                    invalid(
                        "id",
                        &format!("Unknown command: {id}. Use find_commands to list valid ids"),
                    )
                })
        }),
        "call_command" => step(args).and_then(|(id, p)| s.execute(&id, &p)),
        "batch" => args["commands"]
            .as_array()
            .ok_or_else(|| invalid("commands", "a commands array is required"))
            .and_then(|a| a.iter().map(step).collect::<Result<Vec<_>, _>>())
            .and_then(|steps| s.batch(&steps))
            .map(|results| json!({"results": results})),
        "inspect_project" => s.execute("project.inspect", args),
        "check" => s.execute("erc.run", args).and_then(|erc| {
            let drc = s.execute("drc.run", args)?;
            Ok(json!({"erc": erc, "drc": drc}))
        }),
        "simulate" => s.execute("sim.run", args),
        "autoroute" => s.execute("route.auto", args),
        "search_parts" => s.execute("library.search", args),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Local {
        Local {
            session: Session::new(cc_model::Project::default()),
            access: Access::default(),
        }
    }
    fn send(s: &mut Local, m: Value) -> Value {
        serde_json::from_str(&handle(s, &m.to_string()).unwrap()).unwrap()
    }
    fn call(s: &mut Local, name: &str, args: Value) -> Value {
        send(
            s,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}),
        )
    }

    #[test]
    fn handshake() {
        let mut s = session();
        for v in VERSIONS {
            let r = send(
                &mut s,
                json!({"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":v}}),
            );
            assert_eq!(r["result"]["protocolVersion"], v);
            assert_eq!(r["id"], "a");
        }
        let r = send(
            &mut s,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"x"}}),
        );
        assert_eq!(r["result"]["protocolVersion"], VERSIONS[0]);
        assert!(
            handle(
                &mut s,
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
            )
            .is_none()
        );
        let r = send(
            &mut s,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        );
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 9);
    }

    #[test]
    fn every_command_is_described() {
        let mut s = session();
        for c in commands() {
            let r = call(&mut s, "describe_command", json!({"id": c.id}));
            assert_eq!(r["result"]["isError"], false, "{}", c.id);
        }
    }

    #[test]
    fn errors() {
        let mut s = session();
        let r: Value = serde_json::from_str(&handle(&mut s, "{").unwrap()).unwrap();
        assert_eq!(r["error"]["code"], -32700);
        assert_eq!(send(&mut s, json!([]))["error"]["code"], -32600);
        assert_eq!(
            send(&mut s, json!({"jsonrpc":"2.0","id":1,"method":"nope"}))["error"]["code"],
            -32601
        );
        assert_eq!(call(&mut s, "nope", json!({}))["error"]["code"], -32602);
        assert_eq!(
            call(&mut s, "call_command", json!({"id":"nope"}))["result"]["isError"],
            true
        );
        assert_eq!(call(&mut s, "batch", json!({}))["result"]["isError"], true);
    }

    #[test]
    fn oversized_line_is_rejected_and_stream_recovers() {
        let mut input = vec![b'x'; MAX_MESSAGE + 100_000];
        input.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n");
        let mut out = Vec::new();
        serve(&mut session(), &input[..], &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<Value> = out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["error"]["code"], -32600);
        assert_eq!(lines[1]["id"], 7);
    }
}
