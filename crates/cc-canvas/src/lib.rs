//! Drawing and hit testing. Never changes the model.
pub mod board;
pub mod board3d;
pub mod plot;
pub mod schematic;
pub mod view;
pub use view::View;

/// The name of a net for people: SPICE calls ground "0", everybody else calls it GND.
pub fn net_label(name: &cc_model::NetName) -> &str {
    if name.0 == "0" { "GND" } else { &name.0 }
}
