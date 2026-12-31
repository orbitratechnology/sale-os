//! Reads for the kitchen (POS-024): the printers that make tickets, what goes to which, and the
//! tickets that wait.

use crate::store::SqliteStore;
use pos_application::devices::DeviceQueries;
use pos_application::kitchen::{KitchenQueries, OrderSettings, ROUTE, Station, TicketHead};
use pos_application::queries::QueryError;
use pos_application::records::{DeviceKind, KitchenTicketRecord, PrintStatus};
use pos_domain::{BusinessDate, CategoryId, KitchenTicketId, ProductId, RegisterId, Timestamp, UserId};
use std::collections::BTreeMap;

fn q(e: impl std::fmt::Display) -> QueryError {
    QueryError(e.to_string())
}

type TicketRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    String,
    i64,
    i64,
);

const TICKET_COLUMNS: &str =
    "ticket_id, register_id, cart_id, device_id, content_json, status, attempt_count,
  last_error_code, requested_by, created_at, updated_at";

fn ticket(row: TicketRow) -> Result<KitchenTicketRecord, QueryError> {
    let (id, register, cart, device, content, status, attempts, error, by, created, updated) = row;
    Ok(KitchenTicketRecord {
        ticket_id: id.parse().map_err(q)?,
        register_id: register.parse().map_err(q)?,
        cart_id: cart.parse().map_err(q)?,
        device_id: device.parse().map_err(q)?,
        content: serde_json::from_str(&content).map_err(q)?,
        status: PrintStatus::parse(&status)
            .ok_or_else(|| QueryError(format!("unknown print status {status:?}")))?,
        attempt_count: u32::try_from(attempts).map_err(q)?,
        last_error_code: error,
        requested_by: by.parse().map_err(q)?,
        created_at: Timestamp::from_millis(created),
        updated_at: Timestamp::from_millis(updated),
    })
}

#[async_trait::async_trait]
impl KitchenQueries for SqliteStore {
    async fn order_settings(&self) -> Result<OrderSettings, QueryError> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT key, value_json FROM business_settings
              WHERE key IN ('orders.mode', 'orders.send_when_paid', 'business.kind')",
        )
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        let text = |key: &str| {
            rows.iter()
                .find(|(k, _)| k == key)
                .map_or("", |(_, v)| v.trim().trim_matches('"'))
        };
        Ok(OrderSettings {
            on: pos_application::settings::takes_orders(text("orders.mode"), text("business.kind")),
            send_when_paid: text("orders.send_when_paid") != "false",
        })
    }

    async fn stations(&self, register: RegisterId) -> Result<Vec<Station>, QueryError> {
        let mut all = Vec::new();
        for d in self.devices(register).await? {
            if d.kind != DeviceKind::ReceiptPrinter || !d.enabled {
                continue;
            }
            let Some(route) = d.config.get(ROUTE) else {
                continue;
            };
            all.push((
                d.created_at,
                Station {
                    device_id: d.device_id,
                    name: d.name,
                    main: d.role == "main",
                    route: serde_json::from_value(route.clone()).map_err(q)?,
                    config: d.config,
                },
            ));
        }
        all.sort_by_key(|(at, s)| (*at, s.device_id));
        Ok(all.into_iter().map(|(_, s)| s).collect())
    }

    async fn categories_of(
        &self,
        products: &[ProductId],
    ) -> Result<BTreeMap<ProductId, Vec<CategoryId>>, QueryError> {
        let ids = serde_json::json!(products).to_string();
        let rows: Vec<(String, String)> = sqlx::query_as(
            "WITH RECURSIVE above(product_id, category_id, step) AS (
               SELECT product_id, category_id, 0 FROM products
                WHERE category_id IS NOT NULL AND product_id IN (SELECT value FROM json_each(?))
               UNION ALL
               SELECT a.product_id, c.parent_id, a.step + 1
                 FROM above a JOIN categories c ON c.category_id = a.category_id
                WHERE c.parent_id IS NOT NULL AND a.step < 10)
             SELECT product_id, category_id FROM above ORDER BY product_id, step",
        )
        .bind(ids)
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        let mut out: BTreeMap<ProductId, Vec<CategoryId>> = BTreeMap::new();
        for (product, category) in rows {
            out.entry(product.parse().map_err(q)?)
                .or_default()
                .push(category.parse().map_err(q)?);
        }
        Ok(out)
    }

    async fn last_order_number(&self, register: RegisterId, date: BusinessDate) -> Result<u32, QueryError> {
        let last: Option<i64> =
            sqlx::query_scalar("SELECT last FROM order_numbers WHERE register_id = ? AND business_date = ?")
                .bind(register.to_string())
                .bind(date.to_string())
                .fetch_optional(self.db().readers())
                .await
                .map_err(q)?;
        u32::try_from(last.unwrap_or(0)).map_err(q)
    }

    async fn ticket_head(&self, register: RegisterId, user: UserId) -> Result<TicketHead, QueryError> {
        let (register_code, timezone, sent_by, live): (String, String, Option<String>, bool) =
            sqlx::query_as(
                "SELECT r.code, b.timezone, (SELECT display_name FROM staff_users WHERE user_id = ?2),
                    EXISTS (SELECT 1 FROM device_identity WHERE mode = 'live')
               FROM registers r JOIN businesses b ON b.business_id = r.business_id WHERE r.register_id = ?1",
            )
            .bind(register.to_string())
            .bind(user.to_string())
            .fetch_one(self.db().readers())
            .await
            .map_err(q)?;
        Ok(TicketHead {
            register_code,
            sent_by: sent_by.unwrap_or_default(),
            practice: !live,
            timezone,
        })
    }

    async fn kitchen_ticket(&self, id: KitchenTicketId) -> Result<Option<KitchenTicketRecord>, QueryError> {
        let row: Option<TicketRow> = sqlx::query_as(&format!(
            "SELECT {TICKET_COLUMNS} FROM kitchen_tickets WHERE ticket_id = ?"
        ))
        .bind(id.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(ticket).transpose()
    }

    async fn open_tickets(
        &self,
        register: RegisterId,
        since: Timestamp,
    ) -> Result<Vec<KitchenTicketRecord>, QueryError> {
        let rows: Vec<TicketRow> = sqlx::query_as(&format!(
            "SELECT {TICKET_COLUMNS} FROM kitchen_tickets
              WHERE register_id = ? AND status IN ('queued', 'submitted', 'failed', 'unknown')
                AND created_at >= ?
              ORDER BY created_at, rowid"
        ))
        .bind(register.to_string())
        .bind(since.as_millis())
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter().map(ticket).collect()
    }
}
