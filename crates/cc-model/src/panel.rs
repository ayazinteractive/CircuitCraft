//! Several copies of the board on one panel, as assembly houses want them.
use crate::{Nm, Pt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Separation {
    /// A groove across the whole panel; only for boards with straight sides.
    VScore,
    /// Routed around, held by tabs with a row of small holes.
    #[default]
    Tabs,
}
/// Widths of the strips around the boards; 0 for none.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Rails {
    pub top: Nm,
    pub bottom: Nm,
    pub left: Nm,
    pub right: Nm,
}
impl Default for Rails {
    fn default() -> Self {
        Rails {
            top: Nm(5_000_000),
            bottom: Nm(5_000_000),
            left: Nm(0),
            right: Nm(0),
        }
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Tabs {
    pub width: Nm,
    /// On each side of a board that has a neighbour or a rail, fewer where the side is short.
    pub count: u32,
    /// Diameter and distance of the holes along the edge of the board.
    pub hole: Nm,
    pub pitch: Nm,
}
impl Default for Tabs {
    fn default() -> Self {
        Tabs {
            width: Nm(4_000_000),
            count: 2,
            hole: Nm(500_000),
            pitch: Nm(800_000),
        }
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Panel {
    pub columns: u32,
    pub rows: u32,
    /// Between boards, and between a board and a rail.
    pub gap: Nm,
    pub rails: Rails,
    /// Every second board is turned by half a turn, as the squares of a chessboard.
    pub turn: bool,
    pub separation: Separation,
    pub tabs: Tabs,
    /// Diameter of the holes in the corners of the rails; 0 for none.
    pub tooling: Nm,
    pub fiducials: bool,
    /// Name, revision and date on the rail.
    pub text: bool,
    /// The largest panel the fab takes, in either orientation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<Pt>,
}
impl Default for Panel {
    fn default() -> Self {
        Panel {
            columns: 2,
            rows: 2,
            gap: Nm(2_000_000),
            rails: Rails::default(),
            turn: false,
            separation: Separation::default(),
            tabs: Tabs::default(),
            tooling: Nm(2_000_000),
            fiducials: true,
            text: true,
            limit: None,
        }
    }
}
