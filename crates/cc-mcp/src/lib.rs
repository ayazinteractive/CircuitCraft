//! MCP server: one JSON-RPC 2.0 message per line over stdio.
pub mod bridge;
use cc_engine::{Access, CommandError, CommandSpec, Session, commands};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const MAX_MESSAGE: usize = 16 * 1024 * 1024;
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// The guides in `skills/`, compiled in.
const SKILLS: [(&str, &str); 3] = [
    (
        "schematic",
        include_str!("../../../skills/circuitcraft-schematic/SKILL.md"),
    ),
    (
        "pcb",
        include_str!("../../../skills/circuitcraft-pcb/SKILL.md"),
    ),
    (
        "checking",
        include_str!("../../../skills/circuitcraft-checking/SKILL.md"),
    ),
];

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
                "instructions": "Lengths are integers in nm and y points down. Read skill_reference (schematic, pcb or checking) before you start. Find a command with find_commands first, read its parameters with describe_command, then run it with call_command."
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
            "Search commands by words, best match first; an empty query returns all of them. Rows are short: describe_command gives the full input schema",
            json!({"query": text, "limit": {"type": "integer", "minimum": 1, "description": "12 if left out"}}),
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
            "Get the project. summary: true gives counts only; limit and offset page through symbols, wires, nets and board items (page.totals and page.more tell what is left, pour fills are left out). Use them on large projects",
            json!({"summary": {"type": "boolean"}, "limit": {"type": "integer", "minimum": 1}, "offset": {"type": "integer", "minimum": 0}}),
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
            "Search the built-in, project and installed KiCad parts",
            json!({"query": text, "limit": {"type": "integer", "minimum": 1}, "installed": {"type": "boolean"}}),
            json!(["query"])
        ),
        tool(
            "skill_reference",
            "Read a short guide with working examples",
            json!({"skill": {"enum": SKILLS.map(|s| s.0)}}),
            json!(["skill"])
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

/// Which part of the project `inspect_project` shows.
struct View {
    summary: bool,
    offset: usize,
    limit: usize,
}
impl View {
    /// `None`: nothing was asked for, show everything.
    fn parse(args: &Value) -> Outcome<Option<View>> {
        let mut view = View {
            summary: false,
            offset: 0,
            limit: usize::MAX,
        };
        let args = args.as_object().into_iter().flatten();
        let mut any = false;
        for (k, v) in args {
            let number = v.as_u64().and_then(|n| usize::try_from(n).ok());
            match (k.as_str(), v.as_bool(), number) {
                ("summary", Some(b), _) => view.summary = b,
                ("offset", _, Some(n)) => view.offset = n,
                ("limit", _, Some(n)) if n > 0 => view.limit = n,
                _ => {
                    return Err(invalid(
                        k,
                        "Use summary (true or false), limit (1 or more) and offset (0 or more)",
                    ));
                }
            }
            any |= v != &json!(false);
        }
        Ok(any.then_some(view))
    }
    fn apply(&self, mut v: Value) -> Value {
        let mut totals = serde_json::Map::new();
        let mut more = false;
        let mut cut = |owner: &mut Value, prefix: &str, keys: &[&str]| {
            for key in keys {
                let Some(list) = owner.get_mut(key) else {
                    continue;
                };
                let total = match list {
                    Value::Array(a) => a.len(),
                    Value::Object(o) => o.len(),
                    _ => continue,
                };
                if self.summary {
                    *list = json!(total);
                    continue;
                }
                totals.insert(format!("{prefix}{key}"), json!(total));
                more |= self.offset.saturating_add(self.limit) < total;
                *list = match list.take() {
                    Value::Array(a) => a.into_iter().skip(self.offset).take(self.limit).collect(),
                    Value::Object(o) => {
                        Value::Object(o.into_iter().skip(self.offset).take(self.limit).collect())
                    }
                    other => other,
                };
            }
        };
        for sheet in v["sheets"].as_array_mut().into_iter().flatten() {
            let prefix = format!("{}.", sheet["name"].as_str().unwrap_or_default());
            cut(
                sheet,
                &prefix,
                &["symbols", "wires", "junctions", "no_connects"],
            );
        }
        cut(&mut v, "", &["nets", "classes", "rules", "analyses"]);
        if let Some(board) = v.get_mut("board") {
            for z in board["zones"].as_object_mut().into_iter().flatten() {
                if let Some(z) = z.1.as_object_mut() {
                    z.remove("fill");
                }
            }
            let items = [
                "footprints",
                "tracks",
                "vias",
                "zones",
                "drawings",
                "outline",
            ];
            cut(board, "board.", &items);
        }
        if !self.summary {
            v["page"] = json!({"offset": self.offset, "totals": totals, "more": more});
        }
        v
    }
}

/// "items, by, sheet?": the parameters without their types.
fn parameters(c: &CommandSpec) -> String {
    let schema: Value = serde_json::from_str(c.input).unwrap_or_default();
    let required = schema["required"].as_array();
    let needed = |k: &String| required.is_some_and(|r| r.iter().any(|x| x == k));
    let names = schema["properties"].as_object().into_iter().flatten();
    let (must, may): (Vec<_>, Vec<_>) = names.map(|x| x.0).partition(|k| needed(k));
    let may = may.into_iter().map(|k| format!("{k}?"));
    let all: Vec<String> = must.into_iter().cloned().chain(may).collect();
    all.join(", ")
}
/// How well one word of a query fits a command; 0 is not at all.
fn fit(word: &str, c: &CommandSpec, parameters: &str) -> usize {
    let best = |text: &str| {
        let text = text.to_lowercase();
        let words = text.split(|c: char| !c.is_alphanumeric());
        let one = |t: &str| {
            if t == word {
                4
            } else if (word.len() > 1 && t.starts_with(word))
                || (t.len() > 3 && word.starts_with(t))
            {
                2
            } else {
                usize::from(word.len() > 3 && t.contains(word))
            }
        };
        words.map(one).max().unwrap_or_default()
    };
    // The names count more than the parameters.
    (best(c.id) * 4)
        .max(best(c.label) * 3)
        .max(best(parameters))
}
fn find_commands(args: &Value) -> Outcome<Value> {
    let query = args["query"].as_str().unwrap_or_default().to_lowercase();
    let words: Vec<&str> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let limit = match args.get("limit") {
        None if words.is_empty() => usize::MAX,
        None => 12,
        Some(v) => v
            .as_u64()
            .filter(|n| *n > 0)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| invalid("limit", "Use a whole number, 1 or more"))?,
    };
    let mut found: Vec<_> = commands()
        .iter()
        .filter_map(|c| {
            let parameters = parameters(c);
            let fits = words.iter().map(|w| fit(w, c, &parameters));
            let fits: Vec<usize> = fits.filter(|n| *n > 0).collect();
            // First by the number of words that fit, then by how well.
            let rank = (fits.len(), fits.iter().sum::<usize>());
            (words.is_empty() || rank.0 > 0).then_some((rank, c, parameters))
        })
        .collect();
    found.sort_by_key(|x| std::cmp::Reverse(x.0));
    let total = found.len();
    let rows: Vec<Value> = found
        .into_iter()
        .take(limit)
        .map(|(_, c, parameters)| {
            json!({"id": c.id, "label": c.label, "effect": format!("{:?}", c.effect).to_lowercase(),
                "parameters": parameters})
        })
        .collect();
    Ok(json!({"commands": rows, "total": total}))
}

/// `None`: no such tool.
fn call_tool(s: &mut impl Host, name: &str, args: &Value) -> Option<Result<Value, CommandError>> {
    Some(match name {
        "find_commands" => find_commands(args),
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
        "inspect_project" => View::parse(args).and_then(|view| {
            let v = s.execute("project.inspect", &json!({}))?;
            Ok(match view {
                Some(view) => view.apply(v),
                None => v,
            })
        }),
        "skill_reference" => {
            let asked = args["skill"].as_str().unwrap_or_default();
            let asked = asked.strip_prefix("circuitcraft-").unwrap_or(asked);
            SKILLS
                .iter()
                .find(|x| x.0 == asked)
                .map(|x| json!({"skill": x.0, "text": x.1}))
                .ok_or_else(|| invalid("skill", "Use schematic, pcb or checking"))
        }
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
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 10);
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

    #[test]
    fn find_commands_ranks_and_stays_short() {
        let mut s = session();
        let mut find = |args| answer(&call(&mut s, "find_commands", args));
        let ids = |v: &Value| -> Vec<String> {
            let rows = v["commands"].as_array().unwrap().iter();
            rows.map(|c| c["id"].as_str().unwrap().into()).collect()
        };
        for (query, first) in [
            ("place part", "schematic.place"),
            ("paste", "edit.paste"),
            ("how do I copy the selected items", "edit.copy"),
            ("renumber designators annotate", "schematic.annotate"),
            ("board outline", "board.outline"),
            ("run drc", "drc.run"),
            ("route.via", "route.via"),
            ("fill the pours", "pour.fill"),
            ("paper size", "schematic.set_paper"),
            ("rename a net", "net.rename"),
        ] {
            let v = find(json!({"query": query}));
            assert_eq!(ids(&v)[0], first, "{query}: {:?}", ids(&v));
            assert!(ids(&v).len() <= 12 && v.to_string().len() < 3000, "{query}");
        }
        let all = find(json!({}));
        assert_eq!(ids(&all).len(), commands().len());
        assert!(all.to_string().len() < 200 * commands().len());
        let v = find(json!({"query": "schematic", "limit": 2}));
        assert_eq!(ids(&v).len(), 2);
        assert!(v["total"].as_u64().unwrap() > 10);
        let v = find(json!({"query": "wire"}));
        let row = v["commands"].as_array().unwrap().iter();
        let row = row.clone().find(|c| c["id"] == "schematic.wire").unwrap();
        assert_eq!(row["parameters"], "path, net_name?, sheet?");
        assert_eq!(ids(&find(json!({"query": "zzz"}))).len(), 0);
        assert_eq!(find(json!({"query": "a", "limit": 0}))["field"], "limit");
    }
    fn answer(r: &Value) -> Value {
        serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    /// Runs every example line of a guide in order: `[$name = ]tool {arguments}`. Lines that use the installed KiCad
    /// libraries are skipped when there are none.
    #[test]
    fn every_guide_example_works() {
        let dir = std::env::temp_dir().join(format!("cc-mcp-{}", uuid::Uuid::new_v4()));
        let kicad = std::path::Path::new("/Applications/KiCad/KiCad.app/Contents/SharedSupport");
        for (skill, _) in SKILLS {
            let mut s = session();
            let r = call(&mut s, "skill_reference", json!({"skill": skill}));
            let text = answer(&r)["text"].as_str().unwrap().to_owned();
            assert!(text.starts_with(&format!("---\nname: circuitcraft-{skill}\n")));
            let mut ids: Vec<(String, String)> = Vec::new();
            let mut ran = 0;
            let mut skipped: Vec<String> = Vec::new();
            for line in text.split("```").skip(1).step_by(2).flat_map(str::lines) {
                if line.is_empty() {
                    continue;
                }
                let (name, rest) = match line.split_once(" = ").filter(|_| line.starts_with('$')) {
                    Some((n, rest)) => (Some(n), rest),
                    None => (None, line),
                };
                let library = line.contains("library.") && !line.contains("part_save");
                let lost = skipped.iter().any(|n| line.contains(&format!("\"{n}\"")));
                if !kicad.exists() && (library || line.contains("Device:") || lost) {
                    println!("skipped, no KiCad: {line}");
                    skipped.extend(name.map(String::from));
                    continue;
                }
                let (tool, args) = rest.split_once(' ').unwrap();
                let mut args = args.replace("\"out/", &format!("\"{}/", dir.display()));
                for (n, id) in &ids {
                    args = args.replace(&format!("\"{n}\""), id);
                }
                assert!(!args.contains("\"$"), "unknown id: {line}");
                std::fs::create_dir_all(&dir).unwrap();
                let r = call(&mut s, tool, serde_json::from_str(&args).unwrap());
                let out = answer(&r);
                let no_engine = out["message"]
                    .as_str()
                    .is_some_and(|m| m.starts_with("Cannot start ngspice"));
                assert!(
                    r["result"]["isError"] == false || no_engine,
                    "{skill}: {line}\n{out}"
                );
                if let Some(n) = name {
                    let kept = if out["id"].is_null() {
                        &out["clip"]
                    } else {
                        &out["id"]
                    };
                    assert!(!kept.is_null(), "{line}\n{out}");
                    ids.push((n.into(), kept.to_string()));
                }
                ran += 1;
            }
            assert!(ran >= 10, "{skill}: {ran} examples");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let r = call(&mut session(), "skill_reference", json!({"skill": "x"}));
        assert_eq!(answer(&r)["field"], "skill");
    }
    #[test]
    fn inspect_project_can_be_read_in_parts() {
        let mut s = session();
        call(&mut s, "call_command", json!({"id": "project.sample"}));
        let pour = json!({"id": "pour.create", "params": {"net": "0", "layer": 31}});
        call(&mut s, "call_command", pour);
        call(&mut s, "call_command", json!({"id": "pour.fill"}));
        let mut get = |args| answer(&call(&mut s, "inspect_project", args));
        let full = get(json!({}));
        let sum = get(json!({"summary": true}));
        assert_eq!(sum["sheets"][0]["symbols"], 5);
        assert_eq!(
            (&sum["nets"], &sum["board"]["footprints"]),
            (&json!(3), &json!(4))
        );
        assert!(sum.to_string().len() * 10 < full.to_string().len());
        let mut seen = Vec::new();
        for offset in [0, 2, 4] {
            let v = get(json!({"limit": 2, "offset": offset}));
            assert_eq!(v["page"]["totals"]["Main.symbols"], 5);
            assert_eq!(v["page"]["more"], offset < 4);
            assert!(!v.to_string().contains("\"fill\""));
            seen.extend(v["sheets"][0]["symbols"].as_array().unwrap().clone());
        }
        assert_eq!(json!(seen), full["sheets"][0]["symbols"]);
        for (bad, field) in [
            (json!({"limit": 0}), "limit"),
            (json!({"offset": -1}), "offset"),
            (json!({"summary": 1}), "summary"),
            (json!({"bogus": 1}), "bogus"),
        ] {
            assert_eq!(get(bad)["field"], field);
        }
    }
}
