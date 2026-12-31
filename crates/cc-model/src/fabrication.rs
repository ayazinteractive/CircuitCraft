//! What the maker of the board is told beside its layers, and the sets of files that are exported together.
use crate::*;

/// What is on the bare copper, by the name the maker knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    Hasl,
    LeadFreeHasl,
    Enig,
    HardGold,
    Osp,
    ImmersionSilver,
    ImmersionTin,
}
impl Surface {
    pub const ALL: [Surface; 7] = [
        Surface::Hasl,
        Surface::LeadFreeHasl,
        Surface::Enig,
        Surface::HardGold,
        Surface::Osp,
        Surface::ImmersionSilver,
        Surface::ImmersionTin,
    ];
    pub fn words(self) -> &'static str {
        match self {
            Surface::Hasl => "HASL, with lead",
            Surface::LeadFreeHasl => "HASL, lead-free",
            Surface::Enig => "ENIG (immersion gold)",
            Surface::HardGold => "Hard gold",
            Surface::Osp => "OSP",
            Surface::ImmersionSilver => "Immersion silver",
            Surface::ImmersionTin => "Immersion tin",
        }
    }
    /// How it looks.
    pub fn pads(self) -> PadFinish {
        match self {
            Surface::Enig | Surface::HardGold | Surface::Osp => PadFinish::Gold,
            _ => PadFinish::Tin,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SilkColor {
    #[default]
    White,
    Black,
    Yellow,
}
/// What the tracks of a net class must have.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Impedance {
    pub ohms: f64,
    /// Plus and minus, in percent.
    pub tolerance: f64,
    /// Between the two tracks of a pair, not against the plane.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pair: bool,
}
/// Colour of the mask, look of the pads and the vias are in `Board::finish`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fabrication {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<Surface>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silk: Option<SilkColor>,
    /// Class 1, 2 or 3 of IPC-6012.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<u8>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub impedance: BTreeMap<ClassId, Impedance>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}
impl Fabrication {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    Gerber,
    Ipc2581,
    Odb,
    Ipc356,
    BomCsv,
    BomHtml,
    PickPlace,
    SchematicPdf,
    BoardPdf,
    Step,
    KicadPcb,
    Panel,
}
impl Output {
    pub const ALL: [(Output, &'static str); 12] = [
        (Output::Gerber, "Gerber and drill files"),
        (Output::Ipc2581, "IPC-2581"),
        (Output::Odb, "ODB++"),
        (Output::Ipc356, "Test netlist, IPC-D-356A"),
        (Output::BomCsv, "Parts list, CSV"),
        (Output::BomHtml, "Parts list, HTML"),
        (Output::PickPlace, "Pick and place"),
        (Output::SchematicPdf, "Schematic, PDF"),
        (Output::BoardPdf, "Board, PDF"),
        (Output::Step, "3D board, STEP"),
        (Output::KicadPcb, "KiCad board"),
        (Output::Panel, "Panel"),
    ];
}
/// A set of files that is exported with one click.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputJob {
    /// Different for every job, whatever the case.
    pub name: String,
    pub what: BTreeSet<Output>,
    /// `None` is the base design, whichever variant is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<VariantId>,
    /// Below the folder the export is given. `{project}`, `{job}`, `{revision}`, `{variant}` and `{date}` are filled in.
    pub folder: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_projects_have_neither() {
        let mut p = samples::divider();
        let old = serde_json::to_string(&p).unwrap();
        assert!(!old.contains("fabrication") && !old.contains("jobs"));
        p.fabrication = Fabrication {
            surface: Some(Surface::LeadFreeHasl),
            class: Some(2),
            ..Default::default()
        };
        p.jobs.push(OutputJob {
            name: "Fab".into(),
            what: [Output::Gerber, Output::Ipc356].into(),
            variant: None,
            folder: "{project}-{revision}".into(),
        });
        let text = serde_json::to_string(&p).unwrap();
        assert!(
            text.contains(r#""surface":"lead_free_hasl","class":2}"#),
            "{text}"
        );
        assert_eq!(serde_json::from_str::<Project>(&text).unwrap(), p);
        assert_eq!(serde_json::from_str::<Project>(&old).unwrap().jobs, []);
    }
}
