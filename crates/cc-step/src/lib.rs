//! 3D bodies of parts: reads STEP files (ISO 10303-21) as colored triangles, and writes a board with its parts.
mod board;
#[cfg(test)]
mod board_tests;
mod curve;
mod face;
mod mesh;
mod part21;
mod product;
mod region;
mod surface;
#[cfg(test)]
mod tests;
mod vec;
mod write;
pub use board::{Export, Missing, Options, export, placement};
use std::path::Path;

/// Larger files are not read.
const BYTES: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    /// Corners in millimetres, counter-clockwise from outside.
    pub at: [[f32; 3]; 3],
    /// The direction of the surface at each corner, 127 long. Faces that meet in an edge differ there.
    pub normal: [[i8; 3]; 3],
    /// sRGB.
    pub color: [u8; 3],
}
/// Reads a file; `tolerance` is the largest distance between a curve and its chords, in millimetres.
/// A body with a missing face is an error, not a body with a hole.
pub fn read(path: &Path, tolerance: f64) -> Result<Vec<Triangle>, String> {
    let body = load(path, tolerance)?;
    match body.failed.into_iter().find(|f| f != face::CROSSED) {
        Some(why) => Err(format!("{}: {why}", path.display())),
        None => Ok(body.tris),
    }
}
fn load(path: &Path, tolerance: f64) -> Result<product::Loaded, String> {
    parse(&bytes(path)?, tolerance)
}
fn bytes(path: &Path) -> Result<Vec<u8>, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if std::fs::metadata(path).map_err(fail)?.len() > BYTES {
        return Err(format!("{} is too large", path.display()));
    }
    std::fs::read(path).map_err(fail)
}
fn parse(text: &[u8], tolerance: f64) -> Result<product::Loaded, String> {
    let first = product::load(text, tolerance.max(1e-4))?;
    let crossed = |l: &product::Loaded| l.failed.iter().any(|f| f == face::CROSSED);
    // Chords of a thin ring cross each other; finer ones do not. Large bodies would grow too much.
    if crossed(&first) && first.tris.len() < 100_000 {
        for k in [4.0, 16.0] {
            let finer = product::load(text, (tolerance / k).max(1e-4))?;
            if !crossed(&finer) {
                return Ok(finer);
            }
        }
    }
    Ok(first)
}
