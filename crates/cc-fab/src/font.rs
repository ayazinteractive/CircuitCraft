//! Our own stroke font for silkscreen. 4x6 grid, y down; each "xy" digit pair is a point, a space lifts the pen.
use cc_geom::{Angle, Nm, Pt, Seg, place};

fn glyph(c: char) -> &'static str {
    match c.to_uppercase().next().unwrap_or(c) {
        ' ' => "",
        'A' => "062046 1333",
        'B' => "003041423303 334445360600",
        'C' => "4130100105163645",
        'D' => "00204244260600",
        'E' => "40000646 0333",
        'F' => "400006 0333",
        'G' => "41301001051636454323",
        'H' => "0006 4046 0343",
        'I' => "1030 2026 1636",
        'J' => "4045361605",
        'K' => "0006 400346",
        'L' => "000646",
        'M' => "0600234046",
        'N' => "06004640",
        'O' => "103041453616050110",
        'P' => "06003041423303",
        'Q' => "103041453616050110 2446",
        'R' => "06003041423303 2346",
        'S' => "413010010213334445361605",
        'T' => "0040 2026",
        'U' => "000516364540",
        'V' => "002640",
        'W' => "0016233640",
        'X' => "0046 4006",
        'Y' => "002340 2326",
        'Z' => "00400646",
        '0' => "103041453616050110 0541",
        '1' => "112026 1636",
        '2' => "01103041420646",
        '3' => "01103041423313 334445361605",
        '4' => "36300444",
        '5' => "400002324345361605",
        '6' => "4130100105163645443303",
        '7' => "004016",
        '8' => "103041423313020110 1304051636454433",
        '9' => "4313020110304145361605",
        '+' => "2125 0343",
        '-' => "0343",
        '_' => "0646",
        '.' => "2526",
        '/' => "0640",
        '#' => "1016 3036 0242 0444",
        '(' => "30212536",
        ')' => "10212516",
        ':' => "2122 2425",
        '%' => "0640 0010110100 3545463635",
        _ => "0040460600",
    }
}

/// `at` is the centre of the text; `mirror` is for the back side (readable from below).
pub fn strokes(text: &str, at: Pt, height: Nm, rot: Angle, mirror: bool) -> Vec<Seg> {
    let width = text.chars().count() as i64 * 6 - 2;
    let mut out = Vec::new();
    for (i, c) in (0i64..).zip(text.chars()) {
        for line in glyph(c).split(' ') {
            let pts: Vec<Pt> = line
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|q| {
                    let x = i64::from(q[0] - b'0') * 2 + i * 12 - width;
                    let y = i64::from(q[1] - b'0') * 2 - 6;
                    let scale = |v: i64| v.saturating_mul(height.0) / 12;
                    place(Pt::new(scale(x), scale(y)), at, rot, mirror)
                })
                .collect();
            out.extend(pts.windows(2).map(|w| Seg::Line { a: w[0], b: w[1] }));
        }
    }
    out
}
