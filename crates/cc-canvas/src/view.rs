use cc_model::Pt;
use egui::{Pos2, Rect};
/// Converts between world (nm, y down) and screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub center: (f64, f64),
    /// pixels per nm
    pub scale: f64,
}
impl Default for View {
    fn default() -> Self {
        View {
            center: (0.0, 0.0),
            scale: 1e-5,
        }
    }
}
impl View {
    pub fn to_screen(&self, r: Rect, p: Pt) -> Pos2 {
        let c = r.center();
        Pos2::new(
            c.x + ((p.x.0 as f64 - self.center.0) * self.scale) as f32,
            c.y + ((p.y.0 as f64 - self.center.1) * self.scale) as f32,
        )
    }
    pub fn to_world(&self, r: Rect, s: Pos2) -> Pt {
        let c = r.center();
        Pt::new(
            (self.center.0 + f64::from(s.x - c.x) / self.scale).round() as i64,
            (self.center.1 + f64::from(s.y - c.y) / self.scale).round() as i64,
        )
    }
    pub fn zoom_at(&mut self, r: Rect, s: Pos2, f: f64) {
        let before = self.to_world(r, s);
        self.scale = (self.scale * f).clamp(1e-7, 1e-2);
        let after = self.to_world(r, s);
        self.center.0 += (before.x.0 - after.x.0) as f64;
        self.center.1 += (before.y.0 - after.y.0) as f64;
    }
    pub fn fit(&mut self, r: Rect, a: Pt, b: Pt) {
        let (w, h) = (
            ((b.x.0 - a.x.0) as f64).abs().max(1e6),
            ((b.y.0 - a.y.0) as f64).abs().max(1e6),
        );
        self.scale = (f64::from(r.width()) * 0.7 / w)
            .min(f64::from(r.height()) * 0.7 / h)
            .clamp(1e-7, 1e-2);
        self.center = ((a.x.0 + b.x.0) as f64 / 2.0, (a.y.0 + b.y.0) as f64 / 2.0);
    }
    /// Zooms with the mouse wheel or pinch, pans with the middle button.
    pub fn navigate(&mut self, ui: &egui::Ui, resp: &egui::Response) {
        if let Some(p) = resp.hover_pos() {
            let (z, s) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
            if z != 1.0 {
                self.zoom_at(resp.rect, p, f64::from(z));
            } else if s != egui::Vec2::ZERO {
                self.zoom_at(resp.rect, p, f64::from((s.y * 0.004).exp()));
            }
        }
        if resp.dragged_by(egui::PointerButton::Middle) {
            let d = resp.drag_delta();
            self.center.0 -= f64::from(d.x) / self.scale;
            self.center.1 -= f64::from(d.y) / self.scale;
        }
    }
}
