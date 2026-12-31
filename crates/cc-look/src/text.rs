/// An unknown key returns itself.
pub fn t(key: &str) -> &str {
    CATALOG
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, v)| *v)
}

/// "1 part", "2 parts".
pub fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

const CATALOG: &[(&str, &str)] = &[
    ("cancel", "Cancel"),
    ("apply", "Apply"),
    ("done", "Done"),
    ("search", "Search"),
    ("search_hint", "Search commands, sheets, parts and nets"),
    (
        "chat_empty",
        "Connect an agent, then ask it to draw, check, simulate or route this project.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_thing_is_singular() {
        let all = [0, 1, 2].map(|n| count(n, "file"));
        assert_eq!(all, ["0 files", "1 file", "2 files"]);
    }
    #[test]
    fn keys_are_unique_and_unknown_key_is_returned() {
        let unique: std::collections::BTreeSet<_> = CATALOG.iter().map(|(k, _)| k).collect();
        assert_eq!(unique.len(), CATALOG.len());
        assert_eq!(t("cancel"), "Cancel");
        assert_eq!(t("no.such"), "no.such");
    }
}
