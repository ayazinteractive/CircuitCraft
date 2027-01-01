//! The application shell.
pub mod board3d;
pub mod chat;
pub mod keep;
pub mod library;
mod panel;
pub mod parts_panel;
pub mod pcb;
mod pick;
mod pointer;
pub mod prefs;
pub mod schematic;
pub mod shell;
pub mod simulate;
pub mod state;
pub fn run(project: Option<std::path::PathBuf>) -> Result<(), String> {
    shell::run(project)
}
