//! ACP client and permission gate. No UI.
pub mod client;
pub mod gate;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub use client::{Client, ClientEvent, PermissionOption};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Entry {
    User(String),
    Agent(String),
    Tool(Call),
    /// The agent's reasoning.
    Thought(String),
    /// The agent's list of steps with their status; replaced as a whole.
    Plan(Vec<(String, String)>),
    Notice(String),
}
/// A tool call as the agent reports it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub id: String,
    pub title: String,
    /// read, edit, delete, move, search, execute, think, fetch, switch_mode or other
    pub kind: String,
    /// pending, in_progress, completed, failed or cancelled
    pub status: String,
    /// Input, files, changes and output as text.
    pub detail: String,
}
/// A program that speaks ACP and how a user gets it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentKind {
    pub name: &'static str,
    pub program: &'static str,
    pub args: &'static [&'static str],
    /// Arguments after those, and variables only this process gets.
    pub more: Vec<String>,
    pub env: Vec<(&'static str, String)>,
    /// The command that installs it. We show it and never run it.
    pub install: &'static str,
    /// The command that signs in when the agent itself offers no way.
    pub login: &'static str,
    /// Where the program is; `None` if it is not installed.
    pub path: Option<PathBuf>,
}
/// The agents we know, with the place of those that are installed.
pub fn discover() -> Vec<AgentKind> {
    find(&folders())
}
fn find(folders: &[PathBuf]) -> Vec<AgentKind> {
    let known = [
        AgentKind {
            name: "Claude",
            program: "claude-agent-acp",
            install: "npm install -g @agentclientprotocol/claude-agent-acp",
            login: "claude auth login",
            ..Default::default()
        },
        AgentKind {
            name: "ChatGPT (Codex)",
            program: "codex-acp",
            install: "npm install -g @agentclientprotocol/codex-acp",
            login: "codex login",
            ..Default::default()
        },
        AgentKind {
            name: "Gemini",
            program: "gemini",
            args: &["--acp"],
            install: "npm install -g @google/gemini-cli",
            login: "gemini",
            ..Default::default()
        },
        AgentKind {
            name: "OpenCode",
            program: "opencode",
            args: &["acp"],
            install: "npm install -g opencode-ai",
            login: "opencode auth login",
            ..Default::default()
        },
    ];
    let place = |program: &str| {
        let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        folders.iter().map(|d| d.join(&name)).find(|p| runs(p))
    };
    known
        .into_iter()
        .map(|a| AgentKind {
            path: place(a.program),
            ..a
        })
        .collect()
}
fn runs(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    p.is_file()
}
/// The search path, and the folders where package managers put programs: an app started from the Finder or a
/// desktop menu does not get the search path of the user's shell.
pub(crate) fn folders() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut out: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let mut add = |p: PathBuf| {
        if !out.contains(&p) && p.is_dir() {
            out.push(p);
        }
    };
    if let Some(home) = std::env::home_dir() {
        for d in [
            ".local/bin",
            ".npm-global/bin",
            ".bun/bin",
            ".volta/bin",
            ".opencode/bin",
        ] {
            add(home.join(d));
        }
        // Every Node version has programs of its own; the newest comes first.
        let places = [
            (".nvm/versions/node", "bin"),
            (".local/share/fnm/node-versions", "installation/bin"),
            (
                "Library/Application Support/fnm/node-versions",
                "installation/bin",
            ),
            (".local/share/mise/installs/node", "bin"),
        ];
        let number = |p: &PathBuf| -> Vec<u32> {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let parts = name.trim_start_matches('v').split('.');
            parts.filter_map(|n| n.parse().ok()).collect()
        };
        for (place, bin) in places {
            let all = std::fs::read_dir(home.join(place));
            let all = all.into_iter().flatten().flatten();
            let mut all: Vec<PathBuf> = all.map(|e| e.path()).collect();
            all.sort_by_key(|p| std::cmp::Reverse(number(p)));
            all.into_iter().for_each(|p| add(p.join(bin)));
        }
    }
    add("/opt/homebrew/bin".into());
    add("/usr/local/bin".into());
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn finds_only_programs_that_can_run() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cc-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, mode) in [("codex-acp", 0o755), ("opencode", 0o644)] {
            std::fs::write(dir.join(name), "").unwrap();
            let p = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(dir.join(name), p).unwrap();
        }
        let found = find(&[dir.join("no"), dir.clone()]);
        let there: Vec<_> = found.iter().filter(|a| a.path.is_some()).collect();
        assert_eq!((there.len(), there[0].name), (1, "ChatGPT (Codex)"));
        assert!(
            found
                .iter()
                .all(|a| !a.install.is_empty() && !a.login.is_empty())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
