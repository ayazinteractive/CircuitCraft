//! Calculated traces such as `v(out)-v(in)` or `db(v(out)/v(in))`.
//! Values are complex, because AC results are: |a - b| is not |a| - |b|.

use crate::RunData;

type C = (f64, f64);
const LENGTH: usize = 400;
const DEPTH: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Func {
    Db,
    Abs,
    Phase,
    Re,
    Im,
    Sqrt,
    Exp,
    Ln,
    Log10,
}
const FUNCS: [(&str, Func); 11] = [
    ("db", Func::Db),
    ("abs", Func::Abs),
    ("mag", Func::Abs),
    ("ph", Func::Phase),
    ("phase", Func::Phase),
    ("re", Func::Re),
    ("im", Func::Im),
    ("sqrt", Func::Sqrt),
    ("exp", Func::Exp),
    ("ln", Func::Ln),
    ("log10", Func::Log10),
];
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Num(f64),
    /// Index into `Expr::names`.
    Signal(usize),
    Neg(Box<Node>),
    Two(char, Box<(Node, Node)>),
    Call(Func, Box<Node>),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    /// Powers of volt and ampere.
    Power(i32, i32),
    Fixed(&'static str),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    root: Node,
    /// The signals it needs, such as "v(out)", in lower case.
    pub names: Vec<String>,
}

struct Parser<'a> {
    rest: &'a str,
    names: Vec<String>,
    depth: usize,
}
impl Parser<'_> {
    fn next(&mut self) -> Option<char> {
        self.rest = self.rest.trim_start();
        self.rest.chars().next()
    }
    fn take(&mut self, wanted: &[char]) -> Option<char> {
        let c = self.next().filter(|c| wanted.contains(c))?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }
    fn chain(
        &mut self,
        ops: &[char],
        part: fn(&mut Self) -> Result<Node, String>,
    ) -> Result<Node, String> {
        let mut a = part(self)?;
        while let Some(op) = self.take(ops) {
            a = Node::Two(op, Box::new((a, part(self)?)));
        }
        Ok(a)
    }
    fn sum(&mut self) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > DEPTH {
            return Err("The expression is nested too deeply".into());
        }
        let r = self.chain(&['+', '-'], |p| p.chain(&['*', '/'], Self::item));
        self.depth -= 1;
        r
    }
    fn close(&mut self) -> Result<(), String> {
        self.take(&[')'])
            .map(|_| ())
            .ok_or_else(|| "A \")\" is missing".into())
    }
    fn item(&mut self) -> Result<Node, String> {
        let mut minus = false;
        while self.take(&['-']).is_some() {
            minus = !minus;
        }
        let node = self.plain()?;
        Ok(if minus {
            Node::Neg(Box::new(node))
        } else {
            node
        })
    }
    fn plain(&mut self) -> Result<Node, String> {
        let Some(c) = self.next() else {
            return Err("The expression ends too early".into());
        };
        if self.take(&['(']).is_some() {
            let inner = self.sum()?;
            self.close()?;
            return Ok(inner);
        }
        if c.is_ascii_digit() || c == '.' {
            return self.number();
        }
        let end = self
            .rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(self.rest.len());
        let word = self.rest[..end].to_lowercase();
        let known = FUNCS.iter().find(|f| f.0 == word);
        self.rest = self.rest[end..].trim_start();
        if !self.rest.starts_with('(') {
            return Err(format!(
                "\"{}\" is not known here. Write a signal as v(net) or i(part.pin).",
                if word.is_empty() { c.to_string() } else { word }
            ));
        }
        if word == "v" || word == "i" {
            return self.signal(&word);
        }
        let Some((_, f)) = known else {
            return Err(format!("There is no function \"{word}\""));
        };
        self.rest = &self.rest[1..];
        let inner = self.sum()?;
        self.close()?;
        Ok(Node::Call(*f, Box::new(inner)))
    }
    /// A net name may hold any character, also brackets in pairs.
    fn signal(&mut self, kind: &str) -> Result<Node, String> {
        let mut open = 0;
        for (i, c) in self.rest.char_indices() {
            open += i32::from(c == '(') - i32::from(c == ')');
            if open == 0 {
                let name = self.rest[1..i].trim().to_lowercase();
                self.rest = &self.rest[i + 1..];
                if kind == "v" && (name == "0" || name == "gnd") {
                    return Ok(Node::Num(0.0));
                }
                let name = format!("{kind}({name})");
                let at = self.names.iter().position(|n| *n == name);
                return Ok(Node::Signal(at.unwrap_or_else(|| {
                    self.names.push(name);
                    self.names.len() - 1
                })));
            }
        }
        Err("A \")\" is missing".into())
    }
    fn number(&mut self) -> Result<Node, String> {
        let b = self.rest.as_bytes();
        let digits = |mut i: usize| {
            while b.get(i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
                i += 1;
            }
            i
        };
        let mut end = digits(0);
        if matches!(b.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
            if b.get(end + 1 + sign).is_some_and(u8::is_ascii_digit) {
                end = digits(end + 1 + sign);
            }
        }
        while let Some(c) = self.rest[end..]
            .chars()
            .next()
            .filter(|c| c.is_alphabetic())
        {
            end += c.len_utf8();
        }
        let text = &self.rest[..end];
        let v = number(text).ok_or_else(|| format!("\"{text}\" is not a number"))?;
        self.rest = &self.rest[end..];
        Ok(Node::Num(v))
    }
}

pub fn parse(text: &str) -> Result<Expr, String> {
    if text.trim().is_empty() {
        return Err("Type an expression such as v(out)-v(in)".into());
    }
    if text.len() > LENGTH {
        return Err(format!("The expression is longer than {LENGTH} characters"));
    }
    let mut p = Parser {
        rest: text,
        names: Vec::new(),
        depth: 0,
    };
    let root = p.sum()?;
    if let Some(c) = p.next() {
        return Err(format!("\"{c}\" is not expected here"));
    }
    Ok(Expr {
        root,
        names: p.names,
    })
}

fn div(a: C, b: C) -> C {
    let d = b.0 * b.0 + b.1 * b.1;
    ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
}
impl Expr {
    /// `signal(k)` is the value of `names[k]`.
    pub fn at(&self, signal: &dyn Fn(usize) -> C) -> C {
        eval(&self.root, signal)
    }
    /// The result has no phase even if the signals do, like `db(...)`.
    pub fn real(&self) -> bool {
        real(&self.root)
    }
    pub fn unit(&self) -> String {
        let name = |k: &usize| self.names.get(*k).is_some_and(|n| n.starts_with('i'));
        match unit(&self.root, &name) {
            Unit::Fixed(u) => u.into(),
            Unit::Power(1, 0) => "V".into(),
            Unit::Power(0, 1) => "A".into(),
            Unit::Power(1, 1) => "W".into(),
            Unit::Power(1, -1) => "Ω".into(),
            Unit::Power(-1, 1) => "S".into(),
            _ => String::new(),
        }
    }
}
fn eval(n: &Node, s: &dyn Fn(usize) -> C) -> C {
    match n {
        Node::Num(v) => (*v, 0.0),
        Node::Signal(k) => s(*k),
        Node::Neg(a) => {
            let a = eval(a, s);
            (-a.0, -a.1)
        }
        Node::Two(op, ab) => {
            let (a, b) = (eval(&ab.0, s), eval(&ab.1, s));
            match op {
                '+' => (a.0 + b.0, a.1 + b.1),
                '-' => (a.0 - b.0, a.1 - b.1),
                '*' => (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0),
                _ => div(a, b),
            }
        }
        Node::Call(f, a) => {
            let a = eval(a, s);
            let (mag, angle) = (a.0.hypot(a.1), a.1.atan2(a.0));
            let polar = |m: f64, t: f64| (m * t.cos(), m * t.sin());
            match f {
                Func::Db => (20.0 * mag.log10(), 0.0),
                Func::Abs => (mag, 0.0),
                Func::Phase => (angle.to_degrees(), 0.0),
                Func::Re => (a.0, 0.0),
                Func::Im => (a.1, 0.0),
                // Of a negative real number there is none: a gap is better than half of an answer.
                Func::Sqrt if a.1 == 0.0 => (a.0.sqrt(), 0.0),
                Func::Sqrt => polar(mag.sqrt(), angle / 2.0),
                Func::Exp => polar(a.0.exp(), a.1),
                Func::Ln if a.1 == 0.0 => (a.0.ln(), 0.0),
                Func::Ln => (mag.ln(), angle),
                Func::Log10 if a.1 == 0.0 => (a.0.log10(), 0.0),
                Func::Log10 => (mag.log10(), angle / std::f64::consts::LN_10),
            }
        }
    }
}
fn real(n: &Node) -> bool {
    match n {
        Node::Num(_) => true,
        Node::Signal(_) => false,
        Node::Neg(a) => real(a),
        Node::Two(_, ab) => real(&ab.0) && real(&ab.1),
        Node::Call(Func::Db | Func::Abs | Func::Phase | Func::Re | Func::Im, _) => true,
        Node::Call(_, a) => real(a),
    }
}
fn unit(n: &Node, current: &dyn Fn(&usize) -> bool) -> Unit {
    const NONE: Unit = Unit::Power(0, 0);
    match n {
        Node::Num(_) => NONE,
        Node::Signal(k) if current(k) => Unit::Power(0, 1),
        Node::Signal(_) => Unit::Power(1, 0),
        Node::Neg(a) => unit(a, current),
        Node::Two(op, ab) => match (op, unit(&ab.0, current), unit(&ab.1, current)) {
            ('*', Unit::Power(a, b), Unit::Power(c, d)) => Unit::Power(a + c, b + d),
            ('/', Unit::Power(a, b), Unit::Power(c, d)) => Unit::Power(a - c, b - d),
            // A plain number takes the unit of the other side: v(out)-2.5
            (_, a, b) if a == b || b == NONE => a,
            (_, NONE, b) if *op != '/' => b,
            _ => NONE,
        },
        Node::Call(Func::Db, _) => Unit::Fixed("dB"),
        Node::Call(Func::Phase, _) => Unit::Fixed("°"),
        Node::Call(Func::Abs | Func::Re | Func::Im, a) => unit(a, current),
        Node::Call(..) => NONE,
    }
}

/// A SPICE number: m = milli, meg = mega.
pub fn number(s: &str) -> Option<f64> {
    let s = s.trim().to_lowercase().replace('µ', "u");
    let units = [
        ("meg", 1e6),
        ("t", 1e12),
        ("g", 1e9),
        ("k", 1e3),
        ("m", 1e-3),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
    ];
    let (digits, k) = units
        .iter()
        .find_map(|(u, k)| s.strip_suffix(u).map(|d| (d, *k)))
        .unwrap_or((&s, 1.0));
    let v = digits.trim().parse::<f64>().ok()? * k;
    v.is_finite().then_some(v)
}

/// A gap instead of an infinity, so one zero in a logarithm does not flatten the whole plot.
pub fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { f64::NAN }
}
/// Unit, values and, for a complex result, the phase in degrees.
pub type Calculated = (String, Vec<f64>, Option<Vec<f64>>);
/// A result of the run by its name, or an expression of them.
pub fn calculate(d: &RunData, text: &str) -> Result<Calculated, String> {
    let own = text.trim().to_lowercase();
    // These are no expressions: densities of noise.
    if let Some(y) = d.vectors.get(&own).filter(|_| !own.contains('(')) {
        return Ok(("V/√Hz".into(), y.clone(), None));
    }
    let e = parse(text)?;
    let missing = |n: &String| format!("There is no result {n} in this run");
    let find = |n: &String| {
        let y = d.vectors.get(n).ok_or_else(|| missing(n))?;
        Ok((y.as_slice(), d.phase.get(n).map(Vec::as_slice)))
    };
    let from = e.names.iter().map(find);
    let from = from.collect::<Result<Vec<_>, String>>()?;
    let at = |i: usize| {
        e.at(&|k| {
            let (y, phase) = from[k];
            let m = y.get(i).copied().unwrap_or(f64::NAN);
            let Some(p) = phase.and_then(|p| p.get(i)) else {
                return (m, 0.0);
            };
            let (sin, cos) = p.to_radians().sin_cos();
            (m * cos, m * sin)
        })
    };
    let points = (0..d.x.len()).map(at);
    let (y, phase) = if d.phase.is_empty() || e.real() {
        (points.map(|v| finite(v.0)).collect::<Vec<_>>(), None)
    } else {
        let (m, p) = points
            .map(|v| (finite(v.0.hypot(v.1)), finite(v.1.atan2(v.0).to_degrees())))
            .unzip();
        (m, Some(p))
    };
    if y.iter().all(|v| v.is_nan()) {
        return Err("It has no value anywhere: check for a division by zero or a logarithm".into());
    }
    Ok((e.unit(), y, phase))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn calc(text: &str, values: &[(&str, C)]) -> C {
        let e = parse(text).unwrap_or_else(|m| panic!("{text}: {m}"));
        e.at(&|k| values.iter().find(|v| v.0 == e.names[k]).unwrap().1)
    }
    #[test]
    fn arithmetic_and_order() {
        for (text, want) in [
            ("1+2*3", 7.0),
            ("(1+2)*3", 9.0),
            ("8-2-1", 5.0),
            ("8/2/2", 2.0),
            ("-2*-3", 6.0),
            ("2k+1meg", 1_002_000.0),
            ("1.5e-3*2E3", 3.0),
            ("4.7u*1e6", 4.7),
            ("sqrt(16)+log10(100)", 6.0),
            ("ln(exp(2))", 2.0),
            ("db(10)", 20.0),
        ] {
            assert!((calc(text, &[]).0 - want).abs() < 1e-9, "{text}");
        }
    }
    #[test]
    fn signals_are_complex() {
        let v = [("v(out)", (0.0, 1.0)), ("v(in)", (1.0, 0.0))];
        // 90° apart: the difference is sqrt(2), not 0.
        let d = calc("abs(V(OUT) - v( in ))", &v).0;
        assert!((d - 2.0_f64.sqrt()).abs() < 1e-12);
        assert!((calc("ph(v(out)/v(in))", &v).0 - 90.0).abs() < 1e-12);
        assert_eq!(calc("v(out)*v(gnd)", &v), (0.0, 0.0));
        let odd = [("v(net-(r1-pad1))", (2.0, 0.0)), ("i(r1.1)", (3.0, 0.0))];
        assert_eq!(calc("v(Net-(R1-Pad1))*i(R1.1)", &odd).0, 6.0);
    }
    #[test]
    fn units_and_phase() {
        for (text, unit, real) in [
            ("v(a)-v(b)", "V", false),
            ("v(a)*i(r1.1)", "W", false),
            ("v(a)/i(r1.1)", "Ω", false),
            ("v(a)/v(b)", "", false),
            ("2*v(a)-2.5", "V", false),
            ("db(v(a)/v(b))", "dB", true),
            ("ph(v(a))+180", "°", true),
            ("abs(i(r1.1))", "A", true),
        ] {
            let e = parse(text).unwrap();
            assert_eq!((e.unit().as_str(), e.real()), (unit, real), "{text}");
        }
    }
    #[test]
    fn bad_input_is_refused_with_a_reason() {
        let deep = "(".repeat(300);
        let minus = "-".repeat(LENGTH) + "1";
        for text in [
            "", "v(out", "v(out)-", "1 2", "foo(1)", "out", "2x", "1..2", "v(a))", "é(1)", "$",
            &deep, &minus,
        ] {
            let e = parse(text).unwrap_err();
            assert!(!e.is_empty(), "{text}");
        }
        assert_eq!(calc(&("-".repeat(LENGTH - 2) + "1"), &[]).0, 1.0);
    }
}
