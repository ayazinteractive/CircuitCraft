/// An unknown key returns itself.
pub fn t(key: &str) -> &str {
    CATALOG
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, v)| *v)
}

const CATALOG: &[(&str, &str)] = &[
    ("cancel", "Cancel"),
    ("apply", "Apply"),
    ("done", "Done"),
    ("search_commands", "Search commands"),
    ("assistant", "Assistant"),
    ("project.save", "Save"),
    ("edit.undo", "Undo"),
    ("edit.redo", "Redo"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_unknown_key_is_returned() {
        let unique: std::collections::BTreeSet<_> = CATALOG.iter().map(|(k, _)| k).collect();
        assert_eq!(unique.len(), CATALOG.len());
        assert_eq!(t("cancel"), "Cancel");
        assert_eq!(t("no.such"), "no.such");
    }
}
