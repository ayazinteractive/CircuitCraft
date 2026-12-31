//! The look tool: the engine's SVG as a PNG image.
use crate::{Outcome, compact, invalid};
use cc_engine::CommandError;
use resvg::{tiny_skia, usvg};
use serde_json::{Value, json};

pub const SIZE: u64 = 1200;

/// Splits the tool's arguments into those of `view.svg` and the longer side of the image in pixels.
pub fn split(args: &Value) -> Outcome<(Value, u64)> {
    let mut args = args.clone();
    let size = match args.as_object_mut().and_then(|a| a.remove("size")) {
        None => SIZE,
        Some(v) => {
            let ok = v.as_u64().filter(|n| (200..=2000).contains(n));
            ok.ok_or_else(|| invalid("size", "Use 200 to 2000 pixels"))?
        }
    };
    Ok((args, size))
}
/// The PNG in base64 and the text that goes with it.
pub fn image(v: &Value, size: u64) -> Outcome<(String, Value)> {
    let fault = |why: &str| CommandError {
        code: "failed".into(),
        message: format!("The picture could not be drawn: {why}"),
        field: None,
    };
    let svg = v["svg"].as_str().ok_or_else(|| fault("no drawing"))?;
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default());
    let tree = tree.map_err(|e| fault(&e.to_string()))?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = size as f32 / w.max(h);
    let px = |v: f32| (v * scale).round().clamp(1.0, 2000.0) as u32;
    let mut map = tiny_skia::Pixmap::new(px(w), px(h)).ok_or_else(|| fault("no memory"))?;
    let to = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, to, &mut map.as_mut());
    let png = map.encode_png().map_err(|e| fault(&e.to_string()))?;
    let text = json!({"marks": v["marks"], "notes": v["notes"],
        "ruler": "Numbers along the edges are millimeters, y down; region takes nm"});
    Ok((base64(&png), compact::mark(text)))
}
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            let six = (n >> (18 - 6 * i)) & 63;
            out.push(if i <= c.len() {
                char::from(ABC[six as usize])
            } else {
                '='
            });
        }
    }
    out
}
#[cfg(test)]
mod tests {
    #[test]
    fn base64_pads() {
        let all = ["", "f", "fo", "foo", "foob"].map(|s| super::base64(s.as_bytes()));
        assert_eq!(all, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }
}
