//! S-expression reader with a depth limit.
use cc_model::{Nm, Pt};

const MAX_DEPTH: usize = 64;

#[derive(Debug)]
pub enum S {
    Atom(String),
    List(Vec<S>),
}

impl S {
    pub fn text(&self) -> &str {
        match self {
            S::Atom(s) => s,
            S::List(_) => "",
        }
    }
    pub fn items(&self) -> &[S] {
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
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a S> {
        self.items().iter().filter(move |s| s.head() == name)
    }
    pub fn get(&self, name: &str) -> Option<&S> {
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
        Ok(Pt::mm(self.num(1)?, self.num(2)?))
    }
    pub fn pt_of(&self, name: &str) -> Result<Pt, String> {
        self.need(name)?.pt()
    }
    pub fn need(&self, name: &str) -> Result<&S, String> {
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

pub fn parse(s: &str) -> Result<S, String> {
    let mut stack: Vec<Vec<S>> = Vec::new();
    let mut it = s.trim_start_matches('\u{feff}').chars().peekable();
    let mut root = None;
    while let Some(c) = it.next() {
        if c.is_whitespace() {
            continue;
        }
        if root.is_some() {
            return Err("extra data after the s-expression".into());
        }
        let done = match c {
            '(' if stack.len() >= MAX_DEPTH => {
                return Err("s-expression is nested too deeply".into());
            }
            '(' => {
                stack.push(Vec::new());
                continue;
            }
            ')' => S::List(stack.pop().ok_or("unexpected ')'")?),
            '"' => {
                let mut t = String::new();
                loop {
                    match it.next().ok_or("unterminated string")? {
                        '"' => break,
                        '\\' => t.push(match it.next().ok_or("unterminated string")? {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            e => e,
                        }),
                        ch => t.push(ch),
                    }
                }
                S::Atom(t)
            }
            _ => {
                let mut t = String::from(c);
                while let Some(ch) =
                    it.next_if(|ch| !ch.is_whitespace() && !matches!(ch, '(' | ')' | '"'))
                {
                    t.push(ch);
                }
                S::Atom(t)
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
