//! S-expression reader with a depth limit. Atoms borrow from the text: the installed libraries are 400 MB.
use cc_model::{Nm, Pt};
use std::borrow::Cow;

const MAX_DEPTH: usize = 64;

#[derive(Debug)]
pub enum S<'t> {
    Atom(Cow<'t, str>),
    List(Vec<S<'t>>),
}

impl<'t> S<'t> {
    pub fn text(&self) -> &str {
        match self {
            S::Atom(s) => s,
            S::List(_) => "",
        }
    }
    pub fn items(&self) -> &[S<'t>] {
        match self {
            S::List(v) => v,
            S::Atom(_) => &[],
        }
    }
    pub fn head(&self) -> &str {
        self.arg(0)
    }
    pub fn arg(&self, i: usize) -> &str {
        self.items().get(i).map_or("", S::text)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a S<'t>> {
        self.items().iter().filter(move |s| s.head() == name)
    }
    pub fn get(&self, name: &str) -> Option<&S<'t>> {
        self.items().iter().find(|s| s.head() == name)
    }
    pub fn num(&self, i: usize) -> Result<f64, String> {
        // The upper limit keeps later nm sums from overflowing.
        self.arg(i)
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && v.abs() < 1e6)
            .ok_or_else(|| format!("invalid number in ({}): {:?}", self.head(), self.arg(i)))
    }
    pub fn pt(&self) -> Result<Pt, String> {
        // 100 m: positions relative to each other still add up to less than a project file may hold.
        match (self.num(1)?, self.num(2)?) {
            (x, y) if x.abs().max(y.abs()) <= 1e5 => Ok(Pt::mm(x, y)),
            _ => Err(format!("a position in ({}) is out of range", self.head())),
        }
    }
    pub fn pt_of(&self, name: &str) -> Result<Pt, String> {
        self.need(name)?.pt()
    }
    pub fn need(&self, name: &str) -> Result<&S<'t>, String> {
        self.get(name)
            .ok_or_else(|| format!("({name}) is missing in ({})", self.head()))
    }
    pub fn width(&self) -> Result<Nm, String> {
        self.get("stroke")
            .unwrap_or(self)
            .get("width")
            .map_or(Ok(Nm(0)), |w| w.num(1).map(Nm::mm))
    }
}

pub fn parse(s: &str) -> Result<S<'_>, String> {
    let s = s.trim_start_matches('\u{feff}');
    let b = s.as_bytes();
    let mut stack: Vec<Vec<S>> = Vec::new();
    let mut root = None;
    let mut i = 0;
    // Every byte tested here is ASCII, so the slices below always fall on character borders.
    while let Some(&c) = b.get(i) {
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if root.is_some() {
            return Err("extra data after the s-expression".into());
        }
        i += 1;
        let done = match c {
            b'(' if stack.len() >= MAX_DEPTH => {
                return Err("s-expression is nested too deeply".into());
            }
            b'(' => {
                stack.push(Vec::new());
                continue;
            }
            b')' => S::List(stack.pop().ok_or("unexpected ')'")?),
            b'"' => {
                let from = i;
                let mut escaped = false;
                loop {
                    match b.get(i).ok_or("unterminated string")? {
                        b'"' => break,
                        b'\\' => {
                            escaped = true;
                            i += 2;
                        }
                        _ => i += 1,
                    }
                }
                let raw = s.get(from..i).unwrap_or_default();
                i += 1;
                S::Atom(if escaped {
                    unescape(raw).into()
                } else {
                    raw.into()
                })
            }
            _ => {
                let from = i - 1;
                while b
                    .get(i)
                    .is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b'(' | b')' | b'"'))
                {
                    i += 1;
                }
                S::Atom(s.get(from..i).unwrap_or_default().into())
            }
        };
        match stack.last_mut() {
            Some(top) => top.push(done),
            None => root = Some(done),
        }
    }
    if !stack.is_empty() {
        return Err("missing ')'".into());
    }
    root.ok_or_else(|| "file is empty".into())
}
fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut it = raw.chars();
    while let Some(c) = it.next() {
        out.push(match c {
            '\\' => match it.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(e) => e,
                None => break,
            },
            c => c,
        });
    }
    out
}
