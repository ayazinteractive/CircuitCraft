//! Writes the application icon in every size: `cargo run -p cc-app --example icon -- packaging/icon`
use eframe::icon_data::IconDataExt as _;
use std::path::Path;

fn png(side: u16) -> Result<Vec<u8>, String> {
    egui::IconData {
        rgba: cc_look::app_icon::rgba(side),
        width: side.into(),
        height: side.into(),
    }
    .to_png_bytes()
}
/// A Windows icon that holds these PNG files.
fn ico(sizes: &[u16]) -> Result<Vec<u8>, String> {
    let count = u16::try_from(sizes.len()).map_err(|e| e.to_string())?;
    let mut head = [0_u16, 1, count].map(u16::to_le_bytes).concat();
    let mut body = Vec::new();
    for side in sizes {
        let image = png(*side)?;
        let size = u32::try_from(image.len()).map_err(|e| e.to_string())?;
        let at = u32::try_from(6 + 16 * sizes.len() + body.len()).map_err(|e| e.to_string())?;
        // 256 is written as 0.
        let side = u8::try_from(*side).unwrap_or(0);
        head.extend([side, side, 0, 0, 1, 0, 32, 0]);
        head.extend([size, at].map(u32::to_le_bytes).concat());
        body.extend(image);
    }
    Ok([head, body].concat())
}
fn main() -> Result<(), String> {
    let dir = std::env::args().nth(1).ok_or("usage: icon <folder>")?;
    let write = |name: String, bytes: Vec<u8>| {
        std::fs::write(Path::new(&dir).join(name), bytes).map_err(|e| e.to_string())
    };
    for side in [16, 32, 48, 64, 128, 256, 512, 1024] {
        write(format!("{side}.png"), png(side)?)?;
    }
    write("circuitcraft.ico".into(), ico(&[16, 32, 48, 256])?)
}
