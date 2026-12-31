//! Where the libraries are.
use crate::Folders;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn env(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os(name).map(PathBuf::from);
    path.filter(|p| p.is_absolute())
}
/// Folders below `dir` named after a KiCad version, the newest first.
fn versions(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<((u32, u32), String, PathBuf)> = children(dir)
        .into_iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?.to_string();
            let (a, b) = name.split_once('.')?;
            Some(((a.parse().ok()?, b.parse().ok()?), name, p))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, name, p)| (name, p)).collect()
}
pub(crate) fn children(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}
/// Folders with `symbols` and `footprints` of an installed KiCad.
fn installations() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(target_os = "macos") {
        let bundle = "Applications/KiCad/KiCad.app/Contents/SharedSupport";
        out.push(Path::new("/").join(bundle));
        out.extend(std::env::home_dir().map(|h| h.join(bundle)));
    } else if cfg!(windows) {
        for base in ["ProgramFiles", "LOCALAPPDATA"].into_iter().filter_map(env) {
            for dir in [base.join("KiCad"), base.join("Programs/KiCad")] {
                out.extend(versions(&dir).into_iter().map(|v| v.1.join("share/kicad")));
            }
        }
    } else {
        out.extend(
            [
                "/usr/share/kicad",
                "/usr/local/share/kicad",
                "/var/lib/flatpak/app/org.kicad.KiCad/current/active/files/share/kicad",
                "/snap/kicad/current/usr/share/kicad",
            ]
            .map(PathBuf::from),
        );
    }
    out.retain(|p| p.is_dir());
    out
}
fn preferences() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(std::env::home_dir()?.join("Library/Preferences/kicad"))
    } else if cfg!(windows) {
        Some(env("APPDATA")?.join("kicad"))
    } else {
        let config = env("XDG_CONFIG_HOME");
        Some(config.or_else(|| Some(std::env::home_dir()?.join(".config")))?)
            .map(|c| c.join("kicad"))
    }
}

pub(crate) fn detect() -> Folders {
    let installed = installations();
    let user = env("KICAD_DOCUMENTS_HOME").or_else(|| {
        let base = if cfg!(target_os = "macos") || cfg!(windows) {
            "Documents/KiCad"
        } else {
            ".local/share/kicad"
        };
        Some(std::env::home_dir()?.join(base))
    });
    let user = user.map_or(Vec::new(), |u| versions(&u));
    let prefs = preferences().map_or(Vec::new(), |p| versions(&p));
    let mut out = Folders::default();
    if let Some(dir) = crate::own::root() {
        out.symbols.push(dir.clone());
        out.footprints.push(dir);
    }
    // The user's choices come first: of two libraries with one name, the first wins.
    if let Some((version, dir)) = prefs.first() {
        let vars = variables(version, dir, &installed, &user);
        table(&dir.join("sym-lib-table"), &vars, &mut out.symbols, 0);
        table(&dir.join("fp-lib-table"), &vars, &mut out.footprints, 0);
    }
    for (_, dir) in &user {
        out.symbols.push(dir.join("symbols"));
        out.footprints.push(dir.join("footprints"));
        // Packages of the KiCad plugin manager, one folder each.
        out.symbols.extend(children(&dir.join("3rdparty/symbols")));
        out.footprints
            .extend(children(&dir.join("3rdparty/footprints")));
    }
    for dir in &installed {
        out.symbols.push(dir.join("symbols"));
        out.footprints.push(dir.join("footprints"));
    }
    // The libraries of an installation are listed one by one in the table; its folder covers them.
    for list in [&mut out.symbols, &mut out.footprints] {
        let whole: Vec<PathBuf> = installed
            .iter()
            .flat_map(|d| [d.join("symbols"), d.join("footprints")])
            .collect();
        list.retain(|p| p.exists() && !p.parent().is_some_and(|d| whole.iter().any(|w| w == d)));
        let mut seen = std::collections::BTreeSet::new();
        list.retain(|p| seen.insert(p.clone()));
    }
    out
}
/// The path variables a library table may use: built in, overridden by the user's settings and the environment.
fn variables(
    version: &str,
    prefs: &Path,
    installed: &[PathBuf],
    user: &[(String, PathBuf)],
) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    let major = version.split('.').next().unwrap_or_default();
    if let Some(dir) = installed.first() {
        for (name, folder) in [
            ("SYMBOL", "symbols"),
            ("FOOTPRINT", "footprints"),
            ("TEMPLATE", "template"),
        ] {
            out.insert(format!("KICAD{major}_{name}_DIR"), dir.join(folder));
        }
    }
    if let Some((_, dir)) = user.iter().find(|u| u.0 == version) {
        out.insert(format!("KICAD{major}_3RD_PARTY"), dir.join("3rdparty"));
        out.insert("KICAD_USER_DIR".into(), dir.clone());
    }
    let common = std::fs::read(prefs.join("kicad_common.json")).unwrap_or_default();
    let common: serde_json::Value = serde_json::from_slice(&common).unwrap_or_default();
    for (k, v) in common["environment"]["vars"]
        .as_object()
        .into_iter()
        .flatten()
    {
        out.extend(v.as_str().map(|v| (k.clone(), v.into())));
    }
    for (k, v) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("KICAD")) {
        out.insert(k.to_string_lossy().into_owned(), v.into());
    }
    out
}
/// Adds the libraries of a table. An entry may name another table.
// shortcut: a library is known by its file name, not by the nickname in the table; keep a name map when users rename them
fn table(path: &Path, vars: &BTreeMap<String, PathBuf>, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for (kind, uri) in cc_kicad::library_table(&text).unwrap_or_default() {
        let Some(path) = expand(&uri, vars).filter(|p| p.is_absolute()) else {
            continue;
        };
        if kind == "Table" && depth < 4 {
            table(&path, vars, out, depth + 1);
        } else if kind == "KiCad" {
            out.push(path);
        }
    }
}
/// Replaces `${NAME}`; `None` if one is unknown, such as the folder of a project.
fn expand(uri: &str, vars: &BTreeMap<String, PathBuf>) -> Option<PathBuf> {
    let mut out = String::new();
    let mut rest = uri;
    while let Some((before, after)) = rest.split_once("${") {
        let (name, after) = after.split_once('}')?;
        out += before;
        out += vars.get(name)?.to_str()?;
        rest = after;
    }
    Some(PathBuf::from(out + rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tables_name_libraries_and_other_tables() {
        let dir = crate::tests::folder("tables");
        let vars = BTreeMap::from([("HERE".to_string(), dir.clone())]);
        std::fs::write(
            dir.join("a"),
            r#"(sym_lib_table (version 7)
 (lib (name "X") (type "KiCad") (uri "${HERE}/x.kicad_sym") (options "") (descr ""))
 (lib (name "Off") (type "KiCad") (uri "/off.kicad_sym") (disabled))
 (lib (name "P") (type "KiCad") (uri "${KIPRJMOD}/p.kicad_sym"))
 (lib (name "Old") (type "Legacy") (uri "/old.lib"))
 (lib (name "More") (type "Table") (uri "${HERE}/a")))"#,
        )
        .unwrap();
        let mut out = Vec::new();
        table(&dir.join("a"), &vars, &mut out, 0);
        out.dedup();
        assert_eq!(out, [dir.join("x.kicad_sym")]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
