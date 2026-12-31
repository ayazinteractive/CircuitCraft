//! The file dialogs of the operating system.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// A project of ours or of KiCad.
    Project,
    /// The new folder of a project.
    SaveAs,
    Folder,
    /// A file of this kind with one of these extensions.
    File(&'static str, &'static [&'static str]),
}
/// Asks for a path, starting in the folder. `None` if the user cancels.
pub type Picker = fn(Pick, &Path) -> Option<PathBuf>;

pub fn native(pick: Pick, start: &Path) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_directory(start);
    match pick {
        Pick::Project => dialog
            .set_title("Open project")
            .add_filter(
                "Projects",
                &["ccraft", "kicad_pro", "kicad_sch", "kicad_pcb"],
            )
            .pick_file(),
        Pick::SaveAs => dialog
            .set_title("Save project")
            .set_file_name("Project")
            .save_file(),
        Pick::Folder => dialog.pick_folder(),
        Pick::File(kind, extensions) => dialog.add_filter(kind, extensions).pick_file(),
    }
}
