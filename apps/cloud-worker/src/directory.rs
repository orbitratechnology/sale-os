//! The directory of owners, in D1.

use crate::storage::{from_js, into_js};
use pos_cloud_db::{DbError, Row, Shared, Value, check};
use worker::js_sys::Array;
use worker::send::SendFuture;
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::{D1Database, Env, SqlStorageValue};

pub struct Directory(D1Database);

impl Directory {
    pub fn of(env: &Env) -> worker::Result<Self> {
        env.d1("DIRECTORY").map(Self)
    }
}

fn failed(e: worker::Error) -> DbError {
    DbError::from_message(e.to_string())
}

fn row(js: &JsValue) -> Result<Row, DbError> {
    let columns: &Array = js.dyn_ref().ok_or_else(|| DbError::Failed("not a row".into()))?;
    columns
        .iter()
        .map(|v| from_js(SqlStorageValue::try_from(v).map_err(failed)?))
        .collect::<Result<_, _>>()
        .map(Row)
}

#[async_trait::async_trait]
impl Shared for Directory {
    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, DbError> {
        check(&params)?;
        SendFuture::new(async {
            let params: Vec<JsValue> = params.into_iter().map(|v| into_js(v).into()).collect();
            let rows = self
                .0
                .prepare(sql)
                .bind(&params)
                .map_err(failed)?
                .raw_js_value()
                .await
                .map_err(failed)?;
            rows.iter().map(row).collect()
        })
        .await
    }
}
