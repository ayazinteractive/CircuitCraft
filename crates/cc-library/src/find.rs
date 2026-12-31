//! What a search asks for besides words, and what the user marked.
use serde::{Deserialize, Serialize};
use std::path::Path;

/// A search such as "opamp pins:8 package:soic": `pins:` takes a number or a range such as 8-16, `package:` a name
/// such as SOT-23, QFN or SOIC-8.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// What is left for the names and descriptions.
    pub words: String,
    pins: Option<(u32, u32)>,
    packages: Vec<String>,
}
impl Query {
    pub fn new(text: &str) -> Self {
        let mut q = Query::default();
        for word in text.split_whitespace() {
            let lower = word.to_lowercase();
            let pins = lower.strip_prefix("pins:").and_then(|p| {
                let (a, b) = p.split_once('-').unwrap_or((p, p));
                Some((a.parse().ok()?, b.parse().ok()?))
            });
            let package = lower.strip_prefix("package:").map(plain);
            match (pins, package) {
                (Some(p), _) => q.pins = Some(p),
                (_, Some(p)) if !p.is_empty() => q.packages.push(p),
                _ => {
                    q.words += word;
                    q.words.push(' ');
                }
            }
        }
        q
    }
    pub fn narrow(&self) -> bool {
        self.pins.is_some() || !self.packages.is_empty()
    }
    /// Does a part with these pins, this footprint and these footprint filters have what was asked for?
    pub fn fits(&self, pins: u32, footprint: &str, filters: &[String]) -> bool {
        let count = self.pins.is_none_or(|(a, b)| (a..=b).contains(&pins));
        let one = |want: &String| {
            let name = footprint.rsplit(':').next().unwrap_or_default();
            // "SOIC?8*", or "SOIC*" of a part with 8 pins.
            let letters = want.trim_end_matches(|c: char| c.is_ascii_digit());
            let number = want.get(letters.len()..).and_then(|n| n.parse().ok());
            let family = !letters.is_empty() && number == Some(pins);
            holds(name, want)
                || filters.iter().any(|f| {
                    let f = f.rsplit(':').next().unwrap_or_default();
                    holds(f, want) || family && holds(f, letters)
                })
        };
        count && self.packages.iter().all(one)
    }
}
/// Without case and dashes: people write SOT23 and SOT-23.
fn plain(text: &str) -> String {
    let text = text.to_lowercase();
    text.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}
/// Is it in one of the words of a footprint name? "SOIC-8" is not in "SOIC-80".
fn holds(name: &str, want: &str) -> bool {
    name.split(['_', '*', '?']).map(plain).any(|word| {
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let number = digit(want.chars().next_back());
        word.match_indices(want).any(|(i, _)| {
            let after = word.get(i + want.len()..).and_then(|r| r.chars().next());
            !(number && digit(after))
        })
    })
}
/// How the names of the footprints for a designator letter start.
pub(crate) fn kind(prefix: &str) -> &'static str {
    match prefix {
        "R" | "RN" | "RV" => "R_",
        "C" => "C_",
        "L" | "FB" => "L_",
        "D" => "D_",
        "Q" => "TO-",
        _ => "",
    }
}
/// A guess for a part that names no footprint: the general packages with its number of pins, such as SOIC-8 or
/// QFN-32-1EP, or a chip for a resistor.
pub(crate) fn usual(id: &str, start: &str, pins: u32) -> bool {
    let Some((library, name)) = id.split_once(':') else {
        return false;
    };
    let counted = || {
        let first = name.split('_').next().unwrap_or_default();
        first.split('-').any(|w| w.parse() == Ok(pins))
    };
    let two = pins == 2 && start.len() == 2 && name.starts_with(start);
    two && library.ends_with("_SMD") || library.starts_with("Package_") && counted()
}

/// What the user wants to find again: part ids.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    #[serde(alias = "favourites")]
    pub favorites: Vec<String>,
    /// Newest first.
    pub recent: Vec<String>,
}
const RECENT: usize = 24;
impl Marks {
    /// A missing or broken file is an empty list: nothing depends on it.
    pub fn load(path: &Path) -> Self {
        let bytes = std::fs::read(path).unwrap_or_default();
        serde_json::from_slice(&bytes).unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::write_atomically(path, &serde_json::to_vec_pretty(self)?)
    }
    pub fn used(&mut self, id: &str) {
        self.recent.retain(|x| x != id);
        self.recent.insert(0, id.into());
        self.recent.truncate(RECENT);
    }
    pub fn toggle(&mut self, id: &str) {
        let before = self.favorites.len();
        self.favorites.retain(|x| x != id);
        if self.favorites.len() == before {
            self.favorites.push(id.into());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parameters_are_read_from_the_query() {
        let fits = |q: &str, pins, f: &str, filter: &str| {
            Query::new(q).fits(pins, f, &[filter.to_string()])
        };
        let soic = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm";
        for q in [
            "pins:8",
            "pins:2-10",
            "package:SOIC",
            "package:soic-8",
            "package:SOIC8 pins:8",
            "",
        ] {
            assert!(fits(q, 8, soic, ""), "{q}");
        }
        for q in [
            "pins:7",
            "package:SOIC-80",
            "package:QFN",
            "package:soic pins:14",
        ] {
            assert!(!fits(q, 8, soic, ""), "{q}");
        }
        assert!(fits("package:tssop-16", 16, "", "TSSOP*4.4x5mm*P0.65mm*"));
        assert!(!fits("package:tssop-16", 20, "", "TSSOP*4.4x5mm*P0.65mm*"));
        assert!(!fits("package:soic-8", 8, "Package_SO:SOIC-80_1x1mm", ""));
        let q = Query::new("Device:R pins:x low noise");
        assert_eq!(
            (q.words.as_str(), q.narrow()),
            ("Device:R pins:x low noise ", false)
        );
    }
    #[test]
    fn marks_survive_a_restart() {
        let dir = crate::tests::folder("marks");
        let file = dir.join("sub/parts.json");
        let mut m = Marks::load(&file);
        assert_eq!(m, Marks::default());
        (0..30).for_each(|i| m.used(&i.to_string()));
        m.used("28");
        m.toggle("a");
        m.toggle("b");
        m.toggle("a");
        m.save(&file).unwrap();
        let m = Marks::load(&file);
        assert_eq!(
            (m.recent.len(), &m.recent[..3], m.favorites),
            (
                24,
                &["28", "29", "27"].map(String::from)[..],
                vec!["b".to_string()]
            )
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
