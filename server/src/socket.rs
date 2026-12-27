//! The live connection: tells open apps about changes, so that they need not keep asking.
use crate::{api::Caller, dto, store::User, util::*, App};
use axum::extract::ws::{Message, WebSocket};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::sync::broadcast::error::RecvError;

fn message(kind: &str, data: Value) -> Message {
    Message::Text(
        json!({ "MessageType": kind, "MessageId": dashed(&random_hex(16)), "Data": data })
            .to_string()
            .into(),
    )
}
fn sessions(app: &App, me: &User) -> Value {
    let l = app.library_of(me);
    app.store
        .sessions()
        .iter()
        .filter(|s| now() - s.seen < 960 * TICKS)
        .map(|s| dto::session(app, &l, s))
        .collect::<Vec<_>>()
        .into()
}
/// Only what this person may see. Nothing at all when the change was elsewhere.
fn library_changed(me: &User, mut v: Value) -> Option<Value> {
    let homes = v.as_object_mut()?.remove("Homes").unwrap_or_default();
    let Some(mine) = me.limits() else {
        return Some(v);
    };
    let mut any = false;
    for k in ["ItemsAdded", "ItemsRemoved", "ItemsUpdated"] {
        let a = v[k].as_array_mut()?;
        a.retain(|i| {
            homes[i.as_str().unwrap_or("")]
                .as_array()
                .is_some_and(|h| h.iter().any(|h| mine.iter().any(|m| h == m.as_str())))
        });
        any |= !a.is_empty();
    }
    v["CollectionFolders"]
        .as_array_mut()?
        .retain(|f| mine.iter().any(|m| f == m.as_str()));
    any.then_some(v)
}
pub async fn run(app: Arc<App>, me: Caller, mut s: WebSocket) {
    let (mut news, mut ended) = (app.news.subscribe(), app.store.ended.subscribe());
    // Rights may change while the connection stays open
    let user = |app: &App| app.store.user(&me.user.id);
    let (mut want_sessions, mut want_tasks) = (false, false);
    if s.send(message("ForceKeepAlive", 60.into())).await.is_err() {
        return;
    }
    // It may have ended before the line above began to listen
    if app.store.session(&me.session.token).is_none() {
        return;
    }
    loop {
        // An app that has said nothing for three minutes is gone
        let out = tokio::select! {
            // Signed out, here or by somebody else, or the password was changed
            _ = ended.changed() => {
                if app.store.session(&me.session.token).is_none() {
                    return;
                }
                None
            }
            m = tokio::time::timeout(Duration::from_secs(180), s.recv()) => {
                let Ok(Some(Ok(m))) = m else { return };
                let Message::Text(t) = m else { continue };
                let v: Value = serde_json::from_str(&t).unwrap_or_default();
                app.store.touch(&me.session.token);
                match v["MessageType"].as_str().unwrap_or("") {
                    "KeepAlive" => {
                        let answer = json!({
                            "MessageType": "KeepAlive",
                            "MessageId": dashed(&random_hex(16)),
                        });
                        Some(Message::Text(answer.to_string().into()))
                    }
                    "SessionsStart" if user(&app).is_some_and(|u| u.admin) => {
                        want_sessions = true;
                        user(&app).map(|u| message("Sessions", sessions(&app, &u)))
                    }
                    "SessionsStop" => {
                        want_sessions = false;
                        None
                    }
                    "ScheduledTasksInfoStart" if user(&app).is_some_and(|u| u.admin) => {
                        want_tasks = true;
                        Some(message("ScheduledTasksInfo", json!([app.task()])))
                    }
                    "ScheduledTasksInfoStop" => {
                        want_tasks = false;
                        None
                    }
                    _ => None,
                }
            }
            n = news.recv() => match n {
                Err(RecvError::Closed) => return,
                Err(RecvError::Lagged(_)) => None,
                Ok((kind, data)) => match kind {
                    "Sessions" => {
                        if app.store.session(&me.session.token).is_none() {
                            return;
                        }
                        user(&app)
                            .filter(|u| want_sessions && u.admin)
                            .map(|u| message(kind, sessions(&app, &u)))
                    }
                    "ScheduledTasksInfo" => want_tasks.then(|| message(kind, data)),
                    "LibraryChanged" => user(&app)
                        .and_then(|u| library_changed(&u, data))
                        .map(|d| message(kind, d)),
                    "UserDataChanged" => {
                        (data["UserId"] == me.user.id.as_str()).then(|| message(kind, data))
                    }
                    _ => Some(message(kind, data)),
                },
            }
        };
        if let Some(m) = out {
            if s.send(m).await.is_err() {
                return;
            }
        }
    }
}
