//! Orders of a restaurant or a cafe (POS-021 to POS-025): tables, takeaway, notes, extras, split
//! bills, and the kitchen's printers.

use super::device::PrintedDto;
use super::sale::display_cart;
use crate::api::app::err;
use crate::dto::CartViewDto;
use crate::{ApiError, AppServices, card_guard};
use pos_application::kitchen::TicketsPrinted;
use pos_application::records::{KitchenTicketRecord, PrintStatus};
use pos_domain::order::Dish;
use pos_domain::{CartId, CartLineId, DeviceId, KitchenTicketId, Quantity, VariantId};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Puts the open order on a table, or moves it there. Empty: on none.
pub async fn order_set_table(services: &AppServices, table: String) -> Result<CartViewDto, ApiError> {
    card_guard::check("order_set_table", &json!({"table": &table}))?;
    let ctx = services.context().await?;
    let view = services.app()?.carts.set_table(&ctx, &table).await.map_err(err)?;
    CartViewDto::from_view(&view)
}

/// Starts an order on a table. An open sale with items is parked first.
pub async fn order_open_table(services: &AppServices, table: String) -> Result<CartViewDto, ApiError> {
    card_guard::check("order_open_table", &json!({"table": &table}))?;
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .open_table(&ctx, &table)
        .await
        .map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// Eaten elsewhere: without the service charge and on no table.
pub async fn order_set_takeaway(services: &AppServices, on: bool) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services.app()?.carts.set_takeaway(&ctx, on).await.map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

/// "No onion". Empty takes the note away.
pub async fn order_set_note(
    services: &AppServices,
    line_id: CartLineId,
    note: String,
) -> Result<CartViewDto, ApiError> {
    card_guard::check("order_set_note", &json!({"note": &note}))?;
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .set_note(&ctx, line_id, &note)
        .await
        .map_err(err)?;
    CartViewDto::from_view(&view)
}

/// One more of a product on each of an item.
pub async fn order_add_extra(
    services: &AppServices,
    line_id: CartLineId,
    variant_id: VariantId,
) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .add_extra(&ctx, line_id, variant_id)
        .await
        .map_err(err)?;
    display_cart(services, &view, Some(line_id));
    CartViewDto::from_view(&view)
}

/// Tells the kitchen what changed since it was last told. `again`: the whole order once more. The
/// tickets are printed by [`kitchen_print`].
pub async fn order_send(services: &AppServices, revision: u32, again: bool) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let view = services
        .app()?
        .carts
        .send_order(&ctx, u64::from(revision), again)
        .await
        .map_err(err)?;
    CartViewDto::from_view(&view)
}

/// So many of a line go onto the new bill.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickDto {
    pub line_id: CartLineId,
    pub quantity: Quantity,
}

/// Takes some items onto a bill of their own, which is then the open one. The rest is parked.
pub async fn order_split(
    services: &AppServices,
    revision: u32,
    picks: Vec<PickDto>,
) -> Result<CartViewDto, ApiError> {
    let ctx = services.context().await?;
    let picks: Vec<_> = picks.into_iter().map(|p| (p.line_id, p.quantity)).collect();
    let view = services
        .app()?
        .carts
        .split(&ctx, u64::from(revision), &picks)
        .await
        .map_err(err)?;
    display_cart(services, &view, None);
    CartViewDto::from_view(&view)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillPrintedDto {
    pub cart: CartViewDto,
    pub printed: PrintedDto,
}

/// Prints what is owed, for the guests to see before they pay.
pub async fn order_bill_print(
    services: &AppServices,
    cart_id: CartId,
    revision: u32,
) -> Result<BillPrintedDto, ApiError> {
    let ctx = services.context().await?;
    let app = services.app()?;
    let (document, view) = app
        .checkout
        .bill(&ctx, cart_id, u64::from(revision))
        .await
        .map_err(err)?;
    let printed = app
        .prints
        .print_once(&ctx, "bill", &document)
        .await
        .map_err(err)?;
    Ok(BillPrintedDto {
        cart: CartViewDto::from_view(&view)?,
        printed: printed.into(),
    })
}

/// A ticket the kitchen has not got yet, or nobody knows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KitchenTicketDto {
    pub ticket_id: KitchenTicketId,
    pub station: String,
    pub table: Option<String>,
    pub number: Option<u32>,
    pub takeaway: bool,
    /// `"queued"`, `"submitted"`, `"failed"` or `"unknown"` (it may be on paper).
    pub status: String,
    /// Why it did not print: `paper_out`, `disconnected`, `no_printer`, …
    pub why: Option<String>,
    /// RFC 3339.
    pub sent_at: String,
    /// What it says, briefly: "2 Kottu", "- 1 Fried rice" for what is cancelled.
    pub items: Vec<String>,
}

fn briefly(cancelled: bool, d: &Dish) -> String {
    let milli = d.quantity.milli();
    let many = if milli % 1000 == 0 {
        (milli / 1000).to_string()
    } else {
        format!("{}.{:03}", milli / 1000, milli % 1000)
    };
    format!("{}{many} {}", if cancelled { "\u{2212} " } else { "" }, d.name)
}

fn ticket_dto(t: KitchenTicketRecord) -> KitchenTicketDto {
    KitchenTicketDto {
        ticket_id: t.ticket_id,
        station: t.content.station,
        table: t.content.table,
        number: t.content.number,
        takeaway: t.content.takeaway,
        // A ticket the till was printing when it stopped may be on paper.
        status: match t.status {
            PrintStatus::Submitted => PrintStatus::Unknown,
            other => other,
        }
        .as_str()
        .to_owned(),
        why: t.last_error_code,
        sent_at: t.created_at.to_rfc3339(),
        items: t
            .content
            .changes
            .iter()
            .map(|c| briefly(c.cancelled, &c.dish))
            .collect(),
    }
}

/// How a round of printing went.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KitchenDto {
    pub printed: u32,
    /// The printers that did not print, and why (empty: nobody knows).
    pub trouble: Vec<KitchenTroubleDto>,
    pub waiting: Vec<KitchenTicketDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KitchenTroubleDto {
    pub station: String,
    pub why: String,
}

async fn kitchen_dto(services: &AppServices, done: TicketsPrinted) -> Result<KitchenDto, ApiError> {
    let ctx = services.context().await?;
    let waiting = services.app()?.kitchen.waiting(&ctx).await.map_err(err)?;
    Ok(KitchenDto {
        printed: u32::try_from(done.printed).unwrap_or(u32::MAX),
        trouble: done
            .trouble
            .into_iter()
            .map(|(station, why)| KitchenTroubleDto { station, why })
            .collect(),
        waiting: waiting.into_iter().map(ticket_dto).collect(),
    })
}

/// Prints the tickets that wait. `fresh`: only what a cook is still waiting for, as the till does by
/// itself.
pub async fn kitchen_print(services: &AppServices, fresh: bool) -> Result<KitchenDto, ApiError> {
    let ctx = services.context().await?;
    let done = services
        .app()?
        .kitchen
        .print_waiting(&ctx, fresh)
        .await
        .map_err(err)?;
    kitchen_dto(services, done).await
}

/// The tickets that wait.
pub async fn kitchen_waiting(services: &AppServices) -> Result<KitchenDto, ApiError> {
    kitchen_dto(services, TicketsPrinted::default()).await
}

/// `done`: the ticket is on paper, or nobody needs it any more. Else it prints now.
pub async fn kitchen_ticket_settle(
    services: &AppServices,
    ticket_id: KitchenTicketId,
    done: bool,
) -> Result<KitchenDto, ApiError> {
    let ctx = services.context().await?;
    let ticket = services
        .app()?
        .kitchen
        .settle(&ctx, ticket_id, done)
        .await
        .map_err(err)?;
    let mut round = TicketsPrinted::default();
    match ticket.status {
        PrintStatus::Completed if !done => round.printed = 1,
        PrintStatus::Failed | PrintStatus::Unknown => round
            .trouble
            .push((ticket.content.station, ticket.last_error_code.unwrap_or_default())),
        _ => {}
    }
    kitchen_dto(services, round).await
}

/// Prints a ticket with nothing on it, to see that a printer is where it should be.
pub async fn kitchen_printer_test(
    services: &AppServices,
    device_id: DeviceId,
) -> Result<PrintedDto, ApiError> {
    let ctx = services.context().await?;
    let result = services.app()?.kitchen.test(&ctx, device_id).await.map_err(err)?;
    Ok(result.into())
}
