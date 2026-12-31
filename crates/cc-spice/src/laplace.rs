//! LAPLACE sources, which ngspice does not have: a transfer function that is a fraction of polynomials in s becomes
//! integrators and differentiators of capacitors and controlled sources with exactly that function.
use crate::expr::number;

/// In the name of every node and device that is made here; the results leave them out.
pub(crate) const MARK: &str = "cclap_";
/// Of the polynomials: above it their coefficients say nothing in double precision.
const ORDER: usize = 12;
/// Characters of a function, and of one coefficient.
const LENGTH: usize = 4000;

#[derive(Clone, Debug, PartialEq)]
enum Ast {
    Num(f64),
    /// A parameter, or "s".
    Name(String),
    Call(String, Vec<Ast>),
    Two(char, Box<(Ast, Ast)>),
}
use Ast::{Call, Name, Num, Two};
fn two(op: char, a: Ast, b: Ast) -> Ast {
    match (op, &a, &b) {
        ('+', Num(a), Num(b)) => Num(a + b),
        ('-', Num(a), Num(b)) => Num(a - b),
        ('*', Num(a), Num(b)) => Num(a * b),
        ('/', Num(a), Num(b)) => Num(a / b),
        ('^', Num(a), Num(b)) => Num(a.powf(*b)),
        ('*', Num(0.0), _) | ('*', _, Num(0.0)) | ('/', Num(0.0), _) => Num(0.0),
        ('+', Num(0.0), _) | ('*', Num(1.0), _) => b,
        ('+' | '-', _, Num(0.0)) | ('*' | '/' | '^', _, Num(1.0)) => a,
        _ => Two(op, Box::new((a, b))),
    }
}
impl Ast {
    fn has_s(&self) -> bool {
        match self {
            Num(_) => false,
            Name(n) => n == "s",
            Call(_, all) => all.iter().any(Ast::has_s),
            Two(_, ab) => ab.0.has_s() || ab.1.has_s(),
        }
    }
    fn is_zero(&self) -> bool {
        *self == Num(0.0)
    }
    fn text(&self) -> String {
        match self {
            Num(v) => format!("({v:e})"),
            Name(n) => n.clone(),
            Call(f, all) => {
                let all: Vec<_> = all.iter().map(Ast::text).collect();
                format!("{f}({})", all.join(","))
            }
            Two('^', ab) => format!("({}**{})", ab.0.text(), ab.1.text()),
            Two(op, ab) => format!("({}{op}{})", ab.0.text(), ab.1.text()),
        }
    }
    /// The value at `s`. Parameters and functions get some number from 1 to 2 that depends only on what they are:
    /// enough to see whether two formulas are the same.
    fn at(&self, s: C) -> C {
        match self {
            Num(v) => (*v, 0.0),
            Name(n) if n == "s" => s,
            Name(n) => (some(n, &[]), 0.0),
            Call(f, all) => {
                let all: Vec<_> = all.iter().map(|a| a.at(s).0).collect();
                let known = match (f.as_str(), &all[..]) {
                    ("exp", [a]) => a.exp(),
                    ("ln", [a]) => a.ln(),
                    ("abs", [a]) => a.abs(),
                    _ => some(f, &all),
                };
                (known, 0.0)
            }
            Two(op, ab) => {
                let (a, b) = (ab.0.at(s), ab.1.at(s));
                match op {
                    '+' => (a.0 + b.0, a.1 + b.1),
                    '-' => (a.0 - b.0, a.1 - b.1),
                    '*' => mul(a, b),
                    '/' => {
                        let d = b.0 * b.0 + b.1 * b.1;
                        mul(a, (b.0 / d, -b.1 / d))
                    }
                    _ if ab.0.has_s() => {
                        let one = mul((1.0, 0.0), (1.0, 0.0));
                        let n = b.0.abs() as usize;
                        let p = std::iter::repeat_n(a, n).fold(one, mul);
                        let d = p.0 * p.0 + p.1 * p.1;
                        if b.0 < 0.0 { (p.0 / d, -p.1 / d) } else { p }
                    }
                    _ => (a.0.powf(b.0), 0.0),
                }
            }
        }
    }
}
type C = (f64, f64);
fn mul(a: C, b: C) -> C {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}
fn some(name: &str, of: &[f64]) -> f64 {
    let bytes = name.bytes().map(u64::from);
    let h = bytes
        .chain(of.iter().map(|v| v.to_bits()))
        .fold(17_u64, |h, b| {
            (h ^ b).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23)
        });
    1.0 + (h >> 12) as f64 / (1_u64 << 52) as f64
}

struct Parser<'a> {
    rest: &'a str,
    depth: usize,
}
impl Parser<'_> {
    fn next(&mut self) -> char {
        self.rest = self.rest.trim_start();
        self.rest.chars().next().unwrap_or('\0')
    }
    fn take(&mut self, word: &str) -> bool {
        self.next();
        let rest = self.rest.strip_prefix(word);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }
    fn sum(&mut self) -> Result<Ast, String> {
        self.depth += 1;
        if self.depth > 40 {
            return Err("it is nested too deeply".into());
        }
        let mut a = self.product()?;
        while let Some(op) = ['+', '-'].into_iter().find(|c| *c == self.next()) {
            self.rest = &self.rest[1..];
            a = two(op, a, self.product()?);
        }
        self.depth -= 1;
        Ok(a)
    }
    fn product(&mut self) -> Result<Ast, String> {
        let mut a = self.signed()?;
        while let Some(op) = ['*', '/'].into_iter().find(|c| *c == self.next()) {
            self.rest = &self.rest[1..];
            a = two(op, a, self.signed()?);
        }
        Ok(a)
    }
    /// A sign binds less than a power: -s^2 is -(s^2).
    fn signed(&mut self) -> Result<Ast, String> {
        let mut minus = false;
        loop {
            if self.take("-") {
                minus = !minus;
            } else if !self.take("+") {
                break;
            }
        }
        let a = self.power()?;
        Ok(if minus { two('*', Num(-1.0), a) } else { a })
    }
    fn power(&mut self) -> Result<Ast, String> {
        let a = self.item()?;
        if !self.take("**") && !self.take("^") {
            return Ok(a);
        }
        let minus = self.take("-");
        let b = self.item()?;
        if matches!(self.next(), '^') || self.rest.starts_with("**") {
            return Err("a power of a power needs brackets".into());
        }
        Ok(two('^', a, if minus { two('*', Num(-1.0), b) } else { b }))
    }
    fn item(&mut self) -> Result<Ast, String> {
        for (open, close) in [("(", ")"), ("{", "}")] {
            if self.take(open) {
                let a = self.sum()?;
                return match self.take(close) {
                    true => Ok(a),
                    false if "\0)}".contains(self.next()) => {
                        Err(format!("a \"{close}\" is missing"))
                    }
                    false => Err(format!("\"{}\" is not expected in it", self.next())),
                };
            }
        }
        let c = self.next();
        let word = |c: char| c.is_ascii_alphanumeric() || "_.".contains(c);
        let mut end = self.rest.find(|c| !word(c)).unwrap_or(self.rest.len());
        if c.is_ascii_digit() || c == '.' {
            // The sign of an exponent.
            let e = self.rest[..end].ends_with(['e', 'E']);
            if e && self.rest[end..].starts_with(['+', '-']) {
                let tail = &self.rest[end + 1..];
                end += 1 + tail.find(|c| !word(c)).unwrap_or(tail.len());
            }
            let text = &self.rest[..end];
            self.rest = &self.rest[end..];
            // The unit after a number is not read: 10nF.
            let v = (1..=text.len()).rev().find_map(|n| {
                let units = text[n..].bytes().all(|b| b.is_ascii_alphabetic());
                Some((number(&text[..n]).filter(|_| units)?, n))
            });
            let (v, n) = v.ok_or(format!("\"{text}\" is not a number"))?;
            // Seconds, or a forgotten "*"? As a unit it would leave the pole out.
            if text[n..].contains(['s', 'S']) {
                let number = &text[..n];
                return Err(format!(
                    "\"{text}\" is unclear: write {number}*s, or {number} without a unit"
                ));
            }
            return Ok(Num(v));
        }
        if !c.is_ascii_alphabetic() && c != '_' {
            return Err(match c {
                '\0' | ')' | '}' => "it ends too early".into(),
                c => format!("\"{c}\" is not expected in it"),
            });
        }
        let name = self.rest[..end].to_ascii_lowercase();
        self.rest = &self.rest[end..];
        if !self.take("(") {
            return Ok(match name.as_str() {
                "pi" => Num(std::f64::consts::PI),
                _ => Name(name),
            });
        }
        let mut all = vec![self.sum()?];
        while self.take(",") {
            all.push(self.sum()?);
        }
        if !self.take(")") {
            return Err("a \")\" is missing".into());
        }
        Ok(match (name.as_str(), &all[..]) {
            ("pow" | "pwr", [a, b]) if a.has_s() => two('^', a.clone(), b.clone()),
            _ => Call(name, all),
        })
    }
}

/// Coefficients, the one of s^0 first; the last one is not zero.
type Poly = Vec<Ast>;
fn plus(a: &Poly, b: &Poly) -> Poly {
    let at = |p: &Poly, i: usize| p.get(i).cloned().unwrap_or(Num(0.0));
    let mut out: Poly = (0..a.len().max(b.len()))
        .map(|i| two('+', at(a, i), at(b, i)))
        .collect();
    while out.last().is_some_and(Ast::is_zero) {
        out.pop();
    }
    out
}
fn times(a: &Poly, b: &Poly) -> Result<Poly, String> {
    if a.len() + b.len() > ORDER + 2 {
        return Err(format!("its order is above {ORDER}"));
    }
    let mut out = Poly::new();
    for (i, x) in a.iter().enumerate() {
        let row = b.iter().map(|y| two('*', x.clone(), y.clone()));
        out = plus(&out, &std::iter::repeat_n(Num(0.0), i).chain(row).collect());
    }
    if out.iter().any(|c| c.text().len() > LENGTH) {
        return Err("its coefficients are too long; give the parameters as numbers".into());
    }
    Ok(out)
}
/// Numerator and denominator.
type Ratio = (Poly, Poly);
fn ratio(a: &Ast) -> Result<Ratio, String> {
    let one = || vec![Num(1.0)];
    if !a.has_s() {
        return Ok((plus(&vec![a.clone()], &Poly::new()), one()));
    }
    let not = |what: &str| {
        Err(format!(
            "{what}, so it is not a fraction of polynomials in s, which is all that can be simulated"
        ))
    };
    match a {
        Num(_) | Name(_) => Ok((vec![Num(0.0), Num(1.0)], one())),
        Call(f, _) if f == "exp" => not("exp() of s is a delay (a T element is one)"),
        Call(f, _) => not(&format!("{f}() of s has no exact circuit")),
        Two('^', ab) => {
            let n = match ab.1 {
                Num(n) if n.fract() == 0.0 && n.abs() <= ORDER as f64 => n,
                Num(n) if n.fract() == 0.0 => return Err(format!("its order is above {ORDER}")),
                _ => return not("a power of s that is not a whole number has no exact circuit"),
            };
            let (p, q) = ratio(&ab.0)?;
            let mut out = (one(), one());
            for _ in 0..n.abs() as usize {
                out = (times(&out.0, &p)?, times(&out.1, &q)?);
            }
            Ok(if n < 0.0 { (out.1, out.0) } else { out })
        }
        Two(op, ab) => {
            let ((a, b), (c, d)) = (ratio(&ab.0)?, ratio(&ab.1)?);
            match op {
                '*' => Ok((times(&a, &c)?, times(&b, &d)?)),
                '/' => Ok((times(&a, &d)?, times(&b, &c)?)),
                _ => {
                    let sign = if *op == '-' { -1.0 } else { 1.0 };
                    let c = times(&c, &vec![Num(sign)])?;
                    if b == d {
                        return Ok((plus(&a, &c), b));
                    }
                    Ok((plus(&times(&a, &d)?, &times(&c, &b)?), times(&b, &d)?))
                }
            }
        }
    }
}

/// The frequency scale as a number whose root it is, and that root.
struct Scale(Ast, f64);
impl Scale {
    fn power(&self, k: i32) -> Ast {
        let p = f64::from(k) / self.1;
        match &self.0 {
            _ if k == 0 => Num(1.0),
            Num(v) => Num(v.abs().powf(p)),
            v => {
                let ln = Call("ln".into(), vec![Call("abs".into(), vec![v.clone()])]);
                Call("exp".into(), vec![two('*', ln, Num(p))])
            }
        }
    }
}
/// The function with coefficients near 1, in steps of `s / scale`.
struct Network {
    top: Poly,
    bottom: Poly,
    scale: Scale,
}
fn network(text: &str) -> Result<Network, String> {
    if text.len() > LENGTH {
        return Err("it is too long".into());
    }
    let mut p = Parser {
        rest: text,
        depth: 0,
    };
    let whole = p.sum()?;
    if p.next() != '\0' {
        return Err(format!("\"{}\" is not expected in it", p.next()));
    }
    let (mut top, mut bottom) = ratio(&whole)?;
    while top.first().is_some_and(Ast::is_zero) && bottom.first().is_some_and(Ast::is_zero) {
        top.remove(0);
        bottom.remove(0);
    }
    let low = |p: &Poly| p.iter().position(|c| !c.is_zero());
    let Some(j) = low(&bottom) else {
        return Err("it divides by zero".into());
    };
    let (n, m) = (bottom.len() - 1, top.len().saturating_sub(1));
    let l = low(&top).unwrap_or_default();
    let of = |p: &Poly, i: usize| p.get(i).cloned().unwrap_or(Num(1.0));
    let root = |a, b, n: usize| Scale(two('/', a, b), n as f64);
    let scale = match () {
        _ if n > j => root(of(&bottom, j), of(&bottom, n), n - j),
        _ if n > 0 => root(of(&top, 0), of(&bottom, n), n),
        _ if m > l => root(of(&top, l), of(&top, m), m - l),
        _ if m > 0 => root(of(&bottom, 0), of(&top, m), m),
        _ => root(Num(1.0), Num(1.0), 1),
    };
    let scaled = |p: &Poly| -> Poly {
        let one = |(k, c): (usize, &Ast)| {
            let c = two('/', c.clone(), of(&bottom, j));
            two('*', c, scale.power(k as i32 - j as i32))
        };
        p.iter().enumerate().map(one).collect()
    };
    let out = Network {
        top: scaled(&top),
        bottom: scaled(&bottom),
        scale,
    };
    out.check(&whole)?;
    Ok(out)
}
impl Network {
    /// Is it the function that was asked for? Compared at frequencies around its own.
    fn check(&self, whole: &Ast) -> Result<(), String> {
        let w = self.scale.power(1).at((0.0, 0.0)).0;
        let value = |p: &Poly, x: C| {
            p.iter().rev().fold((0.0, 0.0), |sum, c| {
                let (v, sum) = (c.at((0.0, 0.0)), mul(sum, x));
                (sum.0 + v.0, sum.1 + v.1)
            })
        };
        let pairs = [0.01, 0.17, 0.9, 1.3, 7.0, 100.0].map(|f| {
            let (a, b) = (value(&self.top, (0.0, f)), value(&self.bottom, (0.0, f)));
            let d = b.0 * b.0 + b.1 * b.1;
            (mul(a, (b.0 / d, -b.1 / d)), whole.at((0.0, f * w)))
        });
        let most = pairs
            .iter()
            .fold(0.0, |m: f64, p| m.max(p.1.0.hypot(p.1.1)));
        let good = pairs.iter().all(|(a, b)| {
            let off = (a.0 - b.0).hypot(a.1 - b.1);
            off <= 1e-6 * b.0.hypot(b.1) + 1e-12 * most
        });
        let why = "its coefficients cannot be told apart from zero or infinity, so a circuit of it would be wrong";
        good.then_some(()).ok_or(why.into())
    }
    /// `input` is what stands after the nodes of the source that reads it.
    fn cards(&self, element: char, name: &str, out: &str, input: &str) -> Vec<String> {
        let id: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let p = format!("{MARK}{id}_");
        let curly = |a: &Ast| match a {
            Num(v) => format!("{v:e}"),
            a => format!("{{{}}}", a.text()),
        };
        let (n, m) = (self.bottom.len() - 1, self.top.len().saturating_sub(1));
        let mut all = vec![format!("E{p}u {p}u 0 {input}")];
        let low = self.bottom.iter().position(|a| !a.is_zero()).unwrap_or(0);
        let last = self.bottom.last().cloned().unwrap_or(Num(1.0));
        // x[n] is the input less the lower powers, over the highest coefficient.
        let gain = curly(&two('/', Num(1.0), last.clone()));
        all.push(format!("G{p}i 0 {p}x{n} {p}u 0 {gain}"));
        all.push(format!("G{p}l {p}x{n} 0 {p}x{n} 0 1"));
        let c = curly(&two('*', Num(1.0), self.scale.power(-1)));
        for (k, a) in self.bottom.iter().enumerate().take(n) {
            if !a.is_zero() {
                let a = curly(&two('/', a.clone(), last.clone()));
                all.push(format!("G{p}a{k} {p}x{n} 0 {p}x{k} 0 {a}"));
            }
            // An integrator of the next one.
            all.push(format!("G{p}n{k} 0 {p}x{k} {p}x{} 0 1", k + 1));
            all.push(format!("C{p}c{k} {p}x{k} 0 {c}"));
            if k < low {
                // 1/s has no value at DC: the leak makes it 1e12 there.
                all.push(format!("G{p}k{k} {p}x{k} 0 {p}x{k} 0 1e-12"));
            }
        }
        for k in n + 1..=m {
            // Buffered, so that the capacitor does not load what it reads.
            all.push(format!("E{p}e{k} {p}e{k} 0 {p}x{} 0 1", k - 1));
            all.push(format!("C{p}c{k} {p}e{k} {p}d{k} {c}"));
            all.push(format!("V{p}d{k} {p}d{k} 0 0"));
            all.push(format!("H{p}h{k} {p}x{k} 0 V{p}d{k} 1"));
        }
        for (k, b) in self.top.iter().enumerate().filter(|b| !b.1.is_zero()) {
            all.push(format!("G{p}b{k} 0 {p}y {p}x{k} 0 {}", curly(b)));
        }
        all.push(format!("G{p}y {p}y 0 {p}y 0 1"));
        debug_assert!("EGeg".contains(element));
        all.push(format!("{name} {out} {p}y 0 1"));
        all
    }
}

/// The cards for a line with a LAPLACE source, `None` for every other line.
pub(crate) fn expand(line: &str) -> Result<Option<Vec<String>>, String> {
    let lower = line.to_ascii_lowercase();
    let element = line.chars().next().unwrap_or_default();
    // Where each word starts, up to the first {expression}.
    let end = line.find('{').unwrap_or(line.len());
    let split = |c: char| c.is_whitespace() || ",()=".contains(c);
    let mut words = Vec::new();
    let mut at = 0;
    for w in line[..end].split(split) {
        if !w.is_empty() {
            words.push((at, w));
        }
        at += w.len() + 1;
    }
    let is = |k: usize, w: &str| words.get(k).is_some_and(|x| x.1.eq_ignore_ascii_case(w));
    let name = words.first().map_or("", |w| w.1);
    let why = |e: &str| format!("{name}: its LAPLACE function cannot be simulated: {e}");
    let say = |e: &str| Err(why(e));
    match element.to_ascii_lowercase() {
        'e' | 'g' if is(3, "freq") => {
            return Err(format!(
                "{name}: a FREQ table cannot be simulated: ngspice has no such source, and a table of a frequency \
                 response is no fraction of polynomials in s; write it as LAPLACE {{V(in)}} = {{1/(1+s*1m)}}"
            ));
        }
        'e' | 'g' => {}
        'b' if lower.replace(' ', "").contains("laplace=") => {
            return say(
                "only E and G sources can have one; write E1 out 0 LAPLACE {V(in)} = {1/(1+s*1m)}",
            );
        }
        _ => return Ok(None),
    }
    // PSpice: E1 a b LAPLACE {input} = {function}. LTspice: E1 a b c d Laplace=function
    let Some(k) = [3, 5].into_iter().find(|k| is(*k, "laplace")) else {
        return Ok(None);
    };
    let rest = &line[words[k].0 + "laplace".len()..];
    let rest = rest.trim_start_matches([' ', '\t', '=']);
    let (input, function) = if k == 5 {
        let lower = rest.to_ascii_lowercase();
        if ["window", "nfft", "mtol"].iter().any(|w| lower.contains(w)) {
            return say("leave out window, nfft and mtol, which an exact circuit does not need");
        }
        (format!("{} {} 1", words[3].1, words[4].1), rest)
    } else {
        let inner = rest.strip_prefix('{').and_then(|r| r.split_once('}'));
        let Some((input, function)) = inner.filter(|i| !i.0.contains('{')) else {
            return say("write it as LAPLACE {V(in)} = {1/(1+s*1m)}");
        };
        let function = function.trim_start_matches([' ', '\t', '=']);
        (format!("VALUE={{{input}}}"), function)
    };
    let n = network(function).map_err(|e| why(&e))?;
    let out = format!("{} {}", words[1].1, words[2].1);
    Ok(Some(n.cards(element, name, &out, &input)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RunData, run};
    use cc_model::Cancel;
    /// The function itself, at s = jw.
    fn exact(function: &str, w: f64, of: &[(&str, f64)]) -> C {
        let set = of.iter().fold(function.to_string(), |f, (k, v)| {
            f.replace(k, &format!("({v:e})"))
        });
        let mut p = Parser {
            rest: &set,
            depth: 0,
        };
        p.sum().unwrap().at((0.0, w))
    }
    fn solve(cards: &str, analysis: &str) -> Result<RunData, String> {
        run(
            &format!(
                "t\nV1 in 0 DC 1 AC 1 PULSE(0 1 0 1n 1n 1 2)\nR1 in 0 1k\n{cards}\nR2 o 0 1k\n{analysis}\n.end\n"
            ),
            &Cancel::default(),
        )
    }
    fn compare(function: &str, card: &str, of: &[(&str, f64)]) {
        let d = solve(card, ".ac dec 5 0.1 1e8").unwrap_or_else(|e| panic!("{card}\n{e}"));
        let (y, phase) = (&d.vectors["v(o)"], &d.phase["v(o)"]);
        assert!(
            d.vectors.keys().all(|k| !k.contains(MARK)),
            "{:?}",
            d.vectors.keys()
        );
        for ((f, m), p) in d.x.iter().zip(y).zip(phase) {
            let want = exact(function, f * std::f64::consts::TAU, of);
            let got = (m * p.to_radians().cos(), m * p.to_radians().sin());
            let off = (got.0 - want.0).hypot(got.1 - want.1);
            assert!(
                off <= 2e-6 * want.0.hypot(want.1) + 1e-15,
                "{function} at {f}: {got:?}, not {want:?}"
            );
        }
    }
    #[test]
    fn the_circuit_has_exactly_the_function() {
        for f in [
            "1/(1+s*1m)",
            "1/(1+.001*s)",
            "-3",
            "0.5*s/(s+2k)",
            "1E6/s",
            "1/(s*(1+s/1Meg))",
            "s*1u",
            "(1+s*1u)**2/(1+s*1n)",
            "s^2*1e-9 + 1",
            "1/s^3",
            "1/(1+s/1e3)-1/(1+s/1e3)^2",
            // Butterworth of order 6 at 1 kHz.
            "1/((1+0.5176*s/6283+(s/6283)^2)*(1+1.4142*s/6283+(s/6283)^2)*(1+1.9319*s/6283+(s/6283)^2))",
            // An amplifier with far poles, not divided out.
            "1e5*(1+s/(2*pi*3Meg))/((1+s/(2*pi*10))*(1+s/(2*pi*5Meg))*(1+s/(2*pi*40Meg)))",
            "(s**2+39.5E6)/(pow(s,2)+628*s+39.5e6)",
        ] {
            compare(f, &format!("E1 o 0 LAPLACE {{V(in)}} = {{{f}}}"), &[]);
            compare(f, &format!("E1 o 0 in 0 Laplace={f}"), &[]);
            compare(f, &format!("G1 0 o LAPLACE {{V(in)}} {{({f})/1k}}"), &[]);
        }
    }
    #[test]
    fn parameters_of_a_model_stay_parameters() {
        let f = "gain*(1+s*tz)/((1+s/(2*pi*fp1))*(1+s/(2*pi*fp2)))+1/(s*tz+gain)";
        let card = format!(
            ".subckt amp a b PARAMS: gain=1 fp1=1 fp2=1 tz=1\nE1 b 0 LAPLACE {{V(a)}} = {{{f}}}\n.ends\n\
             X1 in o amp PARAMS: gain=200 fp1=1k fp2=2Meg tz=1u\nX2 in q amp PARAMS: gain=2 fp1=30 fp2=40 tz=1m\nR3 q 0 1k"
        );
        let of = [("gain", 200.0), ("fp1", 1e3), ("fp2", 2e6), ("tz", 1e-6)];
        compare(f, &card, &of);
        // A function that is not one with these values is refused by ngspice, not simulated as another one.
        let e = solve(&card.replace("fp1=1k", "fp1=0"), ".op").unwrap_err();
        assert!(
            e.contains("unknown parameter") || e.contains("failed"),
            "{e}"
        );
    }
    #[test]
    fn a_step_and_the_dc_level() {
        let d = solve("E1 o 0 LAPLACE {V(in)} = {2/(1+s*1m)}", ".tran 10u 5m").unwrap();
        for t in [1e-3, 3e-3] {
            let v = crate::measure::sample(&d.x, &d.vectors["v(o)"], t).unwrap();
            assert!(
                (v - 2.0 * (1.0 - (-t / 1e-3).exp())).abs() < 2e-3,
                "{t} {v}"
            );
        }
        let d = solve("E1 o 0 LAPLACE {V(in)} = {(5+s)/(2+s*1m)}", ".op").unwrap();
        assert!((d.vectors["v(o)"][0] - 2.5).abs() < 1e-6);
        // An integrator in a loop.
        let d = solve("E1 o 0 LAPLACE {V(in)-V(o)/10} = {1e4/s}", ".op").unwrap();
        assert!((d.vectors["v(o)"][0] - 10.0).abs() < 1e-5);
    }
    #[test]
    fn what_is_no_fraction_is_refused_with_the_reason() {
        for (f, why) in [
            ("exp(-s*1u)", "delay"),
            ("1/sqrt(1+s*1u)", "sqrt()"),
            ("1/(1+s*1m)^0.5", "whole number"),
            ("1/(1+s*1m)^n", "whole number"),
            ("1/(1+s*1m)^20", "order"),
            ("1/(s-s)", "zero"),
            ("(1/(1+s", "missing"),
            ("1+", "too early"),
            ("1/(1+2s)", "write 2*s"),
            ("1/(1+10ms)", "write 10m*s"),
            ("1/(1+1e-3S)", "write 1e-3*s"),
            ("1 ? s : 2", "not expected"),
            ("1e300*s^2/(1+s*1e-300)", "infinity"),
        ] {
            for card in [
                format!("E1 o 0 LAPLACE {{V(in)}} = {{{f}}}"),
                format!("E1 o 0 in 0 laplace={f}"),
            ] {
                let e = solve(&card, ".op").unwrap_err();
                assert!(e.contains(why) && e.starts_with("E1:"), "{f}: {e}");
            }
        }
        let e = solve("E1 o 0 FREQ {V(in)} = (0,0,0) (1k,-3,-45)", ".op").unwrap_err();
        assert!(e.contains("FREQ table"), "{e}");
        let e = solve("B1 o 0 V=V(in) laplace=1/(1+s)", ".op").unwrap_err();
        assert!(e.contains("E and G"), "{e}");
        assert_eq!(expand("E1 laplace 0 in 0 2"), Ok(None));
        assert_eq!(expand("R1 a b laplace"), Ok(None));
    }
}
