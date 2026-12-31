//! A small PDF writer: vector paths, clipping and searchable text. Positions are millimetres from the top left corner.
use crate::font;
use cc_geom::{Angle, Nm, Pt, Seg};
use std::collections::BTreeMap;
use std::fmt::Write;

pub type P = (f64, f64);
pub type Rgb = (u8, u8, u8);
/// Height of the capital letters and depth of the descenders, in units of the text size.
pub const CAP: f64 = 0.718;
pub const DESCENT: f64 = 0.21;
/// Points per millimetre.
const PT: f64 = 72.0 / 25.4;
/// Advance of a letter of the stroke font, in thousandths of the text size.
const STROKE_WIDTH: u32 = 620;

/// How a path is drawn; `line` is the width in millimetres.
#[derive(Clone, Copy, Debug, Default)]
pub struct Paint {
    pub line: Option<(f64, Rgb)>,
    pub fill: Option<Rgb>,
}
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub size: f64,
    pub color: Rgb,
    pub bold: bool,
    /// Degrees counterclockwise.
    pub rot: f64,
    /// Which part of the text is at the given point: -1 left, 0 centre, 1 right; and -1 top, 0 middle, 1 bottom.
    pub anchor: (i8, i8),
}
impl Style {
    pub fn new(size: f64, color: Rgb) -> Self {
        Style {
            size,
            color,
            bold: false,
            rot: 0.0,
            anchor: (-1, 0),
        }
    }
    pub fn anchor(self, x: i8, y: i8) -> Self {
        Style {
            anchor: (x, y),
            ..self
        }
    }
    pub fn bold(self) -> Self {
        Style { bold: true, ..self }
    }
}
#[derive(Default)]
struct Page {
    size: P,
    body: String,
    title: String,
    /// Corners of what can be clicked, and the target it leads to.
    links: Vec<(P, P, String)>,
}
#[derive(Default)]
pub struct Pdf {
    pages: Vec<Page>,
    /// Characters that WinAnsi lacks, with their weight; `glyph` draws them in Type 3 fonts of 255 glyphs.
    drawn: Vec<(char, bool)>,
    /// Where links lead: the page and the place at the top left of the window.
    targets: BTreeMap<String, (usize, P)>,
    /// Layers of the document that can be hidden, and whether they are shown at first.
    layers: Vec<(String, bool)>,
    /// Page bodies are SVG in millimetres instead of PDF operators.
    svg: bool,
}

/// The WinAnsi (Windows-1252) code of a character.
fn win_ansi(c: char) -> Option<u8> {
    const HIGH: &str = "€\0‚ƒ„…†‡ˆ‰Š‹Œ\0Ž\0\0‘’“”•–—˜™š›œ\0žŸ";
    match u32::from(c) {
        n @ (0x20..=0x7e | 0xa0..=0xff) => u8::try_from(n).ok(),
        // The Greek mu is the micro sign to everyone but Unicode.
        0x3bc => Some(0xb5),
        0..=0x1f | 0x7f..=0x9f => Some(b' '),
        _ => (0x80..).zip(HIGH.chars()).find(|h| h.1 == c).map(|h| h.0),
    }
}
/// The WinAnsi letter that a Turkish letter is made from.
fn base(c: char) -> Option<char> {
    Some(match c {
        'ş' => 's',
        'Ş' => 'S',
        'ğ' => 'g',
        'Ğ' => 'G',
        'ı' => 'i',
        'İ' => 'I',
        _ => return None,
    })
}
/// Width of one line of text, in units of the text size.
pub fn width(text: &str, bold: bool) -> f64 {
    f64::from(text.chars().map(|c| advance(c, bold)).sum::<u32>()) / 1000.0
}
fn advance(c: char, bold: bool) -> u32 {
    match win_ansi(base(c).unwrap_or(c)) {
        Some(b) => u32::from(WIDTHS[usize::from(bold)][usize::from(b - 32)]),
        None => STROKE_WIDTH,
    }
}
fn rgb(c: Rgb) -> String {
    let f = |v: u8| f64::from(v) / 255.0;
    format!("{:.3} {:.3} {:.3}", f(c.0), f(c.1), f(c.2))
}
/// Centre, start angle and sweep (radians, y down) of the arc through three points; `None` on a line.
fn arc_of(a: P, m: P, b: P) -> Option<(P, f64, f64, f64)> {
    let ((ux, uy), (vx, vy)) = ((m.0 - a.0, m.1 - a.1), (b.0 - a.0, b.1 - a.1));
    let d = 2.0 * (ux * vy - uy * vx);
    if d.abs() < 1e-9 {
        return None;
    }
    let (u, v) = (ux * ux + uy * uy, vx * vx + vy * vy);
    let c = (a.0 + (vy * u - uy * v) / d, a.1 + (ux * v - vx * u) / d);
    let angle = |p: P| (p.1 - c.1).atan2(p.0 - c.0);
    let tau = std::f64::consts::TAU;
    let start = angle(a);
    let (to_m, to_b) = (
        (angle(m) - start).rem_euclid(tau),
        (angle(b) - start).rem_euclid(tau),
    );
    let sweep = if to_m <= to_b { to_b } else { to_b - tau };
    Some((c, (a.0 - c.0).hypot(a.1 - c.1), start, sweep))
}
impl Pdf {
    /// One page that `into_svg` turns into a picture.
    pub fn svg(size: P) -> Self {
        Pdf {
            pages: vec![Page {
                size,
                ..Default::default()
            }],
            svg: true,
            ..Default::default()
        }
    }
    pub fn into_svg(self) -> String {
        let page = self.pages.into_iter().next().unwrap_or_default();
        let (w, h) = page.size;
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w:.3} {h:.3}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" fill-rule=\"evenodd\">\n{}</svg>",
            page.body
        )
    }
    /// Only in a picture: what follows until `end_group` is seen through.
    pub fn group(&mut self, opacity: f64) {
        self.put(&format!("<g opacity=\"{opacity}\">"));
    }
    pub fn end_group(&mut self) {
        self.put("</g>");
    }
    /// A place that links lead to; the first of a name counts.
    pub fn target(&mut self, name: String, at: P) {
        let page = self.pages.len().saturating_sub(1);
        self.targets.entry(name).or_insert((page, at));
    }
    /// A click between the two corners leads to the target, if there is one in the end.
    pub fn link(&mut self, a: P, b: P, target: String) {
        if let Some(p) = self.pages.last_mut() {
            p.links.push((a, b, target));
        }
    }
    /// What follows until `end_layer` can be hidden in a viewer.
    pub fn begin_layer(&mut self, name: &str, shown: bool) {
        self.put(&format!("/OC /L{} BDC", self.layers.len()));
        self.layers.push((name.into(), shown));
    }
    pub fn end_layer(&mut self) {
        self.put("EMC");
    }
    /// Starts a page; the title is its bookmark.
    pub fn page(&mut self, size: P, title: &str) {
        self.pages.push(Page {
            size,
            // Round caps and joins, as a pen draws.
            body: "1 J 1 j\n".into(),
            title: title.into(),
            links: Vec::new(),
        });
    }
    fn put(&mut self, s: &str) {
        if let Some(p) = self.pages.last_mut() {
            p.body.push_str(s);
            p.body.push('\n');
        }
    }
    fn at(&self, p: P) -> String {
        if self.svg {
            return format!("{:.3} {:.3}", p.0, p.1);
        }
        let h = self.pages.last().map_or(0.0, |p| p.size.1);
        format!("{:.3} {:.3}", p.0 * PT, (h - p.1) * PT)
    }
    /// Colours first: they may not stand between a path and its painting operator.
    fn paint(&mut self, path: &str, paint: Paint) {
        if self.svg {
            let hex = |c: Rgb| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
            let mut s = String::from("<path d=\"");
            // "x y m" becomes "Mx y"; both formats know the same four operators.
            for l in path.lines() {
                let (at, op) = l.rsplit_once(' ').unwrap_or(("", l));
                let op = if op == "h" { "Z" } else { &op.to_uppercase() };
                let _ = write!(s, "{op}{at}");
            }
            let fill = paint.fill.map_or("none".into(), hex);
            let _ = write!(s, "\" fill=\"{fill}\"");
            if let Some((w, c)) = paint.line {
                let _ = write!(s, " stroke=\"{}\" stroke-width=\"{w:.3}\"", hex(c));
            }
            return self.put(&(s + "/>"));
        }
        let mut s = String::new();
        if let Some((w, c)) = paint.line {
            let _ = writeln!(s, "{:.3} w {} RG", w * PT, rgb(c));
        }
        if let Some(c) = paint.fill {
            let _ = writeln!(s, "{} rg", rgb(c));
        }
        let end = match (paint.line, paint.fill) {
            (Some(_), Some(_)) => "B*",
            (Some(_), None) => "S",
            (None, Some(_)) => "f*",
            (None, None) => return,
        };
        self.put(&format!("{s}{path}{end}"));
    }
    fn trace(&self, path: &[P], close: bool) -> String {
        let mut s = String::new();
        for (i, p) in path.iter().enumerate() {
            let _ = writeln!(s, "{} {}", self.at(*p), if i == 0 { "m" } else { "l" });
        }
        if close && !path.is_empty() {
            s.push_str("h\n");
        }
        s
    }
    /// An open line. A single point repeated makes a round dot.
    pub fn line(&mut self, path: &[P], w: f64, color: Rgb) {
        let line = Some((w, color));
        self.paint(&self.trace(path, false), Paint { line, fill: None });
    }
    /// Closed rings; a ring inside another one is a hole.
    pub fn rings<'a>(&mut self, rings: impl IntoIterator<Item = &'a Vec<P>>, paint: Paint) {
        let path: String = rings.into_iter().map(|r| self.trace(r, true)).collect();
        if !path.is_empty() {
            self.paint(&path, paint);
        }
    }
    pub fn rect(&mut self, a: P, b: P, paint: Paint) {
        self.rings([&vec![a, (b.0, a.1), b, (a.0, b.1)]], paint);
    }
    fn curve(&self, (c, r, start, sweep): (P, f64, f64, f64)) -> String {
        let n = (sweep.abs() / std::f64::consts::FRAC_PI_4).ceil().max(1.0);
        let step = sweep / n;
        let k = 4.0 / 3.0 * (step / 4.0).tan() * r;
        let on = |t: f64| (c.0 + r * t.cos(), c.1 + r * t.sin());
        let mut s = format!("{} m\n", self.at(on(start)));
        for i in 0..n as u32 {
            let (t, u) = (start + step * f64::from(i), start + step * f64::from(i + 1));
            let (p, q) = (on(t), on(u));
            let _ = writeln!(
                s,
                "{} {} {} c",
                self.at((p.0 - k * t.sin(), p.1 + k * t.cos())),
                self.at((q.0 + k * u.sin(), q.1 - k * u.cos())),
                self.at(q)
            );
        }
        s
    }
    pub fn circle(&mut self, c: P, r: f64, paint: Paint) {
        let path = self.curve((c, r, 0.0, std::f64::consts::TAU)) + "h\n";
        self.paint(&path, paint);
    }
    /// The arc from a over m to b.
    pub fn arc(&mut self, a: P, m: P, b: P, w: f64, color: Rgb) {
        let Some(arc) = arc_of(a, m, b) else {
            return self.line(&[a, m, b], w, color);
        };
        let line = Some((w, color));
        self.paint(&self.curve(arc), Paint { line, fill: None });
    }
    /// Everything drawn until `unclip` stays inside the rectangle.
    pub fn clip(&mut self, a: P, b: P) {
        let path = self.trace(&[a, (b.0, a.1), b, (a.0, b.1)], true);
        self.put(&format!("q\n{path}W n"));
    }
    pub fn unclip(&mut self) {
        self.put("Q");
    }
    /// One line of text.
    pub fn text(&mut self, at: P, text: &str, s: Style) {
        if text.is_empty() || self.pages.is_empty() {
            return;
        }
        let left = width(text, s.bold) * (f64::from(s.anchor.0) + 1.0) / 2.0;
        let down = match s.anchor.1 {
            -1 => CAP,
            0 => CAP / 2.0,
            _ => -DESCENT,
        };
        // From the anchor to the start of the baseline, turned with the text.
        let (sin, cos) = s.rot.to_radians().sin_cos();
        let (x, y) = (-left * s.size, down * s.size);
        let start = (at.0 + x * cos + y * sin, at.1 - x * sin + y * cos);
        if self.svg {
            return self.letters(start, text, s);
        }
        let mut runs: Vec<(String, String)> = Vec::new();
        for c in text.chars() {
            let (font, code) = match win_ansi(c) {
                Some(b) => (if s.bold { "F2" } else { "F1" }.to_owned(), b),
                None => {
                    let i = self.drawn.iter().position(|d| *d == (c, s.bold));
                    let i = i.unwrap_or_else(|| {
                        self.drawn.push((c, s.bold));
                        self.drawn.len() - 1
                    });
                    (format!("T{}", i / 255), (i % 255 + 1) as u8)
                }
            };
            let code = match code {
                b'(' | b')' | b'\\' => format!("\\{}", char::from(code)),
                0x20..=0x7e => char::from(code).to_string(),
                _ => format!("\\{code:03o}"),
            };
            match runs.last_mut() {
                Some((f, run)) if *f == font => run.push_str(&code),
                _ => runs.push((font, code)),
            }
        }
        let mut out = format!(
            "BT {0} rg {0} RG {cos:.5} {sin:.5} {1:.5} {cos:.5} {2} Tm\n",
            rgb(s.color),
            -sin,
            self.at(start)
        );
        for (font, run) in runs {
            let _ = writeln!(out, "/{font} {:.3} Tf ({run}) Tj", s.size * PT);
        }
        self.put(&(out + "ET"));
    }
    /// Text of a picture in the stroke font, each letter as wide as in the PDF, so that no font file is needed.
    fn letters(&mut self, start: P, text: &str, s: Style) {
        const UNIT: i64 = 1_000_000;
        let (sin, cos) = s.rot.to_radians().sin_cos();
        let pen = s.size * if s.bold { 0.12 } else { 0.08 };
        let mut left = 0.0;
        for c in text.chars() {
            let wide = f64::from(advance(c, s.bold)) / 1000.0;
            let narrow = (wide / 0.56).clamp(0.5, 1.0);
            for seg in font::strokes(
                &c.to_string(),
                Pt::default(),
                Nm(UNIT),
                Angle::default(),
                false,
            ) {
                let to = |q: Pt| {
                    let (x, y) = (q.x.0 as f64 / UNIT as f64, q.y.0 as f64 / UNIT as f64);
                    let x = (left + wide / 2.0 + x * CAP * narrow) * s.size;
                    let y = (y - 0.5) * CAP * s.size;
                    (start.0 + x * cos + y * sin, start.1 - x * sin + y * cos)
                };
                if let Seg::Line { a, b } = seg {
                    self.line(&[to(a), to(b)], pen, s.color);
                }
            }
            left += wide;
        }
    }
    /// The links of a page whose target exists; `first` is the object of the first page.
    fn annotations(&self, p: &Page, first: usize) -> String {
        let up = |at: P, p: &Page| (at.0 * PT, (p.size.1 - at.1) * PT);
        let one = |(a, b, name): &(P, P, String)| {
            let (page, at) = self.targets.get(name)?;
            let (x, y) = up((at.0.max(0.0), at.1.max(0.0)), self.pages.get(*page)?);
            let ((ax, ay), (bx, by)) = (up(*a, p), up(*b, p));
            Some(format!(
                "<< /Type /Annot /Subtype /Link /Border [0 0 0] /Rect [{:.2} {:.2} {:.2} {:.2}] /Dest [{} 0 R /XYZ {x:.2} {y:.2} 0] >>",
                ax.min(bx),
                ay.min(by),
                ax.max(bx),
                ay.max(by),
                first + 2 * page
            ))
        };
        let all: Vec<String> = p.links.iter().filter_map(one).collect();
        if all.is_empty() {
            return String::new();
        }
        format!(" /Annots [{}]", all.join("\n"))
    }
    /// The file: objects, cross-reference table and trailer.
    pub fn finish(&self, title: &str) -> Vec<u8> {
        let mut o: Vec<String> = Vec::new();
        let stream = |s: &str| format!("<< /Length {} >>\nstream\n{s}\nendstream", s.len());
        // 1 catalogue, 2 page tree, 3 information, 4 and 5 fonts, 6 resources; then the drawn fonts and the pages.
        let mut extra = Vec::new();
        let mut fonts = String::from("/F1 4 0 R /F2 5 0 R");
        for (i, set) in self.drawn.chunks(255).enumerate() {
            let first = 7 + extra.len();
            let _ = write!(fonts, " /T{i} {first} 0 R");
            let (mut names, mut procs, mut map) = (String::new(), String::new(), String::new());
            for (code, _) in (1..).zip(set) {
                let _ = write!(names, "/g{code} ");
                let _ = write!(procs, "/g{code} {} 0 R ", first + 1 + code);
            }
            for (code, (c, _)) in (1..).zip(set) {
                let _ = writeln!(map, "<{code:02X}> <{}>", utf16(&c.to_string()));
            }
            let widths: String = set
                .iter()
                .map(|(c, bold)| format!("{} ", advance(*c, *bold)))
                .collect();
            extra.push(format!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [0 -300 1000 1100] /FontMatrix [0.001 0 0 0.001 0 0]\n/Encoding << /Type /Encoding /Differences [1 {names}] >> /CharProcs << {procs}>>\n/FirstChar 1 /LastChar {} /Widths [{widths}] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /ToUnicode {} 0 R >>",
                set.len(),
                first + 1
            ));
            // A bfchar block holds at most 100 entries.
            let lines: Vec<&str> = map.lines().collect();
            let blocks: String = lines
                .chunks(100)
                .map(|b| format!("{} beginbfchar\n{}\nendbfchar\n", b.len(), b.join("\n")))
                .collect();
            extra.push(stream(&format!(
                "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n/CMapName /Stroke def /CMapType 2 def\n1 begincodespacerange <00> <FF> endcodespacerange\n{blocks}endcmap CMapName currentdict /CMap defineresource pop end end"
            )));
            extra.extend(set.iter().map(|(c, bold)| stream(&glyph(*c, *bold))));
        }
        let first = 7 + extra.len();
        let kids: Vec<String> = (0..self.pages.len())
            .map(|i| format!("{} 0 R", first + 2 * i))
            .collect();
        // After the pages: the bookmarks and then the layers.
        let marks = first + 2 * self.pages.len();
        let layer = |i: usize| format!("{} 0 R", marks + 1 + self.pages.len() + i);
        let mut groups = String::new();
        if !self.layers.is_empty() {
            let refs = |f: &dyn Fn(&(String, bool)) -> bool| {
                let all = self.layers.iter().enumerate().filter(|l| f(l.1));
                all.map(|l| layer(l.0)).collect::<Vec<_>>().join(" ")
            };
            // The list of a viewer begins at the top of the board.
            let order = (0..self.layers.len()).rev().map(layer).collect::<Vec<_>>();
            groups = format!(
                " /OCProperties << /OCGs [{}] /D << /Name (Layers) /Order [{}] /ON [{}] /OFF [{}] >> >>",
                refs(&|_| true),
                order.join(" "),
                refs(&|l| l.1),
                refs(&|l| !l.1)
            );
        }
        o.push(format!(
            "<< /Type /Catalog /Pages 2 0 R /Outlines {marks} 0 R /PageMode /UseOutlines{groups} /ViewerPreferences << /DisplayDocTitle true /PrintScaling /None >> >>"
        ));
        o.push(format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            kids.len(),
            kids.join(" ")
        ));
        o.push(format!(
            "<< /Title <FEFF{}> /Producer (CircuitCraft) >>",
            utf16(title)
        ));
        for name in ["Helvetica", "Helvetica-Bold"] {
            o.push(format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>"
            ));
        }
        let mut own = String::new();
        for i in 0..self.layers.len() {
            let _ = write!(own, " /L{i} {}", layer(i));
        }
        o.push(format!("<< /Font << {fonts} >> /Properties <<{own} >> >>"));
        o.extend(extra);
        for (i, p) in self.pages.iter().enumerate() {
            o.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.3} {:.3}] /Resources 6 0 R /Contents {} 0 R{} >>",
                p.size.0 * PT,
                p.size.1 * PT,
                first + 2 * i + 1,
                self.annotations(p, first)
            ));
            o.push(stream(p.body.trim_end()));
        }
        let n = self.pages.len();
        o.push(format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {n} >>",
            marks + 1,
            marks + n
        ));
        for (i, p) in self.pages.iter().enumerate() {
            let at = marks + 1 + i;
            let mut near = String::new();
            if i > 0 {
                let _ = write!(near, " /Prev {} 0 R", at - 1);
            }
            if i + 1 < n {
                let _ = write!(near, " /Next {} 0 R", at + 1);
            }
            o.push(format!(
                "<< /Title <FEFF{}> /Parent {marks} 0 R{near} /Dest [{} 0 R /Fit] >>",
                utf16(&p.title),
                first + 2 * i
            ));
        }
        for (name, _) in &self.layers {
            o.push(format!("<< /Type /OCG /Name <FEFF{}> >>", utf16(name)));
        }
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", o.len() + 1);
        for (i, body) in (1..).zip(&o) {
            let _ = writeln!(table, "{:010} 00000 n ", out.len());
            out.extend(format!("{i} 0 obj\n{body}\nendobj\n").bytes());
        }
        let start = out.len();
        let tail = format!(
            "{table}trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{start}\n%%EOF\n",
            o.len() + 1
        );
        out.extend(tail.bytes());
        out
    }
}
fn utf16(s: &str) -> String {
    s.encode_utf16().map(|u| format!("{u:04X}")).collect()
}
/// A letter with a mark on Helvetica's own letter, or else from the stroke font with capitals of the same height.
fn glyph(c: char, bold: bool) -> String {
    let wide = advance(c, bold);
    let mut s = format!("{wide} 0 d0\n{} w 1 J 1 j\n", if bold { 110 } else { 78 });
    if let Some(b) = base(c) {
        let (font, stem) = if bold { ("F2", 132) } else { ("F1", 88) };
        let mid = wide / 2;
        if c == 'ı' {
            let _ = writeln!(s, "{} 0 {stem} 525 re f", mid - stem / 2);
            return s;
        }
        let _ = writeln!(s, "BT /{font} 1000 Tf ({b}) Tj ET");
        let up = if b.is_uppercase() { 790 } else { 600 };
        let _ = match b {
            'I' => writeln!(s, "{} {up} {stem} 104 re f", mid - stem / 2),
            // The cedilla is a WinAnsi character of its own, 333 wide.
            's' | 'S' => writeln!(s, "BT /{font} 1000 Tf {} 0 Td (\\270) Tj ET", mid - 166),
            _ => writeln!(
                s,
                "{} {} m {} {up} {} {up} {} {} c S",
                mid - 115,
                up + 105,
                mid - 95,
                mid + 95,
                mid + 115,
                up + 105
            ),
        };
        return s;
    }
    let to = |p: Pt| {
        let (x, y) = (p.x.0 as f64 / 1000.0, p.y.0 as f64 / 1000.0);
        format!("{:.0} {:.0}", f64::from(wide) / 2.0 + x, 359.0 - y)
    };
    for seg in font::strokes(&c.to_string(), Pt::default(), Nm(718_000), Angle(0), false) {
        let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = seg;
        let _ = writeln!(s, "{} m {} l S", to(a), to(b));
    }
    s
}

/// Advance widths of Helvetica and Helvetica-Bold for the WinAnsi codes from 32, in thousandths of the text size.
#[rustfmt::skip]
const WIDTHS: [[u16; 224]; 2] = [
    [278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, 0, 744, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0, 0, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667, 278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333, 400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611, 667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278, 722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611, 556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278, 556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500],
    [278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584, 0, 744, 0, 278, 556, 500, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0, 0, 278, 278, 500, 500, 350, 556, 1000, 333, 1000, 556, 333, 944, 0, 500, 667, 278, 333, 556, 556, 556, 556, 280, 556, 333, 737, 370, 556, 584, 333, 737, 333, 400, 584, 333, 333, 333, 611, 556, 278, 333, 333, 365, 556, 834, 834, 834, 611, 722, 722, 722, 722, 722, 722, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278, 722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611, 556, 556, 556, 556, 556, 556, 889, 556, 556, 556, 556, 556, 278, 278, 278, 278, 611, 611, 611, 611, 611, 611, 611, 584, 611, 611, 611, 611, 611, 556, 611, 556],
];
