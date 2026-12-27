//! What each place in the till shows.

use super::catalog::{self, Opening};
use super::state::Screen;
use super::{audit, cash, reports, returns, sales, stock};
use crate::ui::{self, icons};
use nsh_core::prelude::*;

pub fn screen(at: Screen) -> AnyElement {
    match at {
        Screen::Products => catalog::products().into_element(),
        Screen::Categories => catalog::categories().into_element(),
        Screen::Import => catalog::import().into_element(),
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
        at => {
            let name = at.clone();
            ui::page(
                move || name.title(),
                view(),
                ui::empty(icons::PACKAGE, move || at.title(), || t!("common.loading")),
            )
            .into_element()
        }
    }
}
