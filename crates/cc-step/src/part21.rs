//! The exchange structure of ISO 10303-21: `#1 = NAME(arguments);`. Records are found once and parsed on demand.

/// Lists inside lists; real files need four.
const DEPTH: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub enum Val<'a> {
    Ref(u32),
    Num(f64),
    Text(&'a [u8]),
    Enum(&'a str),
    List(Vec<Val<'a>>),
    /// `$`, `*`
    Unset,
}
impl<'a> Val<'a> {
    pub fn id(&self) -> Option<u32> {
        match self {
            Val::Ref(i) => Some(*i),
            _ => None,
        }
    }
    pub fn list(&self) -> &[Val<'a>] {
        match self {
            Val::List(l) => l,
            _ => &[],
        }
    }
    /// All references in the value, nested ones too.
    pub fn refs(&self, out: &mut Vec<u32>) {
        match self {
            Val::Ref(i) => out.push(*i),
            Val::List(l) => l.iter().for_each(|v| v.refs(out)),
            _ => {}
        }
    }
}
/// One `NAME(arguments)`.
#[derive(Clone, Debug)]
pub struct Part<'a> {
    pub name: &'a str,
    pub args: Vec<Val<'a>>,
}
impl<'a> Part<'a> {
    fn bad(&self, i: usize) -> String {
        format!("{} has no valid argument {}", self.name, i + 1)
    }
    pub fn id(&self, i: usize) -> Result<u32, String> {
        self.args
            .get(i)
            .and_then(Val::id)
            .ok_or_else(|| self.bad(i))
    }
    pub fn num(&self, i: usize) -> Result<f64, String> {
        match self.args.get(i) {
            Some(Val::Num(v)) => Ok(*v),
            _ => Err(self.bad(i)),
        }
    }
    pub fn list(&self, i: usize) -> &[Val<'a>] {
        self.args.get(i).map_or(&[], Val::list)
    }
    pub fn ids(&self, i: usize) -> impl Iterator<Item = u32> + '_ {
        self.list(i).iter().filter_map(Val::id)
    }
    pub fn nums(&self, i: usize) -> Vec<f64> {
        numbers(self.list(i))
    }
    /// `.T.` or `.F.`; anything else counts as true.
    pub fn flag(&self, i: usize) -> bool {
        self.args.get(i) != Some(&Val::Enum("F"))
    }
}
pub fn numbers(l: &[Val]) -> Vec<f64> {
    let num = |v: &Val| match v {
        Val::Num(v) => Some(*v),
        _ => None,
    };
    l.iter().filter_map(num).collect()
}
/// A record: one part, or several for an instance of several types.
#[derive(Clone, Debug)]
pub struct Entity<'a>(pub Vec<Part<'a>>);
impl<'a> Entity<'a> {
    pub fn part(&self, name: &str) -> Option<&Part<'a>> {
        self.0.iter().find(|p| p.name == name)
    }
    pub fn first(&self) -> &Part<'a> {
        &self.0[0] // `File::get` returns no empty entity
    }
    pub fn name(&self) -> &'a str {
        self.first().name
    }
}

struct Record {
    id: u32,
    start: usize,
    end: usize,
}
pub struct File<'a> {
    text: &'a [u8],
    records: Vec<Record>,
}
impl<'a> File<'a> {
    pub fn new(text: &'a [u8]) -> Result<File<'a>, String> {
        if !text.trim_ascii_start().starts_with(b"ISO-10303-21") {
            return Err("not a STEP file".into());
        }
        let mut records = Vec::with_capacity(text.len() / 48);
        let (mut i, mut start) = (0, 0);
        while i < text.len() {
            match text[i] {
                // A doubled quote inside a text closes and opens it again.
                b'\'' => i = find(text, i + 1, b"'"),
                b'/' if text.get(i + 1) == Some(&b'*') => i = find(text, i + 2, b"*/") + 1,
                b';' => {
                    records.extend(record(text, start, i));
                    start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        records.sort_by_key(|r| r.id);
        Ok(File { text, records })
    }
    pub fn get(&self, id: u32) -> Result<Entity<'a>, String> {
        let i = self.records.binary_search_by_key(&id, |r| r.id);
        let r = i.map_err(|_| format!("#{id} is missing"))?;
        self.parse(&self.records[r])
            .ok_or_else(|| format!("#{id} is not readable"))
    }
    /// Appends the record without comments, with new numbers for the records it refers to. `None` if it is not
    /// written as the standard asks, or a number is not known.
    pub fn copy(
        &self,
        id: u32,
        number: impl Fn(u32) -> Option<u32>,
        out: &mut Vec<u8>,
    ) -> Option<()> {
        let i = self.records.binary_search_by_key(&id, |r| r.id).ok()?;
        let r = &self.records[i];
        let mut c = Cursor {
            text: &self.text[..r.end],
            at: r.start,
        };
        if c.peek()? == b'(' {
            c.at += 1;
            while c.peek()? != b')' {
                c.part()?;
            }
            c.at += 1;
        } else {
            c.part()?;
        }
        if c.peek().is_some() || c.at > r.end {
            return None;
        }
        c.at = r.start;
        while let Some(b) = c.peek() {
            c.at += 1;
            match b {
                b'#' => {
                    let old = c.take(|b| b.is_ascii_digit()).parse().ok()?;
                    out.extend(format!("#{}", number(old)?).bytes());
                }
                b'\'' => {
                    let end = find(c.text, c.at, b"'");
                    let plain = |b: &u8| if (32..127).contains(b) { *b } else { b'_' };
                    out.push(b);
                    out.extend(c.text.get(c.at..end)?.iter().map(plain));
                    out.push(b);
                    c.at = end + 1;
                }
                b')' if out.last() == Some(&b',') => return None,
                b if b.is_ascii_alphanumeric() || b"_.,()+-*$\"".contains(&b) => {
                    out.push(b.to_ascii_uppercase());
                }
                _ => return None,
            }
        }
        Some(())
    }
    fn parse(&self, r: &Record) -> Option<Entity<'a>> {
        let mut c = Cursor {
            text: &self.text[..r.end],
            at: r.start,
        };
        if c.peek()? != b'(' {
            return Some(Entity(vec![c.part()?]));
        }
        c.at += 1;
        let mut parts = Vec::new();
        while c.peek()? != b')' {
            parts.push(c.part()?);
        }
        (!parts.is_empty()).then_some(Entity(parts))
    }
    /// Every entity of these types; one made of several types is found by any of them.
    pub fn all(&self, wanted: impl Fn(&str) -> bool) -> Vec<(u32, Entity<'a>)> {
        let hit = |r: &&Record| {
            let mut c = Cursor {
                text: &self.text[..r.end],
                at: r.start,
            };
            c.peek() == Some(b'(') || wanted(c.word())
        };
        let read = |r: &Record| Some((r.id, self.parse(r)?));
        let all = self.records.iter().filter(hit).filter_map(read);
        all.filter(|(_, e)| e.0.iter().any(|p| wanted(p.name)))
            .collect()
    }
}
fn find(text: &[u8], from: usize, what: &[u8]) -> usize {
    let rest = text.get(from..).unwrap_or_default();
    let at = rest.windows(what.len()).position(|w| w == what);
    at.map_or(text.len(), |p| from + p)
}
fn record(text: &[u8], start: usize, end: usize) -> Option<Record> {
    let mut c = Cursor {
        text: &text[..end],
        at: start,
    };
    let id = match c.value(0)? {
        Val::Ref(id) => id,
        _ => return None,
    };
    c.eat(b'=')?;
    c.peek()?;
    Some(Record {
        id,
        start: c.at,
        end,
    })
}

struct Cursor<'a> {
    text: &'a [u8],
    at: usize,
}
impl<'a> Cursor<'a> {
    /// The next byte that is not white space or a comment.
    fn peek(&mut self) -> Option<u8> {
        loop {
            match *self.text.get(self.at)? {
                b'/' if self.text.get(self.at + 1) == Some(&b'*') => {
                    self.at = find(self.text, self.at + 2, b"*/") + 2;
                }
                b if b.is_ascii_whitespace() => self.at += 1,
                b => return Some(b),
            }
        }
    }
    fn eat(&mut self, b: u8) -> Option<()> {
        (self.peek()? == b).then(|| self.at += 1)
    }
    fn take(&mut self, ok: impl Fn(u8) -> bool) -> &'a str {
        let rest = self.text.get(self.at..).unwrap_or_default();
        let n = rest.iter().position(|b| !ok(*b)).unwrap_or(rest.len());
        self.at += n;
        std::str::from_utf8(&rest[..n]).unwrap_or_default()
    }
    fn word(&mut self) -> &'a str {
        self.take(|b| b.is_ascii_alphanumeric() || b == b'_')
    }
    fn part(&mut self) -> Option<Part<'a>> {
        self.peek()?;
        let name = self.word();
        if name.is_empty() {
            return None;
        }
        match self.value(0)? {
            Val::List(args) => Some(Part { name, args }),
            _ => None,
        }
    }
    fn value(&mut self, depth: usize) -> Option<Val<'a>> {
        Some(match self.peek()? {
            b'(' if depth < DEPTH => {
                self.at += 1;
                let mut l = Vec::new();
                while self.peek()? != b')' {
                    l.push(self.value(depth + 1)?);
                    if self.peek()? != b')' {
                        self.eat(b',')?;
                    }
                }
                self.at += 1;
                Val::List(l)
            }
            b'#' => {
                self.at += 1;
                Val::Ref(self.take(|b| b.is_ascii_digit()).parse().ok()?)
            }
            b'\'' => {
                let from = self.at + 1;
                let mut end = find(self.text, from, b"'");
                while self.text.get(end + 1) == Some(&b'\'') {
                    end = find(self.text, end + 2, b"'");
                }
                self.at = end + 1;
                Val::Text(self.text.get(from..end)?)
            }
            b'.' => {
                self.at += 1;
                let name = self.word();
                self.eat(b'.')?;
                Val::Enum(name)
            }
            b'$' | b'*' => {
                self.at += 1;
                Val::Unset
            }
            b'"' => {
                self.at = find(self.text, self.at + 1, b"\"") + 1;
                Val::Unset
            }
            b if b.is_ascii_alphabetic() => {
                // A value with its type, such as LENGTH_MEASURE(25.4).
                self.word();
                match self.value(depth + 1)? {
                    Val::List(mut l) if l.len() == 1 => l.pop()?,
                    v => v,
                }
            }
            _ => {
                let number = |b: u8| b.is_ascii_digit() || b"+-.eE".contains(&b);
                let v: f64 = self.take(number).parse().ok()?;
                // Larger values only come from broken files and overflow later.
                (v.abs() < 1e30).then_some(Val::Num(v))?
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn records_with_comments_quotes_and_several_types() {
        let text = b"ISO-10303-21; HEADER; FILE_NAME('a;b'); ENDSEC; DATA;\n\
            #2 = A('it''s; #9', /* ; */ (1., -2.5E-1), .T., $, #1);\n\
            #1=(X(LENGTH_MEASURE(25.4)) Y());\n#3 = B(1E999);#4=C(((((((((((((((((((1)))))))))))))))))));ENDSEC;";
        let f = File::new(text).unwrap();
        let a = f.get(2).unwrap();
        assert_eq!(a.first().args[0], Val::Text(b"it''s; #9"));
        assert_eq!(a.first().nums(1), [1.0, -0.25]);
        assert!(a.first().flag(2) && a.first().id(4) == Ok(1));
        assert_eq!(f.get(1).unwrap().part("X").unwrap().num(0), Ok(25.4));
        assert_eq!(f.all(|n| n == "Y").len(), 1);
        assert!(f.get(3).is_err() && f.get(4).is_err() && f.get(5).is_err());
        assert!(File::new(b"solid").is_err());
        // Cut off anywhere, it must not panic.
        for n in 0..text.len() {
            if let Ok(f) = File::new(&text[..n]) {
                f.all(|_| true);
            }
        }
    }
}
