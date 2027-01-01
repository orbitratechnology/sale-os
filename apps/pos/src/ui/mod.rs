//! The app's component set, on `nsh_base`'s unstyled parts. Screens are built from these, so one
//! change restyles every screen. [`gallery`] shows all of them in every state.

mod brands;
mod button;
mod field;
pub mod gallery;
mod holds;
pub mod icons;
mod keypad;
mod looks;
mod menu;
mod motion;
mod palette;
mod period;
mod picture;
mod roam;
mod surface;
mod swatches;
mod table;
mod tiles;
mod tokens;
mod touch;
mod typography;
mod usual;

pub use brands::{Brand, logo, place_mark};
pub use button::{
    Kind, PRESSED, Round, button, by_hand, chip_button, choice_button, frameless, hint, icon_button, key,
    key_cap, link, main_button, minor_button, nav_item, rail_item, round_button, stacked_button, tab_item,
    tab_row, tip, tool_button, way_button,
};
pub use field::{
    Entry, Known, Typing, choice, choice_of, entered, entry, field, filter, look_card, none, onwards,
    option_card, parts, password, pick_row, picture_card, search, segmented, text_box, text_input, tick,
    toggle_row, told_box,
};
pub use holds::{Holds, is_email, phones_of};
pub use icons::{glyph, icon, quiet_icon};
pub use keypad::{number_pad, pad_key};
pub use looks::{appearance, control_sizes, language, language_picker};
pub use menu::{menu_action, menu_section, more_menu, named_menu, pill, pill_button, pill_menu};
pub use motion::{arrives, pulses, refuses};
pub use palette::{Action, palette};
pub use period::{Period, day, period};
pub use picture::{Photos, Slot, initials, mark, monogram, picture, portrait, poster, shop_mark};
pub use roam::Roam;
pub use surface::{
    Overlays, Width, anew, badge, banner, bar, card, cover, dashes, dialog_actions, edge, empty, fact,
    focus_as_it_appears, guarded, headline, inset, label, loading, modal, page, page_under, pane,
    pane_actions, part, progress, roomy, row, rule, scroller, setting, spacer, split, stack, state, sum,
    trend, upright_rule, whole_window,
};
pub use swatches::{colour_dot, shade, swatches};
pub use table::{Brief, Column, Mark, Need, Rows, Table, column, lines, short_table, table};
pub use tiles::{Choice, Count, Faces, Press, Shape, Size, Tile, dot, marked, shelf_button, sketch, tiles};
pub use tokens::{
    Lift, Lifts, Pace, Tone, card_colour, chip_height, control_height, eased, ink, lifted, low, on_primary,
    page_colour, paper, phone, primary, row_height, scrim, selected, selected_ink, snug_height, tall_height,
    tint_ink, tint_soft, unborn,
};
pub use touch::{Targets, pressed_with, set_targets, targets, touch};
pub use typography::{big, body, caption, figure, heading, muted, sized, strong, title, toned, unbroken};
pub use usual::usual;
