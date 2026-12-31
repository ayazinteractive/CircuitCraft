use egui::Color32;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    pub app_bar: Color32,
    pub toolbar: Color32,
    pub panel: Color32,
    pub panel_header: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub control_fill: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub success: Color32,
    pub canvas: Color32,
    pub grid: Color32,
    pub grid_major: Color32,
}
const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
impl Tokens {
    pub const CONTROL: f32 = 28.0;
    pub const HEADER: f32 = 40.0;
    pub const FOOTER: f32 = 48.0;
    pub const LABEL: f32 = 70.0;
    pub const RADIUS: u8 = 6;
    pub const RADIUS_LG: u8 = 8;
    pub const GAP: f32 = 8.0;
    pub const BODY: f32 = 12.0;
    pub const BUTTON: f32 = 13.0;
    pub const HEADING: f32 = 14.0;
    pub const fn dark() -> Self {
        Tokens {
            dark: true,
            app_bar: c(28, 31, 38),
            toolbar: c(39, 43, 52),
            panel: c(39, 43, 52),
            panel_header: c(47, 52, 62),
            border: c(63, 69, 82),
            text: c(222, 226, 232),
            text_dim: c(148, 155, 168),
            accent: c(58, 136, 238),
            accent_soft: c(42, 70, 110),
            on_accent: c(255, 255, 255),
            control_fill: c(28, 31, 38),
            warning: c(236, 170, 70),
            error: c(240, 100, 96),
            success: c(90, 190, 120),
            canvas: c(46, 52, 64),
            grid: c(59, 65, 76),
            grid_major: c(73, 79, 90),
        }
    }
    pub const fn light() -> Self {
        Tokens {
            dark: false,
            app_bar: c(52, 56, 64),
            toolbar: c(246, 247, 249),
            panel: c(250, 251, 252),
            panel_header: c(236, 238, 242),
            border: c(208, 212, 220),
            text: c(38, 42, 50),
            text_dim: c(100, 106, 118),
            accent: c(38, 120, 218),
            accent_soft: c(214, 230, 250),
            on_accent: c(255, 255, 255),
            control_fill: c(255, 255, 255),
            warning: c(150, 90, 0),
            error: c(161, 52, 44),
            success: c(39, 107, 44),
            canvas: c(238, 241, 245),
            grid: c(222, 226, 233),
            grid_major: c(204, 210, 220),
        }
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
            (TextStyle::Small, Self::BODY - 1.0, FontFamily::Proportional),
            (TextStyle::Body, Self::BODY, FontFamily::Proportional),
            (TextStyle::Button, Self::BUTTON, FontFamily::Proportional),
            (TextStyle::Heading, Self::HEADING, FontFamily::Proportional),
            (TextStyle::Monospace, Self::BODY, FontFamily::Monospace),
        ] {
            s.text_styles.insert(style, FontId::new(size, family));
        }
        s.spacing.item_spacing = vec2(Self::GAP, Self::GAP);
        s.spacing.button_padding = vec2(10.0, 4.0);
        s.spacing.interact_size.y = Self::CONTROL;
        s.spacing.window_margin = Margin::same(12);
        s.spacing.menu_margin = Margin::same(6);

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
        v.window_fill = self.panel;
        v.window_stroke = line(self.border);
        v.window_corner_radius = CornerRadius::same(Self::RADIUS_LG);
        v.menu_corner_radius = CornerRadius::same(Self::RADIUS_LG);
        v.selection.bg_fill = self.accent_soft;
        v.selection.stroke = line(if self.dark { self.text } else { self.accent });
        v.slider_trailing_fill = true;

        let w = &mut v.widgets;
        for (state, fill, border, text) in [
            (&mut w.noninteractive, self.panel, self.border, self.text),
            (&mut w.inactive, self.control_fill, self.border, self.text),
            (&mut w.hovered, self.panel_header, self.accent, self.text),
            (&mut w.active, self.accent, self.accent, self.on_accent),
            (&mut w.open, self.panel_header, self.accent, self.text),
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
impl EdaTokens {
    pub const fn dark() -> Self {
        EdaTokens {
            wire: c(98, 205, 135),
            symbol: c(200, 206, 218),
            symbol_fill: c(52, 59, 73),
            pin: c(148, 155, 168),
            junction: c(98, 205, 135),
            net_label: c(236, 170, 70),
            selection: c(58, 136, 238),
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
            board: c(30, 34, 42),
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
    pub const fn light() -> Self {
        EdaTokens {
            wire: c(5, 127, 69),
            symbol: c(38, 42, 50),
            symbol_fill: c(250, 251, 252),
            pin: c(100, 106, 118),
            junction: c(5, 127, 69),
            net_label: c(150, 90, 0),
            selection: c(38, 120, 218),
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
                assert_eq!(v.widgets.active.bg_fill, tokens.accent);
                for name in crate::icons::names() {
                    crate::icons::paint(ui, ui.max_rect(), name, tokens.text);
                }
            });
            out.textures_delta.clear();
            assert_eq!(Tokens::get(&ctx), tokens);
        }
    }
}
