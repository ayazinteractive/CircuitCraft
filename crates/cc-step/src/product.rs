//! What a file contains: solids, their colors, units and places in assemblies.
use crate::Triangle;
use crate::curve::frame;
use crate::face::{Solid, TRIANGLES};
use crate::part21::{Entity, File};
use crate::vec::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

type Color = [u8; 3];
/// Solids without a color.
const PLAIN: Color = [170, 172, 176];
/// Assemblies inside assemblies, and parts placed in all.
const DEPTH: usize = 24;
const PLACED: usize = 50_000;

/// One representation: a set of items with common units.
pub struct Shape {
    pub items: Vec<u32>,
    /// Millimetres per length unit.
    pub unit: f64,
    /// Radians per angle unit; a merged file has several.
    angle: f64,
    /// Its units and precision.
    pub context: Option<u32>,
}
/// `child` stands in `parent`; the motion is in millimetres.
pub struct Place {
    pub parent: u32,
    pub child: u32,
    at: Frame,
    /// The relationship that says so.
    pub relation: u32,
}
#[derive(Default)]
pub struct Loaded {
    pub tris: Vec<Triangle>,
    /// What is missing, with the reason.
    pub failed: Vec<String>,
    #[cfg(test)]
    pub seams: (usize, usize),
    /// Volume of the solids that are closed.
    #[cfg(test)]
    pub volumes: Vec<f64>,
    /// The first triangle of every solid, in the order they are placed.
    #[cfg(test)]
    pub bodies: Vec<usize>,
}
pub struct Reader<'a> {
    file: &'a File<'a>,
    tol: f64,
    start: Instant,
    colors: HashMap<u32, Color>,
    pub shapes: BTreeMap<u32, Shape>,
    solids: HashMap<u32, Rc<Solid<'a>>>,
    placed: usize,
    out: Loaded,
}

/// Factor from the units of a representation context to millimetres and radians.
fn units(file: &File, context: u32) -> (f64, f64) {
    let (mut mm, mut rad) = (1.0, 1.0);
    let list = file.get(context).ok();
    let list = list
        .as_ref()
        .and_then(|e| e.part("GLOBAL_UNIT_ASSIGNED_CONTEXT"));
    for id in list.into_iter().flat_map(|p| p.ids(0)) {
        let Ok(e) = file.get(id) else { continue };
        if e.part("LENGTH_UNIT").is_some() {
            mm = factor(file, &e, 0) * 1000.0;
        } else if e.part("PLANE_ANGLE_UNIT").is_some() {
            rad = factor(file, &e, 0);
        }
    }
    let good = |v: f64, or: f64| if (1e-9..1e9).contains(&v) { v } else { or };
    (good(mm, 1.0), good(rad, 1.0))
}
/// Factor of a unit to the SI unit.
fn factor(file: &File, e: &Entity, depth: usize) -> f64 {
    use crate::part21::Val;
    if let Some(si) = e.part("SI_UNIT") {
        return match si.args.first() {
            Some(Val::Enum(prefix)) => match *prefix {
                "KILO" => 1e3,
                "DECI" => 1e-1,
                "CENTI" => 1e-2,
                "MILLI" => 1e-3,
                "MICRO" => 1e-6,
                "NANO" => 1e-9,
                _ => 1.0,
            },
            _ => 1.0,
        };
    }
    // CONVERSION_BASED_UNIT('INCH', #measure): a value in another unit.
    let base = || {
        let m = file
            .get(e.part("CONVERSION_BASED_UNIT")?.id(1).ok()?)
            .ok()?;
        let m = m.0.iter().find(|p| p.num(0).is_ok())?;
        let of = file.get(m.id(1).ok()?).ok()?;
        Some(m.num(0).ok()? * factor(file, &of, depth + 1))
    };
    if depth < 4 {
        base().unwrap_or(1.0)
    } else {
        1.0
    }
}

fn named(name: &str) -> Option<Color> {
    Some(match name.to_ascii_lowercase().as_str() {
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "green" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "magenta" => [255, 0, 255],
        "cyan" => [0, 255, 255],
        _ => return None,
    })
}
/// The surface color of a style; curves have their own, which is not wanted.
fn color(
    file: &File,
    id: u32,
    depth: usize,
    known: &mut HashMap<u32, Option<Color>>,
) -> Option<Color> {
    if let Some(c) = known.get(&id) {
        return *c;
    }
    let e = file.get(id).ok()?;
    let p = e.first();
    let c = match p.name {
        "COLOUR_RGB" => match p.nums(0)[..] {
            [r, g, b] | [_, r, g, b] => {
                Some([r, g, b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
            }
            _ => match (p.num(1), p.num(2), p.num(3)) {
                (Ok(r), Ok(g), Ok(b)) => {
                    Some([r, g, b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
                }
                _ => None,
            },
        },
        "DRAUGHTING_PRE_DEFINED_COLOUR" | "PRE_DEFINED_COLOUR" => match p.args.first() {
            Some(crate::part21::Val::Text(t)) => named(std::str::from_utf8(t).unwrap_or_default()),
            _ => None,
        },
        "CURVE_STYLE"
        | "POINT_STYLE"
        | "SURFACE_STYLE_BOUNDARY"
        | "SURFACE_STYLE_PARAMETER_LINE" => None,
        _ if depth < 10 => {
            let mut next = Vec::new();
            p.args.iter().for_each(|v| v.refs(&mut next));
            next.into_iter()
                .find_map(|i| color(file, i, depth + 1, known))
        }
        _ => None,
    };
    known.insert(id, c);
    c
}
fn colors(file: &File) -> HashMap<u32, Color> {
    let mut known = HashMap::new();
    let mut out = HashMap::new();
    for (_, e) in file.all(|n| n.ends_with("STYLED_ITEM")) {
        let p = e.first();
        let Ok(item) = p.id(2) else { continue };
        // A color that overrides another one comes later in the file or is the only one on its face.
        if let Some(c) = p.ids(1).find_map(|i| color(file, i, 0, &mut known)) {
            out.insert(item, c);
        }
    }
    out
}

/// Finds the representations of a file.
pub fn reader<'a>(file: &'a File<'a>, tol: f64) -> Reader<'a> {
    let mut shapes = BTreeMap::new();
    for (id, e) in file.all(|n| n.ends_with("SHAPE_REPRESENTATION")) {
        // Several types: the arguments stand at the general one.
        let whole = e.part("REPRESENTATION").unwrap_or(e.first());
        if e.part("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION").is_some() {
            continue;
        }
        let context = whole.id(2).ok();
        let (unit, angle) = context.map_or((1.0, 1.0), |c| units(file, c));
        let items = whole.ids(1).collect();
        let shape = Shape {
            items,
            unit,
            angle,
            context,
        };
        shapes.insert(id, shape);
    }
    Reader {
        colors: colors(file),
        file,
        tol,
        start: Instant::now(),
        shapes,
        solids: HashMap::new(),
        placed: 0,
        out: Loaded::default(),
    }
}
pub fn load(text: &[u8], tol: f64) -> Result<Loaded, String> {
    let file = File::new(text)?;
    let mut r = reader(&file, tol);
    let places = r.places();
    let children: HashSet<u32> = places.iter().map(|p| p.child).collect();
    let mut tree: HashMap<u32, Vec<&Place>> = HashMap::new();
    for p in &places {
        tree.entry(p.parent).or_default().push(p);
    }
    let roots: Vec<u32> = r
        .shapes
        .keys()
        .copied()
        .filter(|i| !children.contains(i))
        .collect();
    for id in roots {
        r.walk(id, Frame::WORLD, None, &tree, 0)?;
    }
    if r.out.tris.is_empty() {
        let why = r.out.failed.pop();
        return Err(why.unwrap_or_else(|| "no solid in the file".into()));
    }
    Ok(r.out)
}
impl<'a> Reader<'a> {
    fn unit(&self, shape: u32) -> f64 {
        self.shapes.get(&shape).map_or(1.0, |s| s.unit)
    }
    pub fn frame(&self, id: u32, unit: f64) -> Result<Frame, String> {
        let f = frame(self.file, id)?;
        Ok(Frame {
            o: mul(f.o, unit),
            ..f
        })
    }
    /// All places of assemblies. What cannot be read is reported as missing.
    pub fn places(&mut self) -> Vec<Place> {
        let file = self.file;
        // Product to its representation.
        let mut of = HashMap::new();
        for (_, e) in file.all(|n| n == "SHAPE_DEFINITION_REPRESENTATION") {
            let p = e.first();
            let product = || file.get(p.id(0).ok()?).ok()?.first().id(2).ok();
            if let (Some(product), Ok(shape)) = (product(), p.id(1)) {
                of.insert(product, shape);
            }
        }
        // Relationship to the product that is placed with it.
        let mut placed = HashMap::new();
        for (_, e) in file.all(|n| n == "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
            let p = e.first();
            let child = || {
                let shape = file.get(p.id(1).ok()?).ok()?;
                let usage = file.get(shape.first().id(2).ok()?).ok()?;
                usage.part("NEXT_ASSEMBLY_USAGE_OCCURRENCE")?.id(4).ok()
            };
            if let (Ok(rel), Some(child)) = (p.id(0), child()) {
                placed.insert(rel, child);
            }
        }
        let mut out = Vec::new();
        for (id, e) in file.all(|n| n.ends_with("REPRESENTATION_RELATIONSHIP")) {
            let r = e.part("REPRESENTATION_RELATIONSHIP").unwrap_or(e.first());
            let (Ok(a), Ok(b)) = (r.id(2), r.id(3)) else {
                continue;
            };
            if !self.shapes.contains_key(&a) || !self.shapes.contains_key(&b) {
                continue;
            }
            let moved = e.part("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION");
            let Some(moved) = moved else {
                // The same shape in two representations; the one a product names is the outer one.
                let named = |i: u32| of.values().any(|v| *v == i);
                let (parent, child) = if named(b) && !named(a) {
                    (b, a)
                } else {
                    (a, b)
                };
                out.push(Place {
                    parent,
                    child,
                    at: Frame::WORLD,
                    relation: id,
                });
                continue;
            };
            let at = moved.id(0).and_then(|t| {
                let t = file.get(t)?;
                let t = t
                    .part("ITEM_DEFINED_TRANSFORMATION")
                    .ok_or_else(|| format!("unsupported transformation {}", t.name()))?;
                let from = self.frame(t.id(2)?, self.unit(a))?;
                Ok(self.frame(t.id(3)?, self.unit(b))?.then(&from.inverse()))
            });
            let at = match at {
                Ok(at) => at,
                Err(e) => {
                    self.out.failed.push(e);
                    continue;
                }
            };
            // Usually the first representation is the part. The product structure decides.
            let second = placed
                .get(&id)
                .and_then(|p| of.get(p))
                .is_some_and(|s| *s == b && a != b);
            out.push(if second {
                Place {
                    parent: a,
                    child: b,
                    at: at.inverse(),
                    relation: id,
                }
            } else {
                Place {
                    parent: b,
                    child: a,
                    at,
                    relation: id,
                }
            });
        }
        out
    }
    fn walk(
        &mut self,
        id: u32,
        at: Frame,
        outer: Option<Color>,
        tree: &HashMap<u32, Vec<&Place>>,
        depth: usize,
    ) -> Result<(), String> {
        self.placed += 1;
        if depth > DEPTH || self.placed > PLACED {
            return Err("assemblies are nested too deeply".into());
        }
        let Some(shape) = self.shapes.get(&id) else {
            return Ok(());
        };
        let (items, unit, angle) = (shape.items.clone(), shape.unit, shape.angle);
        let outer = self.colors.get(&id).copied().or(outer);
        for item in items {
            let e = match self.file.get(item) {
                Ok(e) => e,
                Err(e) => {
                    self.out.failed.push(e);
                    continue;
                }
            };
            let Some(m) = e.part("MAPPED_ITEM") else {
                self.solid(item, &e, &at, (unit, angle), outer)?;
                continue;
            };
            let place = || {
                let map = self.file.get(m.id(1)?)?;
                let (origin, shape) = (map.first().id(0)?, map.first().id(1)?);
                let from = self.frame(origin, self.unit(shape))?;
                let to = self.frame(m.id(2)?, unit)?;
                Ok::<_, String>((shape, to.then(&from.inverse())))
            };
            match place() {
                Ok((shape, f)) => {
                    let c = self.colors.get(&item).copied().or(outer);
                    self.walk(shape, at.then(&f), c, tree, depth + 1)?;
                }
                Err(e) => self.out.failed.push(e),
            }
        }
        for p in tree.get(&id).into_iter().flatten() {
            self.walk(p.child, at.then(&p.at), outer, tree, depth + 1)?;
        }
        Ok(())
    }
    fn solid(
        &mut self,
        id: u32,
        e: &Entity<'a>,
        at: &Frame,
        (unit, angle): (f64, f64),
        outer: Option<Color>,
    ) -> Result<(), String> {
        // Shells, and whether they belong to a solid.
        let mut shells = Vec::new();
        let p = e.first();
        match p.name {
            "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => shells.extend(p.id(1)),
            "BREP_WITH_VOIDS" => {
                shells.extend(p.id(1));
                shells.extend(p.ids(2));
            }
            "SHELL_BASED_SURFACE_MODEL" | "FACE_BASED_SURFACE_MODEL" => shells.extend(p.ids(1)),
            "CLOSED_SHELL" | "OPEN_SHELL" => shells.push(id),
            // Placements belong to assemblies; curves and points have no surface.
            n if n.starts_with("AXIS") || n.starts_with("GEOMETRIC_") || n.ends_with("_POINT") => {
                return Ok(());
            }
            n => {
                self.out.failed.push(format!("unsupported item {n}"));
                return Ok(());
            }
        }
        let solid = match self.solids.get(&id) {
            Some(s) => s.clone(),
            None => {
                let mut s = Solid::new(self.file, self.tol / unit, angle, self.start);
                for shell in &shells {
                    s.shell(*shell, true, 0)?;
                }
                self.out.failed.append(&mut s.failed);
                #[cfg(test)]
                {
                    let (open, all) = s.seams();
                    self.out.seams.0 += open;
                    self.out.seams.1 += all;
                    if open == 0 {
                        self.out.volumes.push(s.volume());
                    }
                }
                let s = Rc::new(s);
                self.solids.insert(id, s.clone());
                s
            }
        };
        if self.out.tris.len() + solid.tris.len() > TRIANGLES {
            return Err("the file is too complex".into());
        }
        let whole = self.colors.get(&id).copied().or(outer).unwrap_or(PLAIN);
        let points: Vec<[f32; 3]> = solid
            .points
            .iter()
            .map(|p| at.out(mul(*p, unit)).map(|v| v as f32))
            .collect();
        #[cfg(test)]
        self.out.bodies.push(self.out.tris.len());
        for ((t, face), n) in solid.tris.iter().zip(&solid.normals) {
            let [a, b, c] = t.map(|i| solid.points[i as usize]);
            let flat = crate::vec::unit(cross(sub(b, a), sub(c, a))).unwrap_or_default();
            let normal = n.map(|n| {
                let n = n.map(f64::from);
                let side = dot(n, flat);
                // A chord never turns that far from its surface: the surface has a tip here.
                let n = if side.abs() < 0.1 {
                    flat
                } else {
                    mul(n, side.signum())
                };
                at.dir(n).map(|v| (v * 127.0).round() as i8)
            });
            self.out.tris.push(Triangle {
                at: t.map(|i| points[i as usize]),
                normal,
                color: self.colors.get(face).copied().unwrap_or(whole),
            });
        }
        Ok(())
    }
}
