//! Example projects inside the program. They use only its own parts, so they need no library.
use std::path::Path;

pub struct Example {
    pub icon: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    /// The workspace that shows it best.
    pub workspace: usize,
    /// The files of the project: path to content.
    files: &'static str,
}
pub const ALL: [Example; 3] = [
    Example {
        icon: "sheet",
        title: "LED blinker",
        detail: "Two transistors that switch each other. Press Run in Simulate.",
        workspace: 0,
        files: include_str!("examples/blinker.json"),
    },
    Example {
        icon: "plot",
        title: "Op-amp filter",
        detail: "A second-order low-pass at 1 kHz with its frequency response.",
        workspace: 0,
        files: include_str!("examples/filter.json"),
    },
    Example {
        icon: "board",
        title: "Blinker board",
        detail: "The blinker as a finished two-layer board, ready to export.",
        workspace: 1,
        files: include_str!("examples/board.json"),
    },
];
impl Example {
    /// Writes the project into a new folder.
    pub fn unpack(&self, dir: &Path) -> Result<(), String> {
        let files: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(self.files).map_err(|e| e.to_string())?;
        for (name, content) in files {
            let path = dir.join(name);
            let folder = path.parent().unwrap_or(dir);
            let done = std::fs::create_dir_all(folder)
                .and_then(|()| std::fs::write(&path, content.to_string()));
            done.map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
