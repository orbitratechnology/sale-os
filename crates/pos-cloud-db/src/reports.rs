//! The consolidated sales report (E14-T05): figures by day, register and tender over what
//! every register sent, and how complete they are per register.

use crate::sql::{DbError, Row, Sql};
use uuid::Uuid;

/// Figures for one group (see `pos_sync::reports::SalesReportRow`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Figures {
    pub key: String,
    pub label: String,
    pub sales_count: i64,
    pub gross: i64,
    pub tax: i64,
    pub discount: i64,
    pub returns_count: i64,
    pub refunds: i64,
}

fn figures(r: &Row) -> Result<Figures, DbError> {
    Ok(Figures {
        key: r.text(0)?,
        label: r.text(1)?,
        sales_count: r.int(2)?,
        gross: r.int(3)?,
        tax: r.int(4)?,
        discount: r.int(5)?,
        returns_count: r.int(6)?,
        refunds: r.int(7)?,
    })
}

const SUMS: &str =
    "sum(d.sales_count), sum(d.sales_total), sum(d.tax), sum(d.discount), sum(d.returns_count),
                    sum(d.refunds_total)";

/// Per business date (`YYYY-MM-DD`, both ends included).
pub fn by_day(db: &dyn Sql, from: &str, to: &str) -> Result<Vec<Figures>, DbError> {
    db.query(
        &format!(
            "SELECT d.business_date, d.business_date, {SUMS} FROM sales_by_day d
              WHERE d.business_date BETWEEN ? AND ? GROUP BY d.business_date ORDER BY 1"
        ),
        vec![from.into(), to.into()],
    )?
    .iter()
    .map(figures)
    .collect()
}

/// Per register, labelled with its code.
pub fn by_register(db: &dyn Sql, from: &str, to: &str) -> Result<Vec<Figures>, DbError> {
    db.query(
        &format!(
            "SELECT d.register_id, coalesce(min(r.code), d.register_id), {SUMS}
               FROM sales_by_day d LEFT JOIN registers r USING (register_id)
              WHERE d.business_date BETWEEN ? AND ? GROUP BY d.register_id ORDER BY 2"
        ),
        vec![from.into(), to.into()],
    )?
    .iter()
    .map(figures)
    .collect()
}

/// Per tender kind: confirmed tenders of live sales made in the range, and confirmed refunds of
/// returns made in the range, by the kind they were paid back with.
pub fn by_tender(db: &dyn Sql, from: &str, to: &str) -> Result<Vec<Figures>, DbError> {
    db.query(
        "SELECT kind, kind, sum(taken_count), sum(taken_total), 0, 0, sum(refunded_count), sum(refunded_total)
           FROM tenders_by_day WHERE business_date BETWEEN ? AND ? GROUP BY kind ORDER BY 1",
        vec![from.into(), to.into()],
    )?
    .iter()
    .map(figures)
    .collect()
}

/// Where one register stands with the cloud.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterState {
    pub register_id: Uuid,
    pub code: String,
    pub name: String,
    /// The later of its last accepted push and its last report of what it holds.
    pub last_ack_at: Option<i64>,
    /// What it last said it holds that the cloud has not accepted (`None`: never said).
    pub unsent: Option<i64>,
}

/// The registers with an active device, and where each stands.
pub fn completeness(db: &dyn Sql) -> Result<Vec<RegisterState>, DbError> {
    db.query(
        "SELECT r.register_id, r.code, r.name, r.last_push_at, r.unsent_at, r.unsent
           FROM registers r
          WHERE EXISTS (SELECT 1 FROM devices d WHERE d.register_id = r.register_id AND d.status = 'active')
          ORDER BY r.code",
        vec![],
    )?
    .iter()
    .map(|r| {
        Ok(RegisterState {
            register_id: r.uuid(0)?,
            code: r.text(1)?,
            name: r.text(2)?,
            last_ack_at: r.opt_int(3)?.max(r.opt_int(4)?),
            unsent: r.opt_int(5)?,
        })
    })
    .collect()
}
