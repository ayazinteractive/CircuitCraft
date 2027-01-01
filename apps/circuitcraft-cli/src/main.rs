use cc_engine::{Access, Session};
use cc_mcp::{Local, bridge};
use std::path::PathBuf;

const USAGE: &str = "usage: circuitcraft-cli mcp [--connect ADDRESS | --allow-path DIR…] | run <command> [json] | commands [id]";

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut session = Session::new(cc_model::Project::default());
    match args[..] {
        ["mcp", ref rest @ ..] => mcp(session, rest),
        // The app starts this one for the services that take a key.
        ["agent", service, url, model] => cc_llm::serve(
            service,
            cc_llm::Choice {
                url: url.into(),
                model: model.into(),
                ..Default::default()
            },
        ),
        ["commands"] => {
            for c in cc_engine::commands() {
                println!("{}\t{}", c.id, c.label);
            }
            Ok(())
        }
        ["commands", id] => {
            let help = cc_mcp::command_help(id).map_err(|e| e.message)?;
            println!("{help:#}");
            Ok(())
        }
        ["run", id] => execute(&mut session, id, "{}"),
        ["run", id, params] => execute(&mut session, id, params),
        _ => Err(USAGE.into()),
    }
}

/// The folder the server was started in, unless that is the whole disk or a home folder: desktop clients start servers
/// there, and nobody meant to hand it over.
fn working_folder(dir: PathBuf, home: Option<PathBuf>) -> Option<PathBuf> {
    let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
    let dir = real(dir);
    let too_wide = home.is_some_and(|h| real(h).starts_with(&dir)) || dir.parent().is_none();
    (!too_wide).then_some(dir)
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
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut roots: Vec<PathBuf> = working_folder(here, std::env::home_dir())
        .into_iter()
        .collect();
    for pair in args.chunks(2) {
        let ["--allow-path", dir] = pair else {
            return Err(USAGE.into());
        };
        roots.push(dir.into());
    }
    if roots.is_empty() {
        eprintln!(
            "Started in the home folder or above it: no file can be read or written. Name folders with --allow-path DIR"
        );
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

#[cfg(test)]
mod tests {
    use super::working_folder;
    use std::path::PathBuf;
    #[test]
    fn a_home_folder_or_the_disk_is_not_a_working_folder() {
        let home = std::env::temp_dir().canonicalize().unwrap();
        let run = |dir: PathBuf| working_folder(dir, Some(home.clone()));
        assert_eq!(run("/".into()), None);
        assert_eq!(run(home.clone()), None);
        assert_eq!(run(home.parent().unwrap().into()), None);
        assert_eq!(run(home.join("project")), Some(home.join("project")));
        assert_eq!(working_folder("/".into(), None), None);
    }
}
