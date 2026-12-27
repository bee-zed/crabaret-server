//! What a user has watched, how far, and what they marked as a favourite.
use crate::http::ok;
use crate::library::{Item, Library};
use crate::{dto, App};
use axum::response::Response;
use serde_json::json;

pub(super) fn changed(app: &App, l: &Library, user: &str, i: &Item) -> Response {
    let d = dto::user_data(l, &app.store.all_data(user), i);
    app.tell(
        "UserDataChanged",
        json!({ "UserId": user, "UserDataList": [d] }),
    );
    ok(d)
}
