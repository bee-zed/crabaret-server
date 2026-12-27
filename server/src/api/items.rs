//! Browsing: the libraries, lists of films and series, one item, search, genres and people.
use crate::{dto, App};
use serde_json::{json, Map, Value};

pub(super) fn by_name(app: &App, kind: &str, name: &str, n: usize) -> Value {
    let id = dto::named_id(kind, name);
    let mut m = Map::new();
    for (k, v) in [
        ("Name", json!(name)),
        ("ServerId", json!(app.store.server_id)),
        ("Id", json!(id)),
        ("ChannelId", Value::Null),
        ("Type", json!(kind)),
        ("IsFolder", json!(false)),
        ("CanDelete", json!(false)),
        ("ImageTags", json!({})),
        ("BackdropImageTags", json!([])),
        ("ImageBlurHashes", json!({})),
        ("LocationType", json!("FileSystem")),
        ("MediaType", json!("Unknown")),
        (
            "UserData",
            json!({ "PlaybackPositionTicks": 0, "PlayCount": 0, "IsFavorite": false, "Played": false, "Key": format!("{kind}-{name}"), "ItemId": id }),
        ),
    ] {
        m.insert(k.into(), v);
    }
    if n > 0 {
        m.insert("ChildCount".into(), n.into());
    }
    Value::Object(m)
}
