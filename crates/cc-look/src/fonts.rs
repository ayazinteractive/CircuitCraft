//! The interface font: the system's own when it can be read, otherwise the egui default. No font is bundled.
use crate::Tokens;
use egui::epaint::text::{FontTweak, VariationCoords};
use egui::{Context, FontData, FontDefinitions, FontFamily, FontId};
use std::sync::Arc;

const MEDIUM: &str = "cc_medium";
const SEMIBOLD: &str = "cc_semibold";
/// Regular, medium, semibold and monospace files, best first. A variable font gives every weight from one file.
const FILES: [[&str; 4]; 5] = [
    [
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNSMono.ttf",
    ],
    [
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/seguisb.ttf",
        "C:/Windows/Fonts/seguisb.ttf",
        "C:/Windows/Fonts/consola.ttf",
    ],
    [
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
    ],
    [
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Medium.ttf",
        "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
        "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
    ],
    [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ],
];

/// The files that fontconfig gives for the interface font of a Linux desktop, whatever its distribution calls them.
fn configured() -> Option<[String; 4]> {
    let ask = |pattern: &str| {
        let mut ask = std::process::Command::new("fc-match");
        let out = ask
            .args(["-f", "%{file}|%{index}", pattern])
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        // One file of a collection or a named instance needs more than its path.
        let (file, index) = text.split_once('|')?;
        (index == "0" && !file.is_empty()).then(|| file.to_string())
    };
    let sans = |weight: &str| ask(&format!("system-ui,sans-serif:weight={weight}"));
    Some([sans("80")?, sans("100")?, sans("180")?, ask("monospace")?])
}
/// Loads the system font for all of `ctx`. Without one, medium and semibold look like the regular weight.
pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let linux = cfg!(target_os = "linux").then(configured).flatten();
    let windows = std::env::var("WINDIR").ok().filter(|_| cfg!(windows));
    let own = |f: &[&str; 4]| {
        f.map(|p| match (&windows, p.strip_prefix("C:/Windows/")) {
            (Some(dir), Some(rest)) => format!("{dir}/{rest}"),
            _ => p.to_string(),
        })
    };
    let faces = linux.into_iter().chain(FILES.iter().map(own));
    let faces = faces.into_iter().find_map(|f| {
        let blob = |p: &str| Some(Arc::new(std::fs::read(p).ok()?));
        let regular = blob(&f[0])?;
        let again = |p: &str| (p == f[0]).then(|| regular.clone()).or_else(|| blob(p));
        let others = [&f[1], &f[2], &f[3]].map(|p| again(p));
        Some((regular, others))
    });
    let mut families = vec![
        (FontFamily::Proportional, None, 400.0),
        (FontFamily::Name(MEDIUM.into()), None, 510.0),
        (FontFamily::Name(SEMIBOLD.into()), None, 600.0),
        (FontFamily::Monospace, None, 400.0),
    ];
    if let Some((regular, others)) = faces {
        let all = [Some(regular)].into_iter().chain(others);
        for (family, face) in families.iter_mut().zip(all) {
            family.1 = face;
        }
    }
    let fallback = |f: &FontFamily, d: &FontDefinitions| {
        let base = match f {
            FontFamily::Monospace => FontFamily::Monospace,
            _ => FontFamily::Proportional,
        };
        d.families.get(&base).cloned().unwrap_or_default()
    };
    let plain: Vec<_> = families.iter().map(|f| fallback(&f.0, &fonts)).collect();
    for (n, ((family, face, weight), mut names)) in families.into_iter().zip(plain).enumerate() {
        if let Some(blob) = face {
            let mut data = FontData::from_blob(blob, 0);
            // An unreadable file has no axes; a static font needs no coordinates.
            if data.variation_axes().iter().any(|a| a.tag == *b"wght") {
                data = data.tweak(FontTweak {
                    coords: VariationCoords::new([(b"wght", weight)]),
                    ..Default::default()
                });
            }
            let name = format!("cc_system_{n}");
            fonts.font_data.insert(name.clone(), Arc::new(data));
            names.insert(0, name);
        }
        fonts.families.insert(family, names);
    }
    ctx.set_fonts(fonts);
}
fn weight(ctx: &Context, name: &'static str, size: f32) -> FontId {
    let family = FontFamily::Name(name.into());
    // Before `install`, and in tests without it, there is only the regular weight.
    let known = ctx.fonts(|f| f.definitions().families.contains_key(&family));
    FontId::new(
        size,
        if known {
            family
        } else {
            FontFamily::Proportional
        },
    )
}
pub fn body() -> FontId {
    FontId::proportional(Tokens::BODY)
}
/// Numbers and net names.
pub fn mono() -> FontId {
    FontId::monospace(Tokens::BODY)
}
/// Selected tabs and labels on buttons.
pub fn medium(ctx: &Context, size: f32) -> FontId {
    weight(ctx, MEDIUM, size)
}
/// Titles.
pub fn semibold(ctx: &Context, size: f32) -> FontId {
    weight(ctx, SEMIBOLD, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weights_are_really_different_where_the_system_font_has_them() {
        let ctx = Context::default();
        let widths = |ctx: &Context| {
            let mut out = [0.0; 3];
            ctx.run_ui(egui::RawInput::default(), |ui| {
                let ids = [
                    FontId::proportional(13.0),
                    medium(ui.ctx(), 13.0),
                    semibold(ui.ctx(), 13.0),
                ];
                out = ids.map(|id| {
                    let p = ui.painter();
                    let g = p.layout_no_wrap("Schematic Hamburg".into(), id, egui::Color32::RED);
                    g.size().x
                });
            })
            .textures_delta
            .clear();
            out
        };
        // Without the system font nothing breaks.
        let [a, b, c] = widths(&ctx);
        assert_eq!((a, a), (b, c));
        install(&ctx);
        let [a, b, c] = widths(&ctx);
        if std::path::Path::new(FILES[0][0]).exists() {
            assert!(a < b && b < c, "{a} {b} {c}");
        } else {
            println!("no San Francisco on this system; weights not checked");
        }
    }
}
