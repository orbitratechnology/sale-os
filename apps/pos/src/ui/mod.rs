//! The app's component set, on `nsh_base`'s unstyled parts. Screens are built from these, so one
//! change restyles every screen. [`gallery`] shows all of them in every state.

mod button;
mod field;
pub mod gallery;
pub mod icons;
mod surface;
mod table;
mod tokens;
mod typography;

pub use button::{Kind, button, hint, icon_button, tip, tool_button};
pub use field::{
    Typing, choice, field, filter, none, number_text, search, segmented, text_box, text_input, toggle_row,
};
pub use icons::{icon, quiet_icon};
pub use surface::{
    Overlays, Width, badge, banner, card, dialog_actions, empty, focus_as_it_appears, loading, modal, page,
    page_under, progress, row, rule, spacer, upright_rule,
};
pub use table::{Brief, Column, Need, Rows, Table, column, table};
pub use tokens::{Tone, control_height, row_height, scrim, selected, tall_height, touch};
pub use typography::{body, caption, figure, heading, muted, strong, title, toned};
