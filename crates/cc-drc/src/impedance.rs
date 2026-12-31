//! Track impedance from the layer stack, with published closed-form formulas. Lengths are ratios, results ohms.
//!
//! The neighbouring copper layers count as solid planes; solder mask and losses are left out.
use cc_model::*;
use std::f64::consts::PI;

/// Free-space wave impedance.
const ETA: f64 = 376.730_313;

/// What surrounds a track on one layer. Lengths in nm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub er: f64,
    /// Distance to the plane; on inner layers to the one above.
    pub h: f64,
    /// Inner layers: distance to the plane below.
    pub below: Option<f64>,
    /// Copper thickness.
    pub t: f64,
}
impl Line {
    pub fn new(b: &Board, layer: LayerId) -> Result<Line, String> {
        let used = |l: &&Layer| matches!(l.kind, LayerKind::Copper | LayerKind::Dielectric);
        let stack: Vec<&Layer> = b.layers.iter().filter(used).collect();
        let i = stack
            .iter()
            .position(|l| l.id == layer && l.kind == LayerKind::Copper)
            .ok_or("Not a copper layer of this board")?;
        // Dielectrics up to the next copper: thickness, and thickness over permittivity.
        let gap = |layers: &mut dyn Iterator<Item = &&Layer>| {
            let (mut h, mut c) = (0.0, 0.0);
            for l in layers {
                if l.kind == LayerKind::Copper {
                    return (h > 0.0).then_some((h, c));
                }
                h += l.thickness.0 as f64;
                c += l.thickness.0 as f64 / l.epsilon_r.unwrap_or(4.5).max(1.0);
            }
            None
        };
        let up = gap(&mut stack[..i].iter().rev());
        let down = gap(&mut stack[i + 1..].iter());
        let t = stack[i].thickness.0.max(0) as f64;
        let has_copper = |s: &[&Layer]| s.iter().any(|l| l.kind == LayerKind::Copper);
        if (up.is_none() && has_copper(&stack[..i]))
            || (down.is_none() && has_copper(&stack[i + 1..]))
        {
            return Err(
                "The layer stack has no dielectric next to this layer; set it with board.stackup"
                    .into(),
            );
        }
        match (up, down) {
            // Each side weighs in with its capacitance.
            (Some((h, c)), Some((below, d))) => Ok(Line {
                er: (1.0 / c + 1.0 / d) / (1.0 / h + 1.0 / below),
                h,
                below: Some(below),
                t,
            }),
            (Some((h, c)), None) | (None, Some((h, c))) => Ok(Line {
                er: h / c,
                h,
                below: None,
                t,
            }),
            (None, None) => Err("There is no other copper layer to act as the plane".into()),
        }
    }
    /// Track widths in nm that the formulas are made for.
    fn range(&self, gap: Option<Nm>) -> (f64, f64) {
        match (self.below, gap) {
            (None, None) => (0.01 * self.h, 100.0 * self.h),
            (None, Some(_)) => (0.1 * self.h, 10.0 * self.h),
            // The nearer plane sets the limit.
            (Some(b), _) => {
                let near = self.h.min(b);
                (self.t.max(0.1 * near), 20.0 * near)
            }
        }
    }
    /// Single-ended impedance, or the differential one with a gap between two tracks.
    pub fn ohms(&self, width: Nm, gap: Option<Nm>) -> Result<f64, String> {
        let (lo, hi) = self.range(gap);
        let w = width.0 as f64;
        let mm = |v: f64| format!("{:.4}", v / 1e6);
        if w < lo || w > hi {
            return Err(format!(
                "The formula holds for widths from {} to {} mm on this layer",
                mm(lo),
                mm(hi)
            ));
        }
        if let Some(g) = gap {
            let g = g.0 as f64;
            let (lo, hi) = match self.below {
                None => (0.1 * self.h, 10.0 * self.h),
                Some(_) => (self.t.max(1.0), f64::MAX),
            };
            if g < lo || g > hi {
                return Err(format!(
                    "The formula holds for gaps from {} mm{} on this layer",
                    mm(lo),
                    if hi < f64::MAX {
                        format!(" to {} mm", mm(hi))
                    } else {
                        " up".into()
                    }
                ));
            }
        }
        Ok(self.raw(w, gap.map(|g| g.0 as f64)))
    }
    fn raw(&self, w: f64, gap: Option<f64>) -> f64 {
        let Some(below) = self.below else {
            let (u, t) = (w / self.h, self.t / self.h);
            return match gap {
                None => microstrip(u, t, self.er).0,
                Some(s) => 2.0 * microstrip_odd(u, s / self.h, t, self.er),
            };
        };
        // An offset strip is the mean of two centred ones, one per plane distance (Johnson and Graham).
        let part = |h: f64| {
            let b = 2.0 * h + self.t;
            let (w, t) = (w / b, self.t / b);
            match gap {
                None => 1.0 / stripline(w, t),
                Some(s) => 0.5 * stripline_odd(w, s / b, t),
            }
        };
        let (near, far) = (self.h.min(below), self.h.max(below));
        // Between planes at different distances the edges hold more field than the two centred strips have.
        // The full value belongs to a wide strip; the share for narrow ones was fitted to a field solver.
        let both = near + far;
        let edge = both / near * (both / far).ln() + both / far * (both / near).ln();
        let edge = 2.0 / PI * (edge - 4.0 * 2f64.ln()) * w / (w + near / 2.0)
            * if gap.is_some() { 0.5 } else { 1.0 };
        1.0 / ((part(self.h) + part(below)) / 2.0 + edge / ETA) / self.er.sqrt()
    }
    /// The width that gives this impedance, by bisection: it falls as the track gets wider.
    pub fn width_for(&self, ohms: f64, gap: Option<Nm>) -> Result<Nm, String> {
        let (lo, hi) = self.range(gap);
        let (mut a, mut b) = (lo.ceil() as i64, hi.floor() as i64);
        let (most, least) = (self.ohms(Nm(a), gap)?, self.ohms(Nm(b), gap)?);
        if !(least..=most).contains(&ohms) {
            return Err(format!(
                "This layer reaches {least:.1} to {most:.1} ohms, not {ohms}"
            ));
        }
        while b - a > 1 {
            let m = a + (b - a) / 2;
            if self.ohms(Nm(m), gap)? > ohms {
                a = m;
            } else {
                b = m;
            }
        }
        Ok(Nm(b))
    }
    /// Formula, validity range and assumptions, for the user.
    pub fn model(&self, gap: Option<Nm>) -> String {
        let name = match (self.below, gap) {
            (None, None) => {
                "Microstrip, Hammerstad-Jensen 1980; width 0.01 to 100 times the dielectric height"
            }
            (None, Some(_)) => {
                "Edge-coupled microstrip, Kirschning-Jansen 1984 (static); width and gap 0.1 to 10 times the dielectric height"
            }
            (Some(_), None) => {
                "Stripline, Wheeler 1978, width from the copper thickness up to 20 times the distance to the nearer plane; off center: mean of two centered striplines with an edge correction, about 2 % off"
            }
            (Some(_), Some(_)) => {
                "Edge-coupled stripline, Cohn 1955 with Wheeler 1978, width and gap from the copper thickness up; off center: mean of two centered striplines with an edge correction, about 3 % off"
            }
        };
        format!(
            "{name}. Neighbouring copper layers count as solid planes; no solder mask, no losses"
        )
    }
}

/// Hammerstad and Jensen: impedance and effective permittivity. `u` and `t` are over the dielectric height.
fn microstrip(u: f64, t: f64, er: f64) -> (f64, f64) {
    let (u1, ur) = widened(u, t, er);
    let (z, e) = (air(ur), effective(ur, er));
    (z / e.sqrt(), e * (air(u1) / z).powi(2))
}
/// Width with the copper thickness worked in: in air, and on the dielectric.
fn widened(u: f64, t: f64, er: f64) -> (f64, f64) {
    if t <= 0.0 {
        return (u, u);
    }
    let coth = 1.0 / (6.517 * u).sqrt().tanh();
    let d = t / PI * (4.0 * 1f64.exp() / (t * coth * coth)).ln_1p();
    (
        u + d,
        u + d / 2.0 * (1.0 + 1.0 / (er - 1.0).max(0.0).sqrt().cosh()),
    )
}
fn air(u: f64) -> f64 {
    let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
    ETA / (2.0 * PI) * (f / u + (1.0 + (2.0 / u).powi(2)).sqrt()).ln()
}
fn slope(u: f64) -> f64 {
    1.0 + ((u.powi(4) + (u / 52.0).powi(2)) / (u.powi(4) + 0.432)).ln() / 49.0
        + (u / 18.1).powi(3).ln_1p() / 18.7
}
fn effective(u: f64, er: f64) -> f64 {
    let b = 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053);
    (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u).powf(-slope(u) * b)
}
/// Kirschning and Jansen, static odd mode of two coupled microstrips. `g` is the gap over the height.
fn microstrip_odd(u: f64, g: f64, t: f64, er: f64) -> f64 {
    // Thick copper: the outer edge widens as for one strip, the gap adds a plate capacitor (Jansen 1978).
    let u = widened(u, t, er).1;
    let e = effective(u, er);
    let z = air(u) / e.sqrt();
    let ao = 0.7287 * (e - (er + 1.0) / 2.0) * (1.0 - (-0.179 * u).exp());
    let bo = 0.747 * er / (0.15 + er);
    let co = bo - (bo - 0.207) * (-0.414 * u).exp();
    let po = 0.593 + 0.694 * (-0.562 * u).exp();
    let eo = ((er + 1.0) / 2.0 + ao - e) * (-co * g.powf(po)).exp() + e;
    let q1 = 0.8695 * u.powf(0.194);
    let q2 = 1.0 + 0.7519 * g + 0.189 * g.powf(2.31);
    let q3 = 0.1975
        + (16.6 + (8.4 / g).powi(6)).powf(-0.387)
        + (g.powi(10) / (1.0 + (g / 3.4).powi(10))).ln() / 241.0;
    let q4 = 2.0 * q1 / q2 / ((-g).exp() * u.powf(q3) + (2.0 - (-g).exp()) * u.powf(-q3));
    let q5 = 1.794 + 1.14 * (0.638 / (g + 0.517 * g.powf(2.43))).ln_1p();
    let q6 = 0.2305
        + (g.powi(10) / (1.0 + (g / 5.8).powi(10))).ln() / 281.3
        + (0.598 * g.powf(1.154)).ln_1p() / 5.1;
    let q7 = (10.0 + 190.0 * g * g) / (1.0 + 82.3 * g.powi(3));
    let q8 = (-6.5 - 0.95 * g.ln() - (g / 0.15).powi(5)).exp();
    let q9 = q7.ln() * (q8 + 1.0 / 16.5);
    let q10 = (q2 * q4 - q5 * (u.ln() * q6 * u.powf(-q9)).exp()) / q2;
    let zo = z * (e / eo).sqrt() / (1.0 - z / ETA * e.sqrt() * q10);
    1.0 / (1.0 / zo + 2.0 * t / g / ETA)
}

/// Wheeler: centred strip in air; `w` and `t` are over the distance between the planes.
fn stripline(w: f64, t: f64) -> f64 {
    let dw = if t <= 0.0 {
        0.0
    } else {
        let n = 2.0 / (1.0 + 2.0 / 3.0 * t / (1.0 - t));
        let a = (t / (2.0 - t)).powi(2) + (0.0796 * t / (w + 1.1 * t)).powf(n);
        t / PI * (1.0 - 0.5 * a.ln())
    };
    let q = 8.0 / PI * (1.0 - t) / (w + dw);
    30.0 * (q / 2.0 * (q + (q * q + 6.27).sqrt())).ln_1p()
}
fn agm(mut a: f64, mut b: f64) -> f64 {
    for _ in 0..40 {
        (a, b) = ((a + b) / 2.0, (a * b).sqrt());
    }
    a
}
/// Cohn: admittance in air of a centred strip without thickness, from tanh of its half width.
fn cohn(k: f64) -> f64 {
    let kk = ((1.0 - k) * (1.0 + k)).max(1e-300).sqrt();
    // K(k) / K(k') is agm(1, k) / agm(1, k').
    agm(1.0, k) / agm(1.0, kk) / (30.0 * PI)
}
/// Cohn: odd-mode admittance in air of two centred strips; `s` is the gap.
fn stripline_odd(w: f64, s: f64, t: f64) -> f64 {
    let half = PI / 2.0;
    let k = (half * w).tanh();
    let thin = cohn(k / (half * (w + s)).tanh()) - cohn(k);
    let fringe = |x: f64| {
        let y = 1.0 / (1.0 - x);
        let rest = if x > 0.0 {
            (y - 1.0) * (y * y - 1.0).ln()
        } else {
            0.0
        };
        (2.0 * y * y.ln_1p() - rest) / PI
    };
    let single = 1.0 / stripline(w, t);
    // Wide gaps scale the coupling with the fringe field, narrow ones add the plate capacitor.
    if s >= 5.0 * t {
        single + fringe(t) / fringe(0.0) * thin
    } else {
        single + thin - 2.0 / ETA * (fringe(t) - fringe(0.0)) + 2.0 * t / (ETA * s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(er: f64, h: f64, below: Option<f64>, t: f64) -> Line {
        let nm = |v: f64| v * 1e6;
        Line {
            er,
            h: nm(h),
            below: below.map(nm),
            t: nm(t),
        }
    }
    fn near(l: Line, w: f64, s: Option<f64>, want: f64, percent: f64) {
        let got = l.ohms(Nm::mm(w), s.map(Nm::mm)).unwrap();
        let error = 100.0 * (got / want - 1.0);
        println!("w {w} s {s:?}: {got:.2} ohm, reference {want} ohm, error {error:+.2} %");
        assert!(error.abs() < percent, "{got} instead of {want}");
    }
    /// Worked examples in D. M. Pozar, Microwave Engineering: 3.7 (microstrip), 3.5 (stripline) and
    /// 7.7 (coupled stripline, odd mode 45.23 ohm).
    #[test]
    fn published_values() {
        near(line(2.2, 1.27, None, 0.0), 3.91, None, 50.0, 0.5);
        near(line(2.2, 1.6, Some(1.6), 0.0), 2.66, None, 50.0, 0.5);
        near(
            line(2.2, 1.6, Some(1.6), 0.0),
            0.809 * 3.2,
            Some(0.306 * 3.2),
            90.46,
            0.5,
        );
    }
    /// Values of a finite-difference field solver (two grids, extrapolated), for the cases without a book value.
    #[test]
    fn field_solver_values() {
        let er = 4.5;
        near(line(er, 1.0, None, 0.2), 2.0, None, 45.50, 1.0);
        near(line(er, 1.0, None, 0.0), 2.0, Some(0.5), 76.34, 1.0);
        near(line(er, 1.0, None, 0.2), 1.0, Some(0.5), 89.88, 1.5);
        near(line(er, 1.0, Some(1.0), 0.2), 1.0, None, 41.67, 1.0);
        near(line(er, 1.0, Some(1.0), 0.2), 1.0, Some(0.5), 62.93, 1.0);
        near(line(er, 1.0, Some(4.0), 0.2), 1.0, None, 51.69, 2.0);
        near(line(er, 7.0, Some(1.0), 0.2), 1.0, None, 52.91, 2.0);
        near(line(er, 1.0, Some(4.0), 0.2), 1.0, Some(1.0), 81.79, 3.0);
        near(line(er, 1.0, Some(7.0), 0.2), 1.0, Some(1.0), 82.00, 3.0);
    }
    #[test]
    fn width_for_target_and_stack() {
        let layer = |id, kind, thickness, epsilon_r| Layer {
            id: LayerId(id),
            name: String::new(),
            kind,
            thickness: Nm(thickness),
            epsilon_r,
        };
        let cu = |id| layer(id, LayerKind::Copper, 35_000, None);
        let di = |t, e| layer(100, LayerKind::Dielectric, t, Some(e));
        let mut b = Board {
            layers: vec![
                cu(0),
                di(100_000, 4.0),
                di(100_000, 4.0),
                cu(1),
                di(1_200_000, 4.6),
                cu(31),
            ],
            ..Default::default()
        };
        let top = Line::new(&b, F_CU).unwrap();
        assert_eq!((top.h, top.below), (200_000.0, None));
        assert!((top.er - 4.0).abs() < 1e-9);
        let inner = Line::new(&b, LayerId(1)).unwrap();
        assert_eq!((inner.h, inner.below), (200_000.0, Some(1_200_000.0)));
        assert!(inner.er > 4.0 && inner.er < 4.3);
        for (l, gap, z) in [
            (top, None, 50.0),
            (top, Some(150_000), 90.0),
            (inner, None, 50.0),
            (inner, Some(200_000), 100.0),
        ] {
            let gap = gap.map(Nm);
            let w = l.width_for(z, gap).unwrap();
            assert!((l.ohms(w, gap).unwrap() - z).abs() < 0.01);
            assert!(l.width_for(0.5, gap).is_err() && l.width_for(900.0, gap).is_err());
        }
        assert!(top.ohms(Nm(1), None).is_err());
        assert!(Line::new(&b, LayerId(100)).is_err());
        b.layers.retain(|l| l.kind == LayerKind::Copper);
        assert!(Line::new(&b, F_CU).unwrap_err().contains("dielectric"));
    }
}
