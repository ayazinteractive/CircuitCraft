//! The application shell.
pub mod chat;
pub mod pcb;
pub mod schematic;
pub mod shell;
pub mod simulate;
pub mod state;
pub fn run() -> Result<(), String> {
    shell::run()
}
