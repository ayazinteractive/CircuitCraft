//! ACP client and permission gate. No UI.
pub mod client;
pub mod gate;
pub use client::{Client, ClientEvent, PermissionOption};
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    User(String),
    Agent(String),
    Tool { title: String, status: String },
    Notice(String),
}
#[derive(Clone, Debug, PartialEq)]
pub struct AgentKind {
    pub name: &'static str,
    pub program: &'static str,
    pub args: &'static [&'static str],
}
pub fn discover() -> Vec<AgentKind> {
    let known = [
        AgentKind {
            name: "Claude",
            program: "claude-agent-acp",
            args: &[],
        },
        AgentKind {
            name: "Codex",
            program: "codex-acp",
            args: &[],
        },
        AgentKind {
            name: "OpenCode",
            program: "opencode",
            args: &["acp"],
        },
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    known
        .into_iter()
        .filter(|a| std::env::split_paths(&path).any(|d| d.join(a.program).is_file()))
        .collect()
}
