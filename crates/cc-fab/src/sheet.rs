//! Paper, drawing frame and title block, and the pages of a document.
use crate::pdf::{P, Paint, Pdf, Rgb, Style, width};
use crate::{layers, schematic};
use cc_model::*;

pub(crate) const INK: Rgb = (38, 42, 50);
pub(crate) const DIM: Rgb = (100, 106, 118);
pub(crate) const NOT_FITTED: Rgb = (200, 40, 40);
/// From the paper's edge to the outer and to the inner line of the frame.
const OUTER: f64 = 5.0;
const INNER: f64 = 10.0;
const BLOCK: P = (130.0, 35.0);

/// A title block field.
pub(crate) fn info<'a>(p: &'a Project, key: &str) -> &'a str {
    p.info.get(key).map_or("", |v| v.trim())
}
/// The title of the title block, otherwise the project name.
pub fn title(p: &Project) -> &str {
    match info(p, "title") {
        "" if p.name.trim().is_empty() => "Untitled",
        "" => p.name.trim(),
        t => t,
    }
}
/// The name of the variant the outputs are for; `None` for the base design.
pub fn variant(p: &Project) -> Option<&str> {
    let v = p.variants.get(&p.active_variant?)?;
    Some(v.name.trim()).filter(|n| !n.is_empty())
}
/// Name and size in millimetres; everything is landscape.
pub(crate) fn paper(name: &str) -> (&'static str, P) {
    let same = |shown: &&str| shown.replace(' ', "_").eq_ignore_ascii_case(name);
    let shown = ["A3", "A2", "A1", "A0", "Letter", "ANSI B"]
        .into_iter()
        .find(same)
        .unwrap_or("A4");
    let size = paper_size(&shown.replace(' ', "_")).unwrap_or(Pt::mm(297.0, 210.0));
    (shown, (size.x.to_mm(), size.y.to_mm()))
}
/// Puts a drawing on the paper.
#[derive(Clone, Copy)]
pub(crate) struct View {
    /// Paper size over real size.
    pub scale: f64,
    centre: P,
    to: P,
    /// Seen from below.
    pub mirror: bool,
}
impl View {
    /// The box in the middle of a picture.
    pub fn window((lo, hi): (Pt, Pt), scale: f64, mirror: bool, size: P) -> Self {
        let mid = |a: Nm, b: Nm| (a.to_mm() + b.to_mm()) / 2.0;
        View {
            scale,
            centre: (mid(lo.x, hi.x), mid(lo.y, hi.y)),
            to: (size.0 / 2.0, size.1 / 2.0),
            mirror,
        }
    }
    pub fn at(&self, p: Pt) -> P {
        let (x, y) = (p.x.to_mm() - self.centre.0, p.y.to_mm() - self.centre.1);
        let x = if self.mirror { -x } else { x };
        (self.to.0 + x * self.scale, self.to.1 + y * self.scale)
    }
    pub fn len(&self, v: Nm) -> f64 {
        v.to_mm() * self.scale
    }
}
/// Centres the box on the paper, clear of the title block, at the scale that `choose` makes of the largest possible one.
/// `above` keeps the whole strip beside the title block free.
pub(crate) fn fit(
    size: P,
    (lo, hi): (Pt, Pt),
    mirror: bool,
    above: bool,
    choose: impl Fn(f64) -> f64,
) -> View {
    let margin = INNER + 6.0;
    let (w, h) = (
        (hi.x.to_mm() - lo.x.to_mm()).max(0.1),
        (hi.y.to_mm() - lo.y.to_mm()).max(0.1),
    );
    let (x1, y1) = (size.0 - margin, size.1 - margin);
    let block = (
        size.0 - INNER - BLOCK.0 - 4.0,
        size.1 - INNER - BLOCK.1 - 4.0,
    );
    let place = |x1: f64, y1: f64| {
        let scale = choose(((x1 - margin) / w).min((y1 - margin) / h));
        let to = ((margin + x1) / 2.0, (margin + y1) / 2.0);
        (scale, to)
    };
    let whole = place(x1, y1);
    let clear =
        whole.1.0 + w * whole.0 / 2.0 <= block.0 || whole.1.1 + h * whole.0 / 2.0 <= block.1;
    let mut best = place(x1, block.1);
    // Left of the block, then the middle of the paper, if that makes the drawing larger or no smaller.
    let beside = place(block.0, y1);
    if beside.0 > best.0 && !above {
        best = beside;
    }
    if clear && whole.0 >= best.0 && !above {
        best = whole;
    }
    View {
        scale: best.0,
        centre: (
            (lo.x.to_mm() + hi.x.to_mm()) / 2.0,
            (lo.y.to_mm() + hi.y.to_mm()) / 2.0,
        ),
        to: best.1,
        mirror,
    }
}
/// True size with the sheet's origin in the top left corner of the paper, where the canvas shows its frame; `None` if something is outside or
/// under the title block.
pub(crate) fn as_placed(size: P, (lo, hi): (Pt, Pt)) -> Option<View> {
    let view = View {
        scale: 1.0,
        centre: (0.0, 0.0),
        to: (0.0, 0.0),
        mirror: false,
    };
    let (a, b) = (view.at(lo), view.at(hi));
    let inside = a.0 > INNER && a.1 > INNER && b.0 < size.0 - INNER && b.1 < size.1 - INNER;
    let clear = b.0 < size.0 - INNER - BLOCK.0 || b.1 < size.1 - INNER - BLOCK.1;
    (inside && clear).then_some(view)
}
/// Text that fits the space: smaller first, then cut.
pub(crate) fn fitted(pdf: &mut Pdf, at: P, text: &str, room: f64, s: Style) {
    let need = |t: &str| width(t, s.bold) * s.size;
    let size = s.size * (room / need(text).max(0.001)).clamp(0.65, 1.0);
    let mut text = text.to_owned();
    if width(&text, s.bold) * size > room {
        while !text.is_empty() && width(&format!("{text}…"), s.bold) * size > room {
            text.pop();
        }
        text.push('…');
    }
    pdf.text(at, &text, Style { size, ..s });
}
/// What the title block says about one page.
pub(crate) struct Label<'a> {
    pub name: String,
    pub scale: String,
    pub paper: &'a str,
}
fn frame(pdf: &mut Pdf, p: &Project, size: P, l: &Label, (n, m): (usize, usize)) {
    let pen = |w| Paint {
        line: Some((w, INK)),
        fill: None,
    };
    let (w, h) = size;
    pdf.rect((OUTER, OUTER), (w - OUTER, h - OUTER), pen(0.18));
    pdf.rect((INNER, INNER), (w - INNER, h - INNER), pen(0.5));
    // Fields as on a map: numbers along the top and bottom, letters down the sides.
    let count = |v: f64| ((v / 100.0).round() * 2.0).max(2.0);
    let mid = (OUTER + INNER) / 2.0;
    let mark = Style::new(2.6, DIM).anchor(0, 0);
    let (nx, ny) = (count(w), count(h));
    for i in 0..nx as u32 {
        let x = |i: f64| INNER + (w - 2.0 * INNER) * i / nx;
        let i = f64::from(i);
        for y in [OUTER, h - INNER] {
            if i > 0.0 {
                pdf.line(&[(x(i), y), (x(i), y + INNER - OUTER)], 0.18, INK);
            }
            pdf.text((x(i + 0.5), y + mid - OUTER), &format!("{}", i + 1.0), mark);
        }
    }
    for (i, letter) in (0..ny as u32).zip('A'..) {
        let y = |i: f64| INNER + (h - 2.0 * INNER) * i / ny;
        let i = f64::from(i);
        for x in [OUTER, w - INNER] {
            if i > 0.0 {
                pdf.line(&[(x, y(i)), (x + INNER - OUTER, y(i))], 0.18, INK);
            }
            pdf.text((x + mid - OUTER, y(i + 0.5)), &letter.to_string(), mark);
        }
    }
    let (x0, y0) = (w - INNER - BLOCK.0, h - INNER - BLOCK.1);
    let white = Paint {
        fill: Some((255, 255, 255)),
        ..pen(0.5)
    };
    pdf.rect((x0, y0), (w - INNER, h - INNER), white);
    let mut cell = |x: f64, y: f64, w: f64, h: f64, caption: &str, value: &str, bold: bool| {
        let (x, y) = (x0 + x, y0 + y);
        pdf.rect((x, y), (x + w, y + h), pen(0.18));
        pdf.text(
            (x + 1.5, y + 1.2),
            caption,
            Style::new(1.9, DIM).anchor(-1, -1),
        );
        let size = if h > 9.0 { 5.4 } else { 3.2 };
        let style = Style::new(size, INK).anchor(-1, 1);
        let style = if bold { style.bold() } else { style };
        fitted(pdf, (x + 1.5, y + h - 0.7), value, w - 3.0, style);
    };
    cell(0.0, 0.0, 130.0, 8.0, "Company", info(p, "company"), false);
    let wide = if let Some(v) = variant(p) {
        cell(78.0, 8.0, 52.0, 11.0, "Variant", v, true);
        78.0
    } else {
        130.0
    };
    cell(0.0, 8.0, wide, 11.0, "Title", title(p), true);
    cell(0.0, 19.0, 78.0, 8.0, "Drawing", &l.name, false);
    cell(78.0, 19.0, 26.0, 8.0, "Scale", &l.scale, false);
    cell(104.0, 19.0, 26.0, 8.0, "Paper", l.paper, false);
    cell(0.0, 27.0, 50.0, 8.0, "Author", info(p, "author"), false);
    cell(50.0, 27.0, 28.0, 8.0, "Date", info(p, "date"), false);
    cell(
        78.0,
        27.0,
        26.0,
        8.0,
        "Revision",
        info(p, "revision"),
        false,
    );
    let page = format!("{n} of {m}");
    cell(104.0, 27.0, 26.0, 8.0, "Sheet", &page, false);
}

/// The schematic, one page per sheet, with its parts list, and then the board: the given layers and an assembly drawing of each side.
pub fn pdf(p: &Project, schematic: bool, board: Option<&[LayerId]>) -> Result<Vec<u8>, String> {
    let mut pages = Vec::new();
    if schematic {
        pages.extend(schematic::pages(p));
        pages.extend(crate::list::pages(p)?);
    }
    if let Some(wanted) = board {
        pages.extend(layers::pages(p, wanted)?);
    }
    print(p, &pages)
}
pub(crate) fn print(p: &Project, pages: &[Page]) -> Result<Vec<u8>, String> {
    let count = pages.len();
    if count == 0 {
        return Err("the project has no sheet to print".into());
    }
    let mut out = Pdf::default();
    for (i, page) in (1..).zip(pages) {
        out.page(page.size, &page.label.name);
        let inside = (page.size.0 - INNER, page.size.1 - INNER);
        out.clip((INNER, INNER), inside);
        (page.draw)(&mut out);
        out.unclip();
        frame(&mut out, p, page.size, &page.label, (i, count));
    }
    Ok(out.finish(title(p)))
}
pub(crate) struct Page<'a> {
    pub size: P,
    pub label: Label<'a>,
    pub draw: Box<dyn Fn(&mut Pdf) + 'a>,
}
/// The usual scale that comes next below; past the last reduction whatever fits.
pub(crate) fn usual(largest: f64) -> f64 {
    let up = [10.0, 5.0, 2.0].into_iter();
    let down = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0].map(|s| 1.0 / s);
    up.chain(down).find(|s| *s <= largest).unwrap_or(largest)
}
/// "2:1", "1:2.5".
pub(crate) fn ratio(scale: f64) -> String {
    let n = |v: f64| {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    if scale >= 1.0 {
        format!("{}:1", n(scale))
    } else {
        format!("1:{}", n(1.0 / scale))
    }
}
