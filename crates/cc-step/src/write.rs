//! Writes AP214 files: solids of a flat plate, copies of other files, and an assembly of both.
use crate::part21::File;
use crate::product::reader;
use crate::region::{Curve, Face, P};
use crate::vec::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::path::Path;

/// The largest file that is written; models beyond it are left out.
const LARGEST: usize = 512 << 20;

fn num(v: f64) -> String {
    let s = format!("{v:.12}");
    match s.trim_end_matches('0') {
        "-0." => "0.".into(),
        s => s.into(),
    }
}
/// A text of the exchange format, with its quotes.
fn text(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars().take(200) {
        match c {
            '\'' => out += "''",
            '\\' => out += "\\\\",
            ' '..='~' => out.push(c),
            c if c.is_control() => out.push(' '),
            c => {
                out += "\\X2\\";
                for u in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "{u:04X}");
                }
                out += "\\X0\\";
            }
        }
    }
    out + "'"
}
fn list(ids: impl IntoIterator<Item = u32>) -> String {
    let all: Vec<String> = ids.into_iter().map(|i| format!("#{i}")).collect();
    format!("({})", all.join(","))
}

/// Something that can be placed: a product and its shape.
#[derive(Clone, Copy)]
pub struct Shape {
    product: u32,
    shape: u32,
    /// A placement in the shape, and what it says in millimetres.
    axis: (u32, Frame),
}
pub struct Pen {
    out: Vec<u8>,
    last: u32,
    /// Units and precision; the contexts of products.
    context: u32,
    products: [u32; 2],
    root: Shape,
    /// The placements of the parts in the assembly.
    axes: Vec<u32>,
}
impl Pen {
    pub fn new(name: &str) -> Pen {
        let none = Shape {
            product: 0,
            shape: 0,
            axis: (0, Frame::WORLD),
        };
        let mut p = Pen {
            out: Vec::new(),
            last: 0,
            context: 0,
            products: [0; 2],
            root: none,
            axes: Vec::new(),
        };
        // The same board gives the same file, so there is no real date in it.
        let head = format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('Board with parts'),'2;1');\nFILE_NAME({},'1970-01-01T00:00:00',(''),(''),'CircuitCraft','CircuitCraft','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n",
            text(name)
        );
        p.out.extend(head.bytes());
        let app =
            p.add("APPLICATION_CONTEXT('core data for automotive mechanical design processes')");
        p.add(format!(
            "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"
        ));
        p.products = [
            p.add(format!("PRODUCT_CONTEXT('',#{app},'mechanical')")),
            p.add(format!(
                "PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"
            )),
        ];
        let mm = p.add("(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))");
        let rad = p.add("(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))");
        let sr = p.add("(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT())");
        let near = p.add(format!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05),#{mm},'distance_accuracy_value','')"
        ));
        p.context = p.add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{near})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad},#{sr})) REPRESENTATION_CONTEXT('',''))"
        ));
        let axis = p.frame(&Frame::WORLD);
        p.last += 1;
        let shape = p.last; // written at the end, when all placements are known
        let product = p.product(name, shape);
        p.root = Shape {
            product,
            shape,
            axis: (axis, Frame::WORLD),
        };
        p
    }
    fn add(&mut self, record: impl std::fmt::Display) -> u32 {
        self.last += 1;
        self.out
            .extend(format!("#{}={record};\n", self.last).bytes());
        self.last
    }
    fn point(&mut self, p: V) -> u32 {
        let [x, y, z] = p.map(num);
        self.add(format!("CARTESIAN_POINT('',({x},{y},{z}))"))
    }
    fn dir(&mut self, d: V) -> u32 {
        let [x, y, z] = d.map(num);
        self.add(format!("DIRECTION('',({x},{y},{z}))"))
    }
    fn frame(&mut self, f: &Frame) -> u32 {
        let (o, z, x) = (self.point(f.o), self.dir(f.z), self.dir(f.x));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }
    /// A product with this shape.
    fn product(&mut self, name: &str, shape: u32) -> u32 {
        let [context, stage] = self.products;
        let name = text(name);
        let p = self.add(format!("PRODUCT({name},{name},'',(#{context}))"));
        self.add(format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{p}))"));
        let f = self.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{p})"));
        let d = self.add(format!("PRODUCT_DEFINITION('design','',#{f},#{stage})"));
        let s = self.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{d})"));
        self.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{s},#{shape})"));
        d
    }
    /// Puts a shape into the assembly.
    pub fn place(&mut self, s: &Shape, name: &str, at: &Frame) {
        let (product, shape) = (self.root.product, self.root.shape);
        let to = self.frame(&at.then(&s.axis.1));
        self.axes.push(to);
        let (n, name) = (self.axes.len(), text(name));
        let usage = self.add(format!(
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE('{n}',{name},'',#{product},#{},{name})",
            s.product
        ));
        let usage = self.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{usage})"));
        let t = self.add(format!(
            "ITEM_DEFINED_TRANSFORMATION('','',#{},#{to})",
            s.axis.0
        ));
        let r = self.add(format!(
            "(REPRESENTATION_RELATIONSHIP('','',#{},#{shape}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{t}) SHAPE_REPRESENTATION_RELATIONSHIP())",
            s.shape
        ));
        self.add(format!(
            "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{r},#{usage})"
        ));
    }
    pub fn finish(mut self) -> Vec<u8> {
        let all = std::iter::once(self.root.axis.0).chain(self.axes);
        let end = format!(
            "#{}=SHAPE_REPRESENTATION('',{},#{});\nENDSEC;\nEND-ISO-10303-21;\n",
            self.root.shape,
            list(all),
            self.context
        );
        self.out.extend(end.bytes());
        self.out
    }

    /// The solids of a plate from z = 0 up to `height`.
    pub fn plate(&mut self, name: &str, faces: &[Face], height: f64, color: [u8; 3]) -> Shape {
        let solids: Vec<u32> = faces.iter().map(|f| self.slab(f, height)).collect();
        let axis = self.frame(&Frame::WORLD);
        let items = list(std::iter::once(axis).chain(solids.iter().copied()));
        let shape = self.add(format!(
            "ADVANCED_BREP_SHAPE_REPRESENTATION('',{items},#{})",
            self.context
        ));
        let [r, g, b] = color.map(|v| num(f64::from(v) / 255.0));
        let c = self.add(format!("COLOUR_RGB('',{r},{g},{b})"));
        let c = self.add(format!("FILL_AREA_STYLE_COLOUR('',#{c})"));
        let c = self.add(format!("FILL_AREA_STYLE('',(#{c}))"));
        let c = self.add(format!("SURFACE_STYLE_FILL_AREA(#{c})"));
        let c = self.add(format!("SURFACE_SIDE_STYLE('',(#{c}))"));
        let c = self.add(format!("SURFACE_STYLE_USAGE(.BOTH.,#{c})"));
        let c = self.add(format!("PRESENTATION_STYLE_ASSIGNMENT((#{c}))"));
        let styled: Vec<u32> = solids
            .iter()
            .map(|s| self.add(format!("STYLED_ITEM('color',(#{c}),#{s})")))
            .collect();
        self.styles(styled, self.context);
        Shape {
            product: self.product(name, shape),
            shape,
            axis: (axis, Frame::WORLD),
        }
    }
    fn styles(&mut self, styled: Vec<u32>, context: u32) {
        if !styled.is_empty() {
            self.add(format!(
                "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',{},#{context})",
                list(styled)
            ));
        }
    }
    fn slab(&mut self, f: &Face, height: f64) -> u32 {
        let (mut sides, mut low, mut high) = (Vec::new(), Vec::new(), Vec::new());
        for ring in std::iter::once(&f.outer).chain(&f.holes) {
            let [a, b] = self.walls(ring, height, &mut sides);
            low.push(a);
            high.push(b);
        }
        let down = Frame::new([0.0; 3], [0.0, 0.0, -1.0], Some(Frame::WORLD.x));
        let up = Frame {
            o: [0.0, 0.0, height],
            ..Frame::WORLD
        };
        for (f, loops) in [(down, low), (up, high)] {
            let f = self.frame(&f);
            let plane = self.add(format!("PLANE('',#{f})"));
            sides.push(self.face(plane, &loops, true));
        }
        let shell = self.add(format!("CLOSED_SHELL('',{})", list(sides)));
        self.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"))
    }
    /// The first ring is the outer one.
    fn face(&mut self, surface: u32, rings: &[Vec<(u32, bool)>], forward: bool) -> u32 {
        let flag = |b: bool| if b { ".T." } else { ".F." };
        let mut bounds = Vec::new();
        for (i, ring) in rings.iter().enumerate() {
            let edges: Vec<u32> = ring
                .iter()
                .map(|(e, d)| self.add(format!("ORIENTED_EDGE('',*,*,#{e},{})", flag(*d))))
                .collect();
            let l = self.add(format!("EDGE_LOOP('',{})", list(edges)));
            let kind = if i == 0 {
                "FACE_OUTER_BOUND"
            } else {
                "FACE_BOUND"
            };
            bounds.push(self.add(format!("{kind}('',#{l},.T.)")));
        }
        self.add(format!(
            "ADVANCED_FACE('',{},#{surface},{})",
            list(bounds),
            flag(forward)
        ))
    }
    fn line(&mut self, a: V, d: V) -> u32 {
        let (o, d) = (self.point(a), self.dir(d));
        let v = self.add(format!("VECTOR('',#{d},1.)"));
        self.add(format!("LINE('',#{o},#{v})"))
    }
    /// Adds the walls along a ring. Returns the ring as seen from below and from above.
    fn walls(
        &mut self,
        ring: &[Curve],
        height: f64,
        sides: &mut Vec<u32>,
    ) -> [Vec<(u32, bool)>; 2] {
        let at = |p: P, z: f64| [p[0], p[1], z];
        let mut corners: Vec<([u32; 2], u32)> = Vec::new();
        for c in ring {
            let v = [0.0, height].map(|z| {
                let p = self.point(at(c.a, z));
                self.add(format!("VERTEX_POINT('',#{p})"))
            });
            let l = self.line(at(c.a, 0.0), Frame::WORLD.z);
            let up = self.add(format!("EDGE_CURVE('',#{},#{},#{l},.T.)", v[0], v[1]));
            corners.push((v, up));
        }
        let mut out = [Vec::new(), Vec::new()];
        for (i, c) in ring.iter().enumerate() {
            let last = (i + 1) % ring.len();
            let ((v, up), (w, next)) = (corners[i], corners[last]);
            // The line ends where the next curve starts, which may be some picometres away.
            let way = sub(at(ring[last].a, 0.0), at(c.a, 0.0));
            let along = Frame::new([0.0; 3], Frame::WORLD.z, Some(way)).x;
            let turned = c.arc.is_none_or(|k| k.sweep > 0.0);
            let edges = [0, 1].map(|k| {
                let z = [0.0, height][k];
                let curve = match c.arc {
                    None => self.line(at(c.a, z), along),
                    Some(a) => {
                        let f = self.frame(&Frame {
                            o: at(a.c, z),
                            ..Frame::WORLD
                        });
                        self.add(format!("CIRCLE('',#{f},{})", num(a.r)))
                    }
                };
                let flag = if turned { ".T." } else { ".F." };
                self.add(format!(
                    "EDGE_CURVE('',#{},#{},#{curve},{flag})",
                    v[k], w[k]
                ))
            });
            let surface = match c.arc {
                None => {
                    let away = [along[1], -along[0], 0.0];
                    let f = self.frame(&Frame::new(at(c.a, 0.0), away, Some(along)));
                    self.add(format!("PLANE('',#{f})"))
                }
                Some(a) => {
                    let f = self.frame(&Frame {
                        o: at(a.c, 0.0),
                        ..Frame::WORLD
                    });
                    self.add(format!("CYLINDRICAL_SURFACE('',#{f},{})", num(a.r)))
                }
            };
            let wall = vec![
                (edges[0], true),
                (next, true),
                (edges[1], false),
                (up, false),
            ];
            sides.push(self.face(surface, &[wall], turned));
            out[0].push((edges[0], false));
            out[1].push((edges[1], true));
        }
        out[0].reverse();
        out
    }

    /// Copies the solids of a file with their products and colors. Nothing is written if that fails.
    pub fn model(&mut self, path: &Path) -> Result<Vec<Shape>, String> {
        let text = crate::bytes(path)?;
        if self.out.len() + text.len() > LARGEST {
            return Err("the STEP file would be too large".into());
        }
        // What this program cannot read completely is not passed on.
        let read = crate::parse(&text, 0.1)?;
        if let Some(why) = read.failed.into_iter().find(|f| f != crate::face::CROSSED) {
            return Err(why);
        }
        drop(read.tris);
        let (length, last) = (self.out.len(), self.last);
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        self.copy(&File::new(&text)?, &name).inspect_err(|_| {
            self.out.truncate(length);
            self.last = last;
        })
    }
    fn copy(&mut self, file: &File, name: &str) -> Result<Vec<Shape>, String> {
        let mut r = reader(file, 0.1);
        let places = r.places();
        let mut below: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
        for p in &places {
            below
                .entry(p.parent)
                .or_default()
                .push((p.child, p.relation));
        }
        let children: BTreeSet<u32> = places.iter().map(|p| p.child).collect();
        // Everything of the assemblies that have a solid.
        let (mut roots, mut shapes, mut relations) = (Vec::new(), BTreeSet::new(), BTreeSet::new());
        for root in r.shapes.keys().filter(|i| !children.contains(i)) {
            let (mut own, mut uses) = (BTreeSet::from([*root]), BTreeSet::new());
            let mut open = vec![*root];
            while let Some(s) = open.pop() {
                for (child, relation) in below.get(&s).into_iter().flatten() {
                    uses.insert(*relation);
                    if own.insert(*child) {
                        open.push(*child);
                    }
                }
            }
            let items = own.iter().filter_map(|s| r.shapes.get(s));
            let mut items = items.flat_map(|s| &s.items);
            let solid = |i: &u32| {
                let kinds = ["BREP", "SHELL", "SURFACE_MODEL", "MAPPED_ITEM"];
                let known = |n: &str| kinds.iter().any(|k| n.contains(k));
                file.get(*i)
                    .is_ok_and(|e| e.0.iter().any(|p| known(p.name)))
            };
            if items.any(solid) {
                roots.push(*root);
                shapes.extend(own);
                relations.extend(uses);
            }
        }
        let mut wanted: Vec<u32> = shapes.iter().chain(&relations).copied().collect();
        let mut products = HashMap::new();
        for (id, e) in file.all(|n| n == "SHAPE_DEFINITION_REPRESENTATION") {
            let product = || {
                let of = file.get(e.first().id(0).ok()?).ok()?;
                let of = of.part("PRODUCT_DEFINITION_SHAPE")?.id(2).ok()?;
                let known = file.get(of).ok()?.name().starts_with("PRODUCT_DEFINITION");
                known.then_some(of)
            };
            if let (Some(p), Ok(shape)) = (product(), e.first().id(1))
                && shapes.contains(&shape)
            {
                wanted.push(id);
                products.entry(shape).or_insert(p);
            }
        }
        for (id, e) in file.all(|n| n == "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
            if e.first().id(0).is_ok_and(|r| relations.contains(&r)) {
                wanted.push(id);
            }
        }
        let mut all = closure(file, wanted, &BTreeSet::new())?;
        let mut styled = Vec::new();
        for (id, e) in file.all(|n| n.ends_with("STYLED_ITEM")) {
            // A color that cannot be read is left out.
            if e.first().id(2).is_ok_and(|i| all.contains(&i))
                && let Ok(more) = closure(file, vec![id], &all)
            {
                styled.push(id);
                all.extend(more);
            }
        }
        let number: HashMap<u32, u32> = all.iter().copied().zip(self.last + 1..).collect();
        self.last += all.len() as u32;
        let title = |shape: &u32| -> Option<u32> {
            let d = file.get(*products.get(shape)?).ok()?;
            let f = file.get(d.first().id(2).ok()?).ok()?;
            f.first().id(2).ok()
        };
        let titles: BTreeSet<u32> = roots.iter().filter_map(title).collect();
        for id in &all {
            let e = file.get(*id)?;
            self.out.extend(format!("#{}=", number[id]).bytes());
            let from = self.out.len();
            file.copy(*id, |i| number.get(&i).copied(), &mut self.out)
                .ok_or_else(|| format!("#{id} is not written correctly"))?;
            // Many files call their product "Open CASCADE STEP translator"; two types are only in AP203.
            let new = match e.name() {
                "PRODUCT" if titles.contains(id) => {
                    let of = e.first().ids(3).filter_map(|i| number.get(&i).copied());
                    let (name, of) = (text(name), list(of));
                    Some(format!("PRODUCT({name},{name},'',{of})"))
                }
                n @ ("MECHANICAL_CONTEXT" | "DESIGN_CONTEXT") => {
                    let rest = String::from_utf8_lossy(&self.out[from + n.len()..]);
                    let n = if n == "DESIGN_CONTEXT" {
                        "PRODUCT_DEFINITION_CONTEXT"
                    } else {
                        "PRODUCT_CONTEXT"
                    };
                    Some(format!("{n}{rest}"))
                }
                _ => None,
            };
            if let Some(new) = new {
                self.out.truncate(from);
                self.out.extend(new.bytes());
            }
            self.out.extend(b";\n");
        }
        let mut out = Vec::new();
        for (i, root) in roots.iter().enumerate() {
            let shape = &r.shapes[root];
            let axis = shape.items.iter().find_map(|i| {
                let known = file.get(*i).ok()?.name() == "AXIS2_PLACEMENT_3D";
                Some((
                    *number.get(i)?,
                    r.frame(*i, shape.unit).ok().filter(|_| known)?,
                ))
            });
            let axis = axis.unwrap_or_else(|| (self.frame(&Frame::WORLD), Frame::WORLD));
            let product = match products.get(root) {
                Some(p) => number[p],
                None => self.product(name, number[root]),
            };
            if i == 0 {
                let context = shape.context.and_then(|c| number.get(&c).copied());
                let styled = styled.iter().map(|s| number[s]).collect();
                self.styles(styled, context.unwrap_or(self.context));
            }
            out.push(Shape {
                product,
                shape: number[root],
                axis,
            });
        }
        if out.is_empty() {
            return Err("no solid in the file".into());
        }
        Ok(out)
    }
}
/// The records and all they refer to, less the known ones.
fn closure(
    file: &File,
    mut open: Vec<u32>,
    known: &BTreeSet<u32>,
) -> Result<BTreeSet<u32>, String> {
    let mut all = BTreeSet::new();
    while let Some(id) = open.pop() {
        if !known.contains(&id) && all.insert(id) {
            for p in &file.get(id)?.0 {
                p.args.iter().for_each(|v| v.refs(&mut open));
            }
        }
    }
    Ok(all)
}
