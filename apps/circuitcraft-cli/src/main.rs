use cc_engine::{Access, Session};
use cc_mcp::{Local, bridge};

const USAGE: &str = "usage: circuitcraft-cli mcp [--connect ADDRESS | --allow-path DIR…] | run <command> [json] | commands";

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut session = Session::new(cc_model::Project::default());
    match args[..] {
        ["mcp", ref rest @ ..] => mcp(session, rest),
        ["commands"] => {
            for c in cc_engine::commands() {
                println!("{}\t{}", c.id, c.label);
            }
            Ok(())
        }
        ["run", id] => execute(&mut session, id, "{}"),
        ["run", id, params] => execute(&mut session, id, params),
        _ => Err(USAGE.into()),
    }
}

/// File commands can only reach the working directory and the `--allow-path` directories.
fn mcp(session: Session, args: &[&str]) -> Result<(), String> {
    if let ["--connect", addr] = args {
        let token = std::env::var(bridge::TOKEN_ENV).map_err(|_| {
            format!(
                "{} is not set; the CircuitCraft app sets it when it starts an agent",
                bridge::TOKEN_ENV
            )
        })?;
        return cc_mcp::serve_stdio(bridge::Remote::connect(addr, &token)?);
    }
    let mut roots = vec![std::env::current_dir().map_err(|e| e.to_string())?];
    for pair in args.chunks(2) {
        let ["--allow-path", dir] = pair else {
            return Err(USAGE.into());
        };
        roots.push(dir.into());
    }
    let access = Access {
        roots: Some(roots),
        ..Default::default()
    };
    cc_mcp::serve_stdio(Local { session, access })
}

fn execute(session: &mut Session, id: &str, params: &str) -> Result<(), String> {
    let params =
        serde_json::from_str(params).map_err(|e| format!("Invalid JSON in params: {e}"))?;
    let result = session
        .execute(id, &params)
        .map_err(|e| format!("{}: {}", e.code, e.message))?;
    println!("{result:#}");
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
