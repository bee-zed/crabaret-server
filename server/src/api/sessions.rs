//! What apps say about what they play, and the list of who is signed in.
use super::signed::Signed;
use super::userdata::changed;
use super::{Caller, Ctx, Out};
use crate::access::Seen;
use crate::http::{done, ok};
use crate::util::{norm_id, now, TICKS};
use crate::{dto, playback};
use serde_json::{json, Value};

// Handlers: each answers one line of the route table in api.rs

/// An app says that it plays a film. `step`: "start", "progress" or "stop".
pub(super) fn playing(r: &Signed, step: &str) -> Out {
    report(r.c, r.me, &r.l, step);
    Ok(done())
}

/// An app that plays says that it is still there, without saying where in the film
pub(super) fn ping(r: &Signed) -> Out {
    let mut live = r.c.app.live.write().unwrap();
    if let Some(e) = live.get_mut(&r.c.token).filter(|e| e.playing.is_some()) {
        e.reported = now()
    }
    Ok(done())
}

/// What an app says it can do, so that others may see it
pub(super) fn capabilities(r: &Signed) -> Out {
    let c = r.c;
    let mut x = json!({
        "PlayableMediaTypes": [],
        "SupportedCommands": [],
        "SupportsMediaControl": false,
        "SupportsPersistentIdentifier": true,
    });
    if let Some(o) = c.body.as_object() {
        x.as_object_mut().unwrap().extend(
            o.iter()
                .filter(|(k, _)| *k != "DeviceProfile")
                .filter(|(_, v)| v.to_string().len() < 8 << 10)
                .take(20)
                .map(|(k, v)| (k.clone(), v.clone())),
        )
    }
    let mut live = c.app.live.write().unwrap();
    let e = live.entry(c.token.clone()).or_default();
    e.capabilities = Some(x);
    e.address = c.addr.ip().to_canonical().to_string();
    Ok(done())
}

pub(super) fn logout(r: &Signed) -> Out {
    let c = r.c;
    let (app, store) = (c.app, &c.app.store);
    report(c, r.me, &r.l, "stop");
    store.sign_out(&c.token);
    app.live.write().unwrap().remove(&c.token);
    app.tell("Sessions", Value::Null);
    Ok(done())
}

/// Who is signed in. Administrators see everybody, others themselves.
pub(super) fn list(r: &Signed) -> Out {
    let (me, q) = (r.me, &r.c.q);
    let since = q
        .num("activewithinseconds")
        .map_err(Some)?
        .map_or(0, |n| now() - n as i64 * TICKS);
    let mut v: Vec<_> =
        r.c.app
            .store
            .sessions()
            .into_iter()
            .filter(|x| {
                (me.user.admin || x.user == me.user.id)
                    && x.seen >= since
                    && q.get("deviceid").is_none_or(|d| x.device_id == d)
            })
            .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.seen));
    let all: Vec<_> = v.iter().map(|x| dto::session(r.c.app, &r.l, x)).collect();
    Ok(ok(all.into()))
}

/// Of what an app says about the film it plays, only what somebody else may see. Whole waiting
/// lists stay out of memory.
pub(super) fn slim(mut body: Value) -> Value {
    if let Some(o) = body.as_object_mut() {
        o.retain(|k, v| {
            k != "NowPlayingQueue"
                && !v.is_object()
                && !v.is_array()
                && v.as_str().is_none_or(|s| s.len() < 200)
        });
        while o.len() > 60 {
            let k = o.keys().next().unwrap().clone();
            o.remove(&k);
        }
    }
    body
}

pub(super) fn report(c: &Ctx, me: &Caller, l: &Seen, step: &str) {
    let app = c.app;
    let now = now();
    let mut live = app.live.write().unwrap();
    let e = live.entry(c.token.clone()).or_default();
    let body = if c.body.is_object() {
        c.body.clone()
    } else {
        e.playing.clone().unwrap_or_default()
    };
    let Some(i) = body["ItemId"]
        .as_str()
        .and_then(norm_id)
        .and_then(|i| l.get(&i))
    else {
        e.playing = None;
        return;
    };
    let mut d = app.store.data(&me.user.id, &i.id);
    let mut disk = step != "progress";
    if step == "start" {
        d.count += 1;
        d.last_played = now
    }
    if let Some(p) = body["PositionTicks"]
        .as_i64()
        .filter(|_| step != "start" && body["Failed"] != true)
    {
        let (at, seen) = playback::progress(p, i.ticks());
        d.position = at;
        if seen {
            d.played = true
        }
        d.last_played = now;
    }
    // Position reports come every few seconds. Once a minute, and on pause, is enough for the disk.
    if step == "progress" && (now - e.saved > 60 * TICKS || body["IsPaused"] == true) {
        disk = true
    }
    if disk {
        e.saved = now
    }
    let shown = e
        .playing
        .as_ref()
        .is_some_and(|p| p["ItemId"] == body["ItemId"] && p["IsPaused"] == body["IsPaused"]);
    let was = e
        .playing
        .as_ref()
        .filter(|p| step != "start" && p["ItemId"] == body["ItemId"]);
    let chosen = crate::tracks::learn(&me.user, i, &mut d, &body, was);
    e.reported = now;
    e.address = c.addr.ip().to_canonical().to_string();
    e.playing = (step != "stop").then(|| slim(body));
    drop(live);
    app.store.set_data(&me.user.id, &i.id, d, disk || chosen);
    if step == "stop" {
        crate::live::stopped(app, &c.token, &i.id)
    }
    let title = i
        .series
        .as_deref()
        .and_then(|s| l.get(s))
        .map_or(i.name.clone(), |s| format!("{} - {}", s.name, i.name));
    if step == "start" {
        app.store.note(
            "VideoPlayback",
            &format!(
                "{} is playing {title} on {}",
                me.user.name, me.session.device
            ),
            "",
            &me.user.id,
            "Information",
        )
    }
    if step == "stop" {
        app.store.note(
            "VideoPlaybackStopped",
            &format!(
                "{} has finished playing {title} on {}",
                me.user.name, me.session.device
            ),
            "",
            &me.user.id,
            "Information",
        );
        let _ = changed(app, l, &me.user.id, i);
    }
    if !shown || step != "progress" {
        app.tell("Sessions", Value::Null)
    }
}
