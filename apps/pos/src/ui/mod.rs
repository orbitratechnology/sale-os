//! The app's component set, on `nsh_base`'s unstyled parts. Screens are built from these, so one
//! change restyles every screen. [`gallery`] shows all of them in every state.

mod button;
mod field;
pub mod gallery;
pub mod icons;
mod looks;
mod menu;
mod motion;
mod palette;
mod period;
mod picture;
mod surface;
mod table;
mod tiles;
mod tokens;
mod typography;

pub use button::{
    Kind, button, choice_button, frameless, hint, icon_button, key, link, minor_button, nav_icon, nav_item,
    stacked_button, tab_item, tab_row, tip, tool_button,
};
pub use field::{
    Typing, choice, field, filter, none, number_text, option_card, search, segmented, text_box, text_input,
    tick, toggle_row,
};
pub use icons::{glyph, icon, quiet_icon};
pub use looks::{appearance, language, language_picker};
pub use menu::{menu_action, menu_section, more_menu, named_menu};
pub use motion::{arrives, pulses, refuses};
pub use palette::{Action, palette};
pub use period::{Period, day, period};
pub use picture::{Photos, Slot, initials, mark, picture, portrait};
pub use surface::{
    Overlays, Width, badge, banner, bar, card, cover, dialog_actions, empty, fact, focus_as_it_appears,
    headline, loading, modal, page, page_under, pane, pane_actions, part, progress, roomy, row, rule,
    scroller, setting, spacer, split, stack, sum, upright_rule, whole_window,
};
pub use table::{Brief, Column, Mark, Need, Rows, Table, column, lines, short_table, table};
pub use tiles::{Choice, Press, Tile, chip, marked, tiles};
pub use tokens::{
    Lift, Lifts, Pace, Tone, chip_height, control_height, eased, lifted, phone, row_height, scrim, selected,
    selected_ink, snug_height, tall_height, tint_ink, tint_soft, touch, unborn,
};
pub use typography::{big, body, caption, figure, heading, muted, strong, title, toned};
