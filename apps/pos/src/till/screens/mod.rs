//! What each place in the till shows.

use super::catalog::{self, Opening};
use super::state::Screen;
use super::{audit, cash, conflicts, reports, returns, sales, settings, stock};
use nsh_core::prelude::*;

pub fn screen(at: Screen) -> AnyElement {
    match at {
        Screen::Products => catalog::products().into_element(),
        Screen::Categories => catalog::categories().into_element(),
        Screen::Deals => catalog::deals().into_element(),
        Screen::Import => catalog::import().into_element(),
        Screen::Labels { of, back } => catalog::labels(of, back).into_element(),
        Screen::Editor {
            product,
            barcode,
            approval,
            back,
        } => catalog::editor(Opening {
            product,
            barcode,
            approval,
            back,
        })
        .into_element(),
        Screen::Sales => sales::sales().into_element(),
        Screen::Returns { receipt } => returns::returns(receipt).into_element(),
        Screen::Stock => stock::stock().into_element(),
        Screen::Drawer => cash::drawer().into_element(),
        Screen::Reports => reports::reports().into_element(),
        Screen::Audit => audit::audit().into_element(),
        Screen::Settings { group } => settings::settings(group.as_deref()).into_element(),
        Screen::Conflicts => conflicts::conflicts().into_element(),
        // The till is under every screen, not one of them.
        Screen::Till => view().into_element(),
    }
}
