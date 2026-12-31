/// An unknown key returns itself.
pub fn t(key: &str) -> &str {
    CATALOG
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, v)| *v)
}

const CATALOG: &[(&str, &str)] = &[
    ("ws.schematic", "Schematic"),
    ("ws.pcb", "PCB"),
    ("ws.simulate", "Simulate"),
    ("browser", "Browser"),
    ("properties", "Properties"),
    ("cancel", "Cancel"),
    ("apply", "Apply"),
    ("done", "Done"),
    ("search_commands", "Search commands"),
    ("assistant", "Assistant"),
    ("project.new", "New project"),
    ("project.sample", "Open sample"),
    ("project.open", "Open"),
    ("project.save", "Save"),
    ("project.inspect", "Inspect project"),
    ("edit.undo", "Undo"),
    ("edit.redo", "Redo"),
    ("edit.delete", "Delete"),
    ("schematic.place", "Place part"),
    ("schematic.move", "Move part"),
    ("schematic.rotate", "Rotate part"),
    ("schematic.mirror", "Mirror part"),
    ("schematic.wire", "Wire"),
    ("schematic.connect", "Connect pins"),
    ("schematic.set_field", "Edit field"),
    ("schematic.junction", "Junction"),
    ("net.list", "List nets"),
    ("erc.run", "Check electrical rules"),
    ("drc.run", "Check design rules"),
    ("board.update_from_schematic", "Update from schematic"),
    ("board.outline", "Board outline"),
    ("board.move", "Move footprint"),
    ("board.rotate", "Rotate footprint"),
    ("board.flip", "Flip footprint"),
    ("route.track", "Track"),
    ("route.via", "Via"),
    ("route.auto", "Autoroute"),
    ("route.unroute", "Unroute"),
    ("pour.create", "Copper pour"),
    ("pour.fill", "Fill pours"),
    ("sim.deck", "SPICE netlist"),
    ("sim.run", "Run simulation"),
    ("library.search", "Search parts"),
    ("library.import_kicad", "Import KiCad library"),
    ("export.gerber", "Export Gerber"),
    ("export.kicad_pcb", "Export KiCad board"),
    ("export.bom", "Export parts list"),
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
