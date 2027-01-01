use egui::Color32;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
/// The colors of the interface around the drawing. Surfaces from back to front: `app_bar` is the ground, `panel` a dock
/// on it, `group` a card in a dock, `control_fill` a field in a card; `raised` floats above them. `hover`, `pressed` and
/// `accent_soft` lie on any of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    pub app_bar: Color32,
    pub toolbar: Color32,
    pub panel: Color32,
    pub panel_header: Color32,
    /// A card that holds rows which belong together.
    pub group: Color32,
    /// The groove of a row of choices, and the chosen one in it.
    pub track: Color32,
    pub pill: Color32,
    /// Menus, dialogs, notices.
    pub raised: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    /// Lines between surfaces.
    pub border: Color32,
    /// The edge of a field or checkbox, strong enough to find it by.
    pub control_border: Color32,
    /// The quiet edge of a text field or dropdown at rest; its fill and label already set it apart.
    pub field_border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    /// Text and icons of something that cannot be used now.
    pub disabled: Color32,
    /// Icons, selection marks and the focus ring.
    pub accent: Color32,
    /// The main action; `on_accent` is readable on it.
    pub accent_fill: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub control_fill: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub success: Color32,
    /// The assistant's pointer: a violet that nothing else here has. White is readable on it.
    pub agent: Color32,
    pub canvas: Color32,
    pub grid: Color32,
    pub grid_major: Color32,
}
const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
const fn h(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
impl Tokens {
    pub const CONTROL: f32 = 28.0;
    pub const HEADER: f32 = 40.0;
    /// Height of a row in a list.
    pub const ROW: f32 = 24.0;
    /// Height of a row in a menu.
    pub const MENU_ROW: f32 = 26.0;
    /// Width of the label column in a property row.
    pub const LABEL: f32 = 88.0;
    pub const RADIUS: u8 = 8;
    pub const RADIUS_LG: u8 = 12;
    pub const GAP: f32 = 8.0;
    /// Space between two surfaces, and between a dock and the cards in it.
    pub const GUTTER: f32 = 8.0;
    /// Space between the edge of a surface and its text.
    pub const PAD: f32 = 12.0;
    pub const ICON: f32 = 16.0;
    pub const SMALL: f32 = 11.5;
    pub const BODY: f32 = 13.0;
    pub const BUTTON: f32 = 13.0;
    pub const HEADING: f32 = 14.0;
    /// The title of a whole page.
    pub const TITLE: f32 = 26.0;
    pub const fn dark() -> Self {
        Tokens {
            dark: true,
            app_bar: h(0x17181b),
            toolbar: h(0x17181b),
            panel: h(0x1e2024),
            panel_header: h(0x2a2d32),
            group: h(0x25272c),
            track: h(0x25272c),
            pill: h(0x3a3e46),
            raised: h(0x2a2d32),
            hover: h(0x2f3239),
            pressed: h(0x3a3e46),
            border: h(0x33363d),
            control_border: h(0x777b85),
            field_border: h(0x3c4048),
            text: h(0xe6e7ea),
            text_dim: h(0xa8acb6),
            disabled: h(0x6b6f79),
            accent: h(0x5a94f6),
            accent_fill: h(0x3470e6),
            accent_soft: h(0x21314d),
            on_accent: h(0xffffff),
            control_fill: h(0x191b1e),
            warning: h(0xe2a94c),
            error: h(0xf58a84),
            success: h(0x5dbb7d),
            agent: h(0x7c3aed),
            canvas: h(0x111214),
            grid: h(0x25272c),
            grid_major: h(0x363940),
        }
    }
    pub const fn light() -> Self {
        Tokens {
            dark: false,
            app_bar: h(0xebedf1),
            toolbar: h(0xebedf1),
            panel: h(0xf7f8fa),
            panel_header: h(0xeff1f4),
            group: h(0xffffff),
            track: h(0xdfe3e9),
            pill: h(0xffffff),
            raised: h(0xffffff),
            hover: h(0xe3e7ed),
            pressed: h(0xd5dae2),
            border: h(0xdde0e6),
            control_border: h(0x7f8590),
            field_border: h(0xdadee5),
            text: h(0x1e2126),
            text_dim: h(0x59606b),
            disabled: h(0x979ca6),
            accent: h(0x2563dc),
            accent_fill: h(0x2563dc),
            accent_soft: h(0xdfe9fd),
            on_accent: h(0xffffff),
            control_fill: h(0xf4f5f8),
            warning: h(0x875200),
            error: h(0xb3322b),
            success: h(0x23703a),
            agent: h(0x7c3aed),
            canvas: h(0xffffff),
            grid: h(0xe6e8ec),
            grid_major: h(0xd2d6dc),
        }
    }
    /// Rows of a menu lie close together, like those of a dropdown. Call it first in every menu.
    pub fn menu(ui: &mut egui::Ui) {
        let s = ui.spacing_mut();
        s.item_spacing.y = 0.0;
        s.interact_size.y = Self::MENU_ROW;
        s.button_padding.x = Self::GAP;
    }
    /// The active theme, set by `apply`; dark if it was never set.
    pub fn get(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp(egui::Id::unique("cc_tokens")))
            .unwrap_or(Self::dark())
    }
    /// Stores the tokens and builds the egui style (visuals, spacing, text) from them.
    pub fn apply(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_tokens"), self));
        let theme = if self.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_theme(theme);
        ctx.style_mut_of(theme, |s| self.style(s));
    }
    fn style(self, s: &mut egui::Style) {
        use egui::{CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, vec2};
        let line = |color| Stroke::new(1.0, color);
        for (style, size, family) in [
            (TextStyle::Small, Self::SMALL, FontFamily::Proportional),
            (TextStyle::Body, Self::BODY, FontFamily::Proportional),
            (TextStyle::Button, Self::BUTTON, FontFamily::Proportional),
            (TextStyle::Heading, Self::HEADING, FontFamily::Proportional),
            (TextStyle::Monospace, Self::BODY, FontFamily::Monospace),
        ] {
            s.text_styles.insert(style, FontId::new(size, family));
        }
        s.spacing.item_spacing = vec2(Self::GAP, Self::GAP);
        s.spacing.button_padding = vec2(12.0, 5.0);
        s.spacing.interact_size.y = Self::CONTROL;
        s.spacing.window_margin = Margin::same(12);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.spacing.tooltip_width = 320.0;

        let v = &mut s.visuals;
        v.dark_mode = self.dark;
        v.weak_text_color = Some(self.text_dim);
        v.hyperlink_color = self.accent;
        v.faint_bg_color = self.panel_header;
        v.extreme_bg_color = self.control_fill;
        v.text_edit_bg_color = Some(self.control_fill);
        v.code.bg_color = self.panel_header;
        v.warn_fg_color = self.warning;
        v.error_fg_color = self.error;
        v.panel_fill = self.panel;
        v.window_fill = self.raised;
        v.window_stroke = line(self.border);
        v.window_corner_radius = CornerRadius::same(Self::RADIUS_LG);
        v.menu_corner_radius = CornerRadius::same(Self::RADIUS_LG);
        let shadow = egui::Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: egui::Color32::from_black_alpha(if self.dark { 120 } else { 40 }),
        };
        (v.window_shadow, v.popup_shadow) = (shadow, shadow);
        v.selection.bg_fill = self.accent_soft;
        v.selection.stroke = line(self.accent);
        v.slider_trailing_fill = true;

        let w = &mut v.widgets;
        for (state, fill, border, text) in [
            (&mut w.noninteractive, self.panel, self.border, self.text),
            (&mut w.inactive, self.control_fill, self.border, self.text),
            (&mut w.hovered, self.hover, self.control_border, self.text),
            (&mut w.active, self.pressed, self.control_border, self.text),
            (&mut w.open, self.hover, self.control_border, self.text),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = line(border);
            state.fg_stroke = line(text);
            state.corner_radius = CornerRadius::same(Self::RADIUS);
            state.expansion = 0.0;
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdaTokens {
    pub wire: Color32,
    pub symbol: Color32,
    pub symbol_fill: Color32,
    pub pin: Color32,
    pub junction: Color32,
    pub net_label: Color32,
    pub selection: Color32,
    pub ratsnest: Color32,
    pub f_cu: Color32,
    pub b_cu: Color32,
    pub inner: [Color32; 6],
    pub silk: Color32,
    pub mask: Color32,
    pub edge: Color32,
    pub pad: Color32,
    pub via: Color32,
    pub board: Color32,
    pub drc: Color32,
    pub plot: [Color32; 8],
}
/// The colors of the layers are ones that people with a color vision deficiency can tell apart.
static SAFE: AtomicBool = AtomicBool::new(false);
impl EdaTokens {
    /// Chooses the layer colors for the whole program; `dark` and `light` follow.
    pub fn set_safe(on: bool) {
        SAFE.store(on, Relaxed);
    }
    pub fn dark() -> Self {
        Self::plain_dark().layers(SAFE.load(Relaxed))
    }
    pub fn light() -> Self {
        Self::plain_light().layers(SAFE.load(Relaxed))
    }
    /// After the palette of Okabe and Ito; darker on white.
    fn layers(self, safe: bool) -> Self {
        if !safe {
            return self;
        }
        let shade = |x: Color32| {
            if self.board == Self::plain_dark().board {
                return x;
            }
            x.lerp_to_gamma(Color32::BLACK, 0.35)
        };
        EdaTokens {
            f_cu: shade(c(230, 100, 10)),
            b_cu: shade(c(86, 180, 233)),
            inner: [
                c(240, 228, 66),
                c(0, 158, 115),
                c(204, 121, 167),
                c(120, 120, 255),
                c(255, 190, 150),
                c(150, 220, 200),
            ]
            .map(shade),
            ..self
        }
    }
    const fn plain_dark() -> Self {
        EdaTokens {
            wire: c(98, 205, 135),
            symbol: c(200, 206, 218),
            symbol_fill: c(31, 34, 40),
            pin: c(148, 155, 168),
            junction: c(98, 205, 135),
            net_label: c(236, 170, 70),
            selection: h(0x3b82f0),
            ratsnest: c(200, 206, 218),
            f_cu: c(214, 84, 76),
            b_cu: c(82, 140, 226),
            inner: [
                c(200, 170, 70),
                c(80, 180, 160),
                c(180, 110, 200),
                c(130, 180, 80),
                c(220, 130, 80),
                c(110, 170, 210),
            ],
            silk: c(230, 230, 220),
            mask: c(60, 140, 90),
            edge: c(236, 200, 80),
            pad: c(214, 170, 90),
            via: c(190, 190, 190),
            board: c(20, 21, 24),
            drc: c(255, 90, 200),
            plot: [
                c(58, 136, 238),
                c(236, 170, 70),
                c(98, 205, 135),
                c(240, 100, 96),
                c(180, 130, 230),
                c(80, 200, 200),
                c(230, 130, 180),
                c(200, 200, 110),
            ],
        }
    }
    const fn plain_light() -> Self {
        EdaTokens {
            wire: c(5, 127, 69),
            symbol: c(38, 42, 50),
            symbol_fill: c(246, 247, 249),
            pin: c(100, 106, 118),
            junction: c(5, 127, 69),
            net_label: c(150, 90, 0),
            selection: h(0x1f66d8),
            ratsnest: c(90, 96, 108),
            f_cu: c(190, 50, 45),
            b_cu: c(30, 90, 190),
            inner: [
                c(140, 110, 0),
                c(0, 120, 105),
                c(130, 50, 160),
                c(75, 120, 20),
                c(170, 80, 20),
                c(40, 110, 150),
            ],
            silk: c(90, 90, 80),
            mask: c(30, 110, 60),
            edge: c(140, 105, 0),
            pad: c(150, 105, 20),
            via: c(100, 100, 100),
            board: c(255, 255, 255),
            drc: c(190, 0, 130),
            plot: [
                c(38, 120, 218),
                c(160, 95, 0),
                c(5, 127, 69),
                c(190, 50, 45),
                c(120, 65, 175),
                c(0, 120, 120),
                c(175, 50, 115),
                c(110, 105, 0),
            ],
        }
    }
    pub fn get(ctx: &egui::Context) -> Self {
        if Tokens::get(ctx).dark {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_sets_the_active_style() {
        let ctx = egui::Context::default();
        for tokens in [Tokens::light(), Tokens::dark()] {
            tokens.apply(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let v = ui.visuals();
                assert_eq!(v.dark_mode, tokens.dark);
                assert_eq!(v.panel_fill, tokens.panel);
                assert_eq!(v.widgets.active.bg_fill, tokens.pressed);
                for name in crate::icons::names() {
                    crate::icons::paint(ui, ui.max_rect(), name, tokens.text);
                }
            });
            out.textures_delta.clear();
            assert_eq!(Tokens::get(&ctx), tokens);
        }
    }

    /// WCAG contrast ratio.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        (l(a) / l(b)).max(l(b) / l(a))
    }
    #[test]
    fn text_and_edges_are_readable_on_every_surface() {
        for t in [Tokens::dark(), Tokens::light()] {
            let still = [
                t.app_bar,
                t.toolbar,
                t.panel,
                t.panel_header,
                t.group,
                t.raised,
            ];
            let all = [
                &still[..],
                &[t.control_fill, t.hover, t.track, t.accent_soft],
            ]
            .concat();
            for s in all {
                for ink in [t.text, t.text_dim, t.warning, t.error, t.success] {
                    assert!(contrast(ink, s) >= 4.5, "{ink:?} on {s:?}");
                }
                assert!(contrast(t.accent, s) >= 3.0, "accent on {s:?}");
            }
            for s in still {
                assert!(contrast(t.control_border, s) >= 3.0, "edge on {s:?}");
            }
            assert!(contrast(t.text, t.pressed) >= 4.5 && contrast(t.accent, t.pressed) >= 3.0);
            assert!(contrast(t.on_accent, t.accent_fill) >= 4.5);
            // Quiet, but visible: off is not on, and a line is not a gap.
            assert!(contrast(t.disabled, t.panel) >= 2.0 && contrast(t.border, t.panel) >= 1.2);
        }
    }
    /// What an eye without the red or the green receptor sees (Viénot, Brettel and Mollon 1999).
    fn seen(x: Color32, red: bool) -> [f32; 3] {
        let [r, g, b, _] = egui::Rgba::from(x).to_array();
        let y = if red {
            0.1124 * r + 0.8876 * g
        } else {
            0.2927 * r + 0.7073 * g
        };
        let z = if red {
            0.004 * (r - g) + b
        } else {
            0.0223 * (g - r) + b
        };
        [y, y, z].map(|v| v.max(0.0).powf(1.0 / 2.2))
    }
    #[test]
    fn safe_layers_differ_for_every_eye() {
        for e in [EdaTokens::plain_dark(), EdaTokens::plain_light()] {
            let least = |e: &EdaTokens| {
                let all = [e.f_cu, e.b_cu, e.inner[0], e.inner[1]];
                let mut least = f32::MAX;
                for (i, a) in all.iter().enumerate() {
                    for b in &all[..i] {
                        for red in [false, true] {
                            let (a, b) = (seen(*a, red), seen(*b, red));
                            let d = a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>();
                            least = least.min(d.sqrt());
                        }
                    }
                }
                least
            };
            let safe = e.layers(true);
            assert!(
                least(&safe) > 0.18 && least(&safe) > least(&e),
                "{} {}",
                least(&safe),
                least(&e)
            );
            for ink in [safe.f_cu, safe.b_cu, safe.inner[0], safe.inner[1]] {
                assert!(contrast(ink, e.board) >= 3.0, "{ink:?}");
            }
        }
    }
    #[test]
    fn drawing_colors_are_visible_on_the_canvas() {
        for (t, e) in [
            (Tokens::dark(), EdaTokens::dark()),
            (Tokens::light(), EdaTokens::light()),
        ] {
            for ink in [e.wire, e.symbol, e.pin, e.net_label, e.selection] {
                assert!(contrast(ink, t.canvas) >= 3.0, "{ink:?}");
                assert!(contrast(ink, e.symbol_fill) >= 3.0, "{ink:?} on a symbol");
            }
        }
        // The board is drawn on the dark canvas in both themes.
        let e = EdaTokens::dark();
        for ink in [e.f_cu, e.b_cu, e.silk, e.edge, e.pad, e.via, e.drc] {
            assert!(contrast(ink, e.board) >= 3.0, "{ink:?} on the board");
        }
    }
}
