//! The home screen: rows of films and series that the server chooses.
use super::signed::Signed;
use super::Out;
use crate::http::ok;
use crate::rows::{self, Row};
use crate::util::{now, TICKS};
use serde_json::{json, Value};

/// The rows for this person today. Here `limit` counts rows, not items.
pub(super) fn rows(r: &Signed) -> Out {
    // UTC days since 1970: what is chosen by chance stays the same until the next one
    let day = now() / (TICKS * 86_400);
    let limit = r.limit.filter(|n| *n > 0).unwrap_or(rows::MOST_ROWS);
    let all: Vec<Value> = rows::rows(&r.l, &r.data, &r.user.id, day, limit)
        .into_iter()
        .map(|row| row_json(r, row))
        .collect();
    Ok(ok(json!({ "Rows": all })))
}

fn row_json(r: &Signed, row: Row) -> Value {
    let items: Vec<Value> = row.items.into_iter().map(|i| r.listed(i)).collect();
    json!({
        "Id": row.id,
        "Kind": row.kind,
        "Title": row.title,
        "Subject": row.subject,
        "Items": items,
        "More": row.more,
    })
}
