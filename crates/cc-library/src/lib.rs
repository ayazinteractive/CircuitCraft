//! Installed part libraries: finds them, indexes them once and loads single parts on demand.
//! Those libraries stay where the user installed them; the common parts in `catalog` are our own and always there.
mod catalog;
pub mod checks;
mod find;
mod folders;
pub mod own;
pub mod shape;
pub mod wizard;
use cc_model::*;
pub use find::{Marks, Query};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::UNIX_EPOCH;

/// Folders that hold `.kicad_sym` files and `.pretty` folders. A single library may be listed too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Folders {
    pub symbols: Vec<PathBuf>,
    pub footprints: Vec<PathBuf>,
}
impl Folders {
    /// The libraries of an installed KiCad and the user's own KiCad folders.
    pub fn detect() -> Self {
        folders::detect()
    }
}
/// One symbol, as the search shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// "Library:Symbol"
    pub id: String,
    pub description: String,
    pub keywords: String,
    pub datasheet: String,
    /// Designator prefix.
    pub prefix: String,
    /// "Library:Footprint"; empty if the symbol names none.
    pub footprint: String,
    /// Patterns such as "SOIC*3.9x4.9mm*P1.27mm*".
    pub filters: Vec<String>,
    pub pins: u32,
    /// What kind of part it is, in our own library.
    #[serde(skip)]
    pub group: String,
}
#[derive(Clone, Debug, Default)]
pub struct Index {
    pub entries: Vec<Entry>,
    /// Every "Library:Footprint".
    pub footprints: Vec<String>,
    /// Files that could not be read, with the reason.
    pub problems: Vec<String>,
    /// Lower case (name, everything else), one per entry.
    haystack: Vec<(String, String)>,
    by_id: HashMap<String, usize>,
    /// Library name to its file or folder.
    symbol_files: BTreeMap<String, PathBuf>,
    footprint_folders: BTreeMap<String, PathBuf>,
}

/// What the index of one library file depends on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Stamp {
    path: PathBuf,
    /// Nanoseconds; for a folder it changes when a file is added, removed or replaced.
    modified: u128,
    size: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Library<T> {
    stamp: Stamp,
    items: Vec<T>,
    problems: Vec<String>,
}
#[derive(Default, Serialize, Deserialize)]
struct Store {
    version: u32,
    symbols: Vec<Library<Entry>>,
    footprints: Vec<Library<String>>,
}
/// Raise it whenever an entry gets a new meaning.
const VERSION: u32 = 2;

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(Stamp {
        path: path.into(),
        modified: modified.as_nanos(),
        size: if meta.is_dir() { 0 } else { meta.len() },
    })
}
fn stem(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}
/// The libraries in these folders by name. Of two with one name, the first wins.
fn libraries(folders: &[PathBuf], extension: &str) -> BTreeMap<String, PathBuf> {
    let is_library = |p: &PathBuf| p.extension().is_some_and(|e| e == extension);
    let mut out = BTreeMap::new();
    for f in folders {
        let found = if is_library(f) {
            vec![f.clone()]
        } else {
            folders::children(f)
        };
        for p in found.into_iter().filter(is_library) {
            out.entry(stem(&p)).or_insert(p);
        }
    }
    out
}
/// Runs `work` on every item, on all cores; the results keep their order. `None` when cancelled.
fn parallel<T: Sync, R: Send>(
    items: &[T],
    cancel: &Cancel,
    work: impl Fn(&T) -> R + Sync,
) -> Option<Vec<R>> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mut out = Vec::new();
        while !cancel.is_cancelled() {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { break };
            out.push((i, work(item)));
        }
        out
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut all = std::thread::scope(|s| {
        let open: Vec<_> = (0..threads.min(items.len()))
            .map(|_| s.spawn(run))
            .collect();
        let done = open.into_iter().filter_map(|t| t.join().ok());
        done.flatten().collect::<Vec<_>>()
    });
    all.sort_by_key(|r| r.0);
    (all.len() == items.len()).then(|| all.into_iter().map(|r| r.1).collect())
}
fn read_symbols(name: &str, path: &Path) -> (Vec<Entry>, Vec<String>) {
    let read = std::fs::read_to_string(path).map_err(|e| e.to_string());
    let (heads, problems) = match read.and_then(|s| cc_kicad::symbol_headers(&s)) {
        Ok(r) => r,
        Err(e) => return (vec![], vec![format!("{}: {e}", path.display())]),
    };
    let entry = |h: cc_kicad::SymbolHeader| Entry {
        id: format!("{name}:{}", h.name),
        description: h.description,
        keywords: h.keywords,
        datasheet: h.datasheet,
        prefix: h.prefix,
        footprint: h.footprint,
        filters: h.filters,
        pins: h.pins,
        ..Default::default()
    };
    let problems = problems.into_iter().map(|p| format!("{name}: {p}"));
    (heads.into_iter().map(entry).collect(), problems.collect())
}
fn read_footprints(name: &str, path: &Path) -> (Vec<String>, Vec<String>) {
    match std::fs::read_dir(path) {
        Ok(_) => {
            let files = folders::children(path);
            let files = files
                .iter()
                .filter(|p| p.extension().is_some_and(|e| e == "kicad_mod"));
            (
                files.map(|p| format!("{name}:{}", stem(p))).collect(),
                vec![],
            )
        }
        Err(e) => (vec![], vec![format!("{}: {e}", path.display())]),
    }
}
/// One entry per library: the cached one if the file did not change, otherwise a new one. The flag tells whether
/// anything is new; `None` when cancelled.
fn refresh<T: Clone + Send + Sync>(
    found: &BTreeMap<String, PathBuf>,
    mut cached: Vec<Library<T>>,
    cancel: &Cancel,
    read: impl Fn(&str, &Path) -> (Vec<T>, Vec<String>) + Sync,
) -> Option<(Vec<Library<T>>, bool)> {
    let count = cached.len();
    let mut old: HashMap<PathBuf, Library<T>> = cached
        .drain(..)
        .map(|l| (l.stamp.path.clone(), l))
        .collect();
    // The stamp is taken before reading: a file that changes meanwhile is read again next time.
    let mut jobs = Vec::new();
    let mut out: BTreeMap<&String, Library<T>> = BTreeMap::new();
    for (name, path) in found {
        let now = stamp(path);
        match old.remove(path) {
            Some(l) if now.as_ref() == Some(&l.stamp) => {
                out.insert(name, l);
            }
            _ => jobs.push((name, path, now)),
        }
    }
    // The large files first, so that no core waits for the last one.
    jobs.sort_by_key(|j| std::cmp::Reverse(j.2.as_ref().map(|s| s.size)));
    let new = parallel(&jobs, cancel, |(name, path, now)| {
        let (items, problems) = read(name, path);
        let stamp = now.clone().unwrap_or(Stamp {
            path: path.to_path_buf(),
            modified: 0,
            size: 0,
        });
        Library {
            stamp,
            items,
            problems,
        }
    })?;
    let changed = !jobs.is_empty() || count != out.len();
    out.extend(jobs.iter().map(|j| j.0).zip(new));
    Some((out.into_values().collect(), changed))
}
/// Replaces the file in one step, so another process never reads half of it.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension(format!("{}.part", std::process::id()));
    std::fs::write(&part, bytes)
        .and_then(|()| std::fs::rename(&part, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })
}

impl Index {
    /// Reads the index from `cache` when no library file changed since, otherwise builds and stores it.
    /// Only the changed libraries are read again.
    pub fn open(folders: &Folders, cache: &Path, cancel: &Cancel) -> Result<Self, String> {
        let stopped = || String::from("Reading the libraries was cancelled");
        let store: Store = std::fs::read(cache)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|s: &Store| s.version == VERSION)
            .unwrap_or_default();
        let symbol_files = libraries(&folders.symbols, "kicad_sym");
        let footprint_folders = libraries(&folders.footprints, "pretty");
        let (symbols, a) =
            refresh(&symbol_files, store.symbols, cancel, read_symbols).ok_or_else(stopped)?;
        let (footprints, b) = refresh(
            &footprint_folders,
            store.footprints,
            cancel,
            read_footprints,
        )
        .ok_or_else(stopped)?;
        let store = Store {
            version: VERSION,
            symbols,
            footprints,
        };
        let mut problems = Vec::new();
        if a || b {
            let saved = serde_json::to_vec(&store)
                .map_err(std::io::Error::from)
                .and_then(|bytes| write_atomically(cache, &bytes));
            if let Err(e) = saved {
                problems.push(format!("{}: {e}", cache.display()));
            }
        }
        problems.extend(store.symbols.iter().flat_map(|l| l.problems.clone()));
        problems.extend(store.footprints.iter().flat_map(|l| l.problems.clone()));
        // Our own come first, so they win over others with the same name.
        let mut entries = catalog::entries();
        entries.extend(store.symbols.into_iter().flat_map(|l| l.items));
        let own = catalog::footprints().into_iter();
        let footprints = own.chain(store.footprints.into_iter().flat_map(|l| l.items));
        let mut index = Index {
            footprints: footprints.collect(),
            entries,
            problems,
            symbol_files,
            footprint_folders,
            ..Default::default()
        };
        index.look_up();
        Ok(index)
    }
    /// Only the parts that come with the program.
    fn own() -> Self {
        let mut index = Index {
            entries: catalog::entries(),
            footprints: catalog::footprints(),
            ..Default::default()
        };
        index.look_up();
        index
    }
    /// Was any library found besides our own?
    pub fn has_installed(&self) -> bool {
        !self.symbol_files.is_empty()
    }
    /// Takes over what one library has now: its symbol file and the footprint folder beside it.
    pub fn reload(&mut self, symbols: &Path) {
        let name = stem(symbols);
        let start = format!("{name}:");
        self.entries.retain(|e| !e.id.starts_with(&start));
        self.footprints.retain(|f| !f.starts_with(&start));
        self.symbol_files.remove(&name);
        self.footprint_folders.remove(&name);
        if symbols.is_file() {
            self.entries.extend(read_symbols(&name, symbols).0);
            self.symbol_files.insert(name.clone(), symbols.into());
        }
        let folder = symbols.with_extension("pretty");
        if folder.is_dir() {
            self.footprints.extend(read_footprints(&name, &folder).0);
            self.footprint_folders.insert(name, folder);
        }
        self.look_up();
    }
    /// The search data of the entries.
    fn look_up(&mut self) {
        let hay = |e: &Entry| {
            let (library, name) = e.id.split_once(':').unwrap_or(("", &e.id));
            let rest = [library, &e.description, &e.keywords].join("\n");
            (name.to_lowercase(), rest.to_lowercase())
        };
        self.haystack = self.entries.iter().map(hay).collect();
        let ids = self.entries.iter().enumerate();
        self.by_id = ids.map(|(i, e)| (e.id.clone(), i)).collect();
    }
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        // Older projects name "Lib:A{slash}B" as the file does.
        let at = self.by_id.get(id);
        let at = at.or_else(|| self.by_id.get(&cc_kicad::clean(id)));
        at.and_then(|i| self.entries.get(*i))
    }
    /// Best matches first. Every word must match somewhere; an empty query lists everything. `pins:` and `package:`
    /// ask for those, as `Query` reads them.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Entry> {
        let asked = Query::new(query);
        let query = asked.words.to_lowercase();
        // "Library:Name" is one word in the list but two in the search data.
        let words: Vec<&str> = query.split([' ', ':', '\t', '\n']).collect();
        let words: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
        let mut hits: Vec<(u8, usize, usize)> = Vec::new();
        for (i, (name, rest)) in self.haystack.iter().enumerate() {
            let fits = |e: &Entry| asked.fits(e.pins, &e.footprint, &e.filters);
            if asked.narrow() && !self.entries.get(i).is_some_and(fits) {
                continue;
            }
            let mut rank = 0;
            for w in &words {
                rank = rank.max(match name.find(w) {
                    Some(0) if name.len() == w.len() => 0,
                    Some(0) => 1,
                    Some(_) => 2,
                    None if rest.contains(w) => 3,
                    None => u8::MAX,
                });
                if rank == u8::MAX {
                    break;
                }
            }
            if rank == u8::MAX {
                continue;
            }
            // "Device:R" and "diode 1n4148": a word that is the whole name beats one that is only part of it.
            if rank == 3 && words.iter().any(|w| name == w) {
                rank = 0;
            } else if rank == 3 && words.iter().any(|w| name.starts_with(w)) {
                rank = 2;
            }
            // The shorter name is closer to what was typed; without a query the library order stays.
            // Ours are in a useful order, the usual ones first, when only the description matches.
            let listed = || self.entries.get(i).is_some_and(|e| !e.group.is_empty());
            let len = match () {
                () if words.is_empty() || rank == 3 && listed() => 0,
                () => name.len(),
            };
            hits.push((rank, len, i));
        }
        if hits.len() > limit && limit > 0 {
            hits.select_nth_unstable(limit - 1);
        }
        hits.truncate(limit);
        hits.sort_unstable();
        hits.iter().filter_map(|h| self.entries.get(h.2)).collect()
    }
    pub fn search_footprints(&self, query: &str, limit: usize) -> Vec<&str> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut hits: Vec<(bool, &str)> = Vec::new();
        for f in &self.footprints {
            let id = f.to_lowercase();
            if words.iter().all(|w| id.contains(w)) {
                let name = id.split_once(':').map_or(id.as_str(), |x| x.1);
                hits.push((!words.iter().any(|w| name.starts_with(w)), f));
            }
        }
        hits.sort_by_key(|h| h.0);
        hits.into_iter().take(limit).map(|h| h.1).collect()
    }
    /// Footprints that fit the symbol: its own first, then those that match its filters and have as many pads as the
    /// symbol has pins. Without filters, or when they are wrong, those of the packages with that many pins.
    pub fn footprints_for(&self, id: &str) -> Vec<&str> {
        let Some(e) = self.entry(id) else {
            return Vec::new();
        };
        if let Some(all) = catalog::packages(id) {
            let known = self.footprints.iter().filter(|f| all.contains(f));
            let mut known: Vec<&str> = known.map(String::as_str).collect();
            known.sort_by_key(|f| all.iter().position(|a| a == f));
            return known;
        }
        let own = self.footprints.iter().find(|f| **f == e.footprint);
        let filters: Vec<Vec<char>> = e
            .filters
            .iter()
            .map(|f| f.to_lowercase().chars().collect())
            .collect();
        let named: Vec<&String> = self
            .footprints
            .iter()
            .filter(|f| Some(*f) != own)
            .filter(|f| {
                let id = f.to_lowercase();
                let name = id.split_once(':').map_or(id.as_str(), |x| x.1);
                let (id, name): (Vec<char>, Vec<char>) =
                    (id.chars().collect(), name.chars().collect());
                // A filter with a library name is meant for the whole id.
                filters
                    .iter()
                    .any(|p| matches(p, if p.contains(&':') { &id } else { &name }))
            })
            .collect();
        let mut fits = self.with_pads(&named, |n| n == e.pins);
        if fits.is_empty() && own.is_none() && e.pins > 0 {
            // An exposed pad often has no pin, and a filter may be for the family only.
            fits = self.with_pads(&named, |n| n == e.pins + 1);
        }
        if fits.is_empty() && own.is_none() {
            let start = find::kind(&e.prefix);
            let usual: Vec<&String> = self
                .footprints
                .iter()
                .filter(|f| find::usual(f, start, e.pins))
                .collect();
            fits = self.with_pads(&usual, |n| n == e.pins || n == e.pins + 1);
        }
        own.into_iter().chain(fits).map(String::as_str).collect()
    }
    /// Those with a number of pads that is right.
    fn with_pads<'a>(
        &self,
        all: &[&'a String],
        right: impl Fn(u32) -> bool + Sync,
    ) -> Vec<&'a String> {
        let fits = parallel(all, &Cancel::default(), |f| {
            let text = self.footprint_file(f).map(std::fs::read_to_string);
            text.is_ok_and(|t| t.is_ok_and(|t| right(cc_kicad::pad_count(&t))))
        });
        let fits = all.iter().zip(fits.unwrap_or_default());
        fits.filter(|f| f.1).map(|f| *f.0).collect()
    }
    /// The full part with its footprint, ready to copy into a project.
    pub fn part(&self, id: &str, footprint: Option<&str>) -> Result<Part, String> {
        let missing = || format!("No library part {id}");
        let e = self.entry(id).ok_or_else(missing)?;
        if let Some(mut part) = catalog::part(&e.id) {
            if let Some(f) = footprint.filter(|f| !f.is_empty()) {
                part.footprint = Some(self.footprint(f)?);
                part.fields.insert("footprint".into(), f.into());
            }
            return Ok(part);
        }
        let (library, name) = e.id.split_once(':').ok_or_else(missing)?;
        let path = self.symbol_files.get(library).ok_or_else(missing)?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut part = own::read(&text, name)?;
        part.fields.remove("footprint");
        part.fields.insert("library".into(), e.id.clone());
        // A footprint the symbol names but nobody installed must not keep the symbol from being used.
        let wanted = footprint
            .filter(|f| !f.is_empty())
            .or_else(|| Some(e.footprint.as_str()).filter(|f| self.footprint_file(f).is_ok()));
        if let Some(f) = wanted {
            part.footprint = Some(self.footprint(f)?);
            part.fields.insert("footprint".into(), f.into());
        }
        Ok(part)
    }
    pub fn footprint(&self, id: &str) -> Result<Footprint, String> {
        let own = id
            .strip_prefix(catalog::LIBRARY)
            .and_then(|n| n.strip_prefix(':'));
        if let Some(mut f) = own.and_then(catalog::footprint) {
            f.name = id.into();
            return Ok(f);
        }
        let path = self.footprint_file(id)?;
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut f = cc_kicad::parse_footprint(&text).map_err(|e| format!("{id}: {e}"))?;
        f.height = own::height(&text);
        // With its library, so KiCad finds the original again on an exported board.
        f.name = id.into();
        Ok(f)
    }
    fn footprint_file(&self, id: &str) -> Result<PathBuf, String> {
        let missing = || format!("No library footprint {id}");
        let (library, name) = id.split_once(':').ok_or_else(missing)?;
        let dir = self.footprint_folders.get(library).ok_or_else(missing)?;
        let file = format!("{name}.kicad_mod");
        // The name comes from outside; it must not lead out of the library.
        let plain = Path::new(&file)
            .file_name()
            .is_some_and(|f| f == file.as_str());
        let path = dir.join(&file);
        (plain && path.is_file())
            .then_some(path)
            .ok_or_else(missing)
    }
}
/// `*` stands for any text, `?` for one character.
fn matches(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    // Where to continue when the text after the last star does not fit.
    let mut retry = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                retry = Some((p + 1, t));
                p += 1;
            }
            Some(c) if *c == '?' || *c == text[t] => (p, t) = (p + 1, t + 1),
            _ => match &mut retry {
                Some((after, from)) => {
                    *from += 1;
                    (p, t) = (*after, *from);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

static SHARED: RwLock<Option<Arc<Index>>> = RwLock::new(None);
/// The index the whole process shares. Until `open_shared` has finished it has only our own parts.
pub fn shared() -> Arc<Index> {
    opened().unwrap_or_else(own_parts)
}
/// The index of the parts that come with the program; it is always there.
pub fn own_parts() -> Arc<Index> {
    static OWN: OnceLock<Arc<Index>> = OnceLock::new();
    OWN.get_or_init(|| Arc::new(Index::own())).clone()
}
/// "CircuitCraft:LM358" for the name of a part that comes with the program; the simplest have a short name too.
pub fn own_id(name: &str) -> Option<String> {
    let name = match name {
        "R" => "Resistor",
        "C" => "Capacitor",
        "L" => "Inductor",
        name => name,
    };
    let id = format!("{}:{name}", catalog::LIBRARY);
    own_parts().entry(&id).is_some().then_some(id)
}
/// Is it the id of a part or a footprint that comes with the program?
pub fn is_own(id: &str) -> bool {
    id.strip_prefix(catalog::LIBRARY)
        .is_some_and(|n| n.starts_with(':'))
}
/// The index with the installed libraries; `None` while nobody has read them.
pub fn opened() -> Option<Arc<Index>> {
    SHARED.read().unwrap_or_else(|e| e.into_inner()).clone()
}
/// The STEP file a footprint's model path means, with KiCad's path variables resolved. `None` if it is not installed.
// shortcut: path variables from KiCad's own settings are not known here, only those of the environment and the
// installed libraries; share `folders::variables` when users keep models elsewhere
pub fn model_file(path: &str) -> Option<PathBuf> {
    static FOLDERS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    let find = |path: PathBuf| {
        // Many footprints name the VRML file that lies next to the STEP file.
        let step = |e: &str| path.with_extension(e);
        let known = path.extension().is_some_and(|e| {
            ["step", "stp", "wrl"].contains(&e.to_string_lossy().to_lowercase().as_str())
        });
        let own = Some(path.clone()).filter(|p| {
            p.extension()
                .is_some_and(|e| !e.eq_ignore_ascii_case("wrl"))
        });
        let all = own.into_iter().chain([step("step"), step("stp")]);
        all.filter(|p| known && p.is_absolute())
            .find(|p| p.is_file())
    };
    let Some((name, rest)) = path.strip_prefix("${").and_then(|p| p.split_once('}')) else {
        return find(PathBuf::from(path));
    };
    let rest = rest.trim_start_matches(['/', '\\']);
    if let Some(dir) = std::env::var_os(name).filter(|_| name.starts_with("KI"))
        && let Some(file) = find(PathBuf::from(dir).join(rest))
    {
        return Some(file);
    }
    let folders = FOLDERS.get_or_init(|| Folders::detect().footprints);
    // Any version of the library will do: the project may come from another KiCad.
    if name.ends_with("3DMODEL_DIR") || name == "KISYS3DMOD" {
        let models = folders
            .iter()
            .filter_map(|f| Some(f.parent()?.join("3dmodels")));
        models.into_iter().find_map(|d| find(d.join(rest)))
    } else if name.ends_with("_3RD_PARTY") {
        let own = |f: &PathBuf| {
            f.ancestors()
                .find(|a| a.ends_with("3rdparty"))
                .map(Path::to_path_buf)
        };
        folders
            .iter()
            .filter_map(own)
            .find_map(|d| find(d.join(rest)))
    } else {
        None
    }
}
/// Reads one library again after it was changed, if the shared index is open. The path is that of its symbol file.
pub fn refresh_shared(symbols: &Path) {
    let mut slot = SHARED.write().unwrap_or_else(|e| e.into_inner());
    if let Some(index) = slot.as_mut() {
        Arc::make_mut(index).reload(symbols);
    }
}
/// Builds or loads the shared index; blocks, so call it from a worker thread.
/// Call it again with other folders to replace the index.
pub fn open_shared(folders: &Folders, cancel: &Cancel) -> Result<(), String> {
    let index = Arc::new(build(folders, cancel)?);
    *SHARED.write().unwrap_or_else(|e| e.into_inner()) = Some(index);
    Ok(())
}
/// The shared index; if nobody opened one yet, that of the detected folders. Blocks while it is built.
pub fn open_default(cancel: &Cancel) -> Result<Arc<Index>, String> {
    // One build at a time; the others wait for its result.
    static BUILDING: Mutex<()> = Mutex::new(());
    let _one = BUILDING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(index) = opened() {
        return Ok(index);
    }
    let index = Arc::new(build(&Folders::detect(), cancel)?);
    // Folders the user chose may have arrived meanwhile; they win.
    let mut slot = SHARED.write().unwrap_or_else(|e| e.into_inner());
    Ok(slot.get_or_insert(index).clone())
}
fn build(folders: &Folders, cancel: &Cancel) -> Result<Index, String> {
    let cache = cache_file().ok_or("No folder for cached data; set HOME and restart")?;
    Index::open(folders, &cache, cancel)
}
static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
/// Tests and picture runs work in this folder instead of the user's. It counts for the whole program and only once.
pub fn use_home(dir: PathBuf) {
    let _ = HOME.set(dir);
}
/// The folder that everything of the user is below: the only place that decides it.
pub fn home() -> Option<PathBuf> {
    HOME.get().cloned().or_else(std::env::home_dir)
}
/// A folder that the system names in the environment; none in place of the user's home.
fn named(name: &str) -> Option<PathBuf> {
    let dir = std::env::var_os(name).filter(|_| HOME.get().is_none());
    dir.map(PathBuf::from).filter(|p| p.is_absolute())
}
/// The folder of this system for settings.
pub fn config_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return Some(home()?.join("Library/Application Support"));
    }
    let (name, usual) = match cfg!(windows) {
        true => ("APPDATA", "AppData/Roaming"),
        false => ("XDG_CONFIG_HOME", ".config"),
    };
    named(name).or_else(|| Some(home()?.join(usual)))
}
/// The file with the user's favorite and recent parts. `None` if there is no home folder.
pub fn marks_file() -> Option<PathBuf> {
    Some(config_dir()?.join("CircuitCraft/parts.json"))
}
fn cache_file() -> Option<PathBuf> {
    let (name, usual) = if cfg!(target_os = "macos") {
        ("", "Library/Caches")
    } else if cfg!(windows) {
        ("LOCALAPPDATA", "AppData/Local")
    } else {
        ("XDG_CACHE_HOME", ".cache")
    };
    let dir = named(name).or_else(|| Some(home()?.join(usual)))?;
    Some(dir.join("CircuitCraft/libraries.json"))
}

#[cfg(test)]
mod tests;
