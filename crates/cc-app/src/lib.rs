//! The application shell.
pub mod board3d;
pub mod chat;
pub mod library;
pub mod parts_panel;
pub mod pcb;
pub mod pick;
mod prefs;
pub mod schematic;
pub mod shell;
pub mod simulate;
pub mod state;
pub fn run(project: Option<std::path::PathBuf>) -> Result<(), String> {
    shell::run(project)
}
