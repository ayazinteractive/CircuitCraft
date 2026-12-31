// Without this Windows opens a console beside the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// `circuitcraft [project folder, project.ccraft or KiCad file]`
fn main() -> Result<(), String> {
    let first = std::env::args_os().nth(1);
    if first.as_ref().is_some_and(|a| a == "--version") {
        println!("CircuitCraft {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    cc_app::run(first.map(Into::into))
}
