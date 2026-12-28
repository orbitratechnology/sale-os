//! The icon and colour of each way to pay: the same in the payment panel, the lists, the reports
//! and the web back office.

use crate::ui::{Mark, icons};
use pos_domain::catalog::Tint;
use pos_domain::settlement::TenderKind;

pub fn tender(kind: TenderKind) -> Mark {
    match kind {
        TenderKind::Cash => Mark::Icon(icons::BANKNOTE, Tint::Green),
        TenderKind::CardExternal => Mark::Icon(icons::CREDIT_CARD, Tint::Blue),
        TenderKind::BankTransferExternal => Mark::Icon(icons::LANDMARK, Tint::Violet),
        TenderKind::QrExternal => Mark::Icon(icons::QR_CODE, Tint::Teal),
        TenderKind::OtherExternal => Mark::Icon(icons::WALLET, Tint::Slate),
    }
}
