//! The Jellyfin API, as far as this server implements it. Every address is handled here, so what is
//! missing is logged by name.
mod accounts;
mod admin;
mod files;
mod home;
mod items;
mod module;
mod playback_info;
mod portraits;
mod public;
mod request;
mod sessions;
mod signed;
mod system;
mod tickets;
mod userdata;
mod web;
mod work;

use crate::{access::Seen, brand, http::*, joining::What, store::*, util::*, App};
use accounts::{join, sign_in};
use admin::{apply, identify};
use axum::{
    http::{header, request::Parts, StatusCode},
    response::Response,
};
use playback_info::playback_info;
pub use request::handle;
use serde_json::{json, Value};
use signed::{none, Signed};
use std::{net::SocketAddr, sync::Arc};

pub const SCAN_TASK: &str = "7738148ffcd07979c7ceb148e06b3aed";
pub const NOBODY: &str = "00000000000000000000000000000000";
/// The signed-in user behind a request
pub struct Caller {
    pub user: User,
    pub session: Session,
}
/// `l`: the library as the person behind the request sees it, and `who` that is (nothing without a
/// sign-in). No route looks anywhere else.
struct Ctx<'a> {
    app: &'a Arc<App>,
    l: Seen,
    who: String,
    parts: &'a Parts,
    q: Query,
    body: Value,
    /// the body of a picture upload, as it came; `body` is then empty
    sent: bytes::Bytes,
    addr: SocketAddr,
    me: Option<Caller>,
    token: String,
    /** the sign-in that a film being sent hangs on: the one behind the ticket, or their own */
    by: String,
}

/// What anyone may ask for without signing in
async fn open(
    c: &Ctx<'_>,
    m: &str,
    s: &[&str],
    auth: &std::collections::HashMap<String, String>,
) -> Option<Response> {
    Some(match (m, s) {
        ("GET", ["system", "info", "public"]) => public::info(c),
        ("GET" | "POST", ["system", "ping"]) => ok(brand::PROTOCOL_PRODUCT.into()),
        ("GET", ["health"]) => reply(StatusCode::OK, "text/plain", "Healthy"),
        ("GET", ["quickconnect", "enabled"]) => ok(false.into()),
        // Names stay private: the sign-in page asks for one
        ("GET", ["users", "public"]) => ok(json!([])),
        ("GET", ["branding", "configuration"]) => ok(json!({ "SplashscreenEnabled": false })),
        ("GET", ["branding", "css" | "css.css"]) => reply(StatusCode::OK, "text/css", ""),
        ("GET", ["getutctime"]) => public::time(),
        // Pictures cannot bring a sign-in; the address is sealed instead
        ("GET", ["crabaret", "found", _]) => public::found_picture(c).await?,
        ("GET", ["crabaret", "welcome"]) => public::welcome(c),
        // An app looks here first, to know whether it and this server fit together
        ("GET", ["crabaret", "version"]) => ok(brand::version()),
        ("GET", ["crabaret", "start", key]) => public::start(c, key),
        ("POST", ["crabaret", "setup"]) => join(c, What::SetUp).await,
        ("POST", ["crabaret", "signup"]) => join(c, What::SignUp).await,
        ("POST", ["users", "authenticatebyname"]) => sign_in(c, auth).await,
        ("GET", ["items", id, "images", kind]) | ("GET", ["items", id, "images", kind, _]) => {
            files::picture(c, id, kind).await
        }
        // A user's picture. The older address, /Users/{id}/Images/{type}, arrives here as well.
        ("GET", ["userimage"]) | ("GET", ["userimage", _]) | ("GET", ["userimage", _, _]) => {
            portraits::picture(c).await
        }
        _ => return None,
    })
}

/// What a handler of a signed-in request hands back:
/// - `Ok(answer)`: the answer;
/// - `Err(Some(answer))`: it stopped early, and this is the answer to send, mostly an error;
/// - `Err(None)`: there is no such address.
type Out = Result<Response, Option<Response>>;
/// Stops a handler with this answer: `return no(missing());`
fn no<T>(r: Response) -> Result<T, Option<Response>> {
    Err(Some(r))
}

async fn signed_in(c: &Ctx<'_>, m: &str, s: &[&str], raw: &[String]) -> Out {
    // Checks what every signed-in request needs, and gathers what the handlers use
    let r = Signed::new(c)?;
    Ok(match (m, s) {
        // people
        ("GET", ["users"]) => accounts::list(&r)?,
        ("GET", ["users", "me"]) => accounts::myself(&r)?,
        ("GET", ["users", id]) => accounts::get(&r, id)?,
        ("POST", ["users", "new"]) => accounts::create(&r).await?,
        // Changes only what is sent. The username is somebody's identity, so only administrators
        // change it.
        ("POST", ["users"]) | ("POST", ["users", _]) if s.len() == 1 || norm_id(s[1]).is_some() => {
            accounts::edit(&r, s.get(1).copied())?
        }
        ("DELETE", ["users", id]) => accounts::delete(&r, id)?,
        ("POST", ["users", "password"]) => accounts::password(&r, None).await?,
        ("POST", ["users", id, "password"]) => accounts::password(&r, Some(id)).await?,
        // The web app names the person in the address
        ("POST", ["users", "configuration"]) => accounts::configuration(&r, None)?,
        ("POST", ["users", id, "configuration"]) => accounts::configuration(&r, Some(id))?,
        ("POST", ["users", id, "policy"]) => accounts::policy(&r, id)?,
        ("POST", ["userimage"]) | ("POST", ["userimage", _]) | ("POST", ["userimage", _, _]) => {
            portraits::upload(&r).await?
        }
        ("DELETE", ["userimage"])
        | ("DELETE", ["userimage", _])
        | ("DELETE", ["userimage", _, _]) => portraits::remove(&r)?,
        // people who wait for an administrator
        ("GET", ["crabaret", "waiting"]) => accounts::waiting(&r)?,
        ("POST" | "DELETE", ["crabaret", "waiting", id]) => {
            accounts::answer_waiting(&r, m == "POST", id)?
        }
        // rows for the home screen
        ("GET", ["crabaret", "home", "rows"]) => home::rows(&r)?,
        ("GET", ["userviews"]) => items::views(&r)?,
        ("GET", ["userviews", "groupingoptions"]) => items::grouping_options(&r)?,
        ("GET", ["displaypreferences", _]) | ("POST", ["displaypreferences", _]) => {
            items::display_preferences(&r, m, &raw[1])?
        }

        // browsing
        ("GET", ["items"]) => items::items(&r)?,
        ("GET", ["items", "counts"]) => items::counts(&r)?,
        ("GET", ["items", "latest"]) => items::latest(&r)?,
        ("GET", ["useritems", "resume"]) => items::resume(&r)?,
        ("GET", ["shows", "nextup"]) => items::next_up(&r)?,
        ("GET", ["shows", "upcoming"]) => none(),
        ("GET", ["shows", id, "seasons"]) => items::seasons(&r, id)?,
        ("GET", ["shows", id, "episodes"]) => items::episodes(&r, id)?,
        ("GET", ["items", "root"]) => items::root(&r)?,
        ("GET", ["items", "suggestions"]) => items::suggestions(&r)?,
        ("GET", ["items", "filters" | "filters2"]) => items::filters(&r, s[1] == "filters")?,
        ("GET", [k @ ("genres" | "studios" | "persons")]) => items::names(&r, k, None)?,
        ("GET", [k @ ("genres" | "studios" | "persons"), _]) => items::names(&r, k, Some(&raw[1]))?,
        ("GET", ["search", "hints"]) => items::search_hints(&r)?,
        ("GET", ["items", id]) => items::item(&r, id)?,
        ("DELETE", ["items", _]) => forbidden(),
        ("GET", ["items", id, "ancestors"]) => items::ancestors(&r, id)?,
        ("GET", ["items" | "movies" | "shows", id, "similar"]) => items::similar(&r, id)?,
        ("GET", ["items", id, "images"]) => items::image_list(&r, id)?,
        ("GET", ["items", _, "intros" | "instantmix"])
        | ("GET", ["videos", _, "additionalparts"])
        | ("GET", ["mediasegments", _]) => none(),
        ("GET", ["items", _, "specialfeatures" | "localtrailers" | "criticreviews"]) => {
            ok(json!([]))
        }
        ("GET", ["items", id, "thememedia"]) => items::theme_media(id)?,
        ("GET", ["items", id, "themesongs" | "themevideos"]) => items::themes(id)?,
        // kinds of media this server does not have yet
        ("GET", ["livetv", "info"]) => items::live_tv()?,
        ("GET", ["livetv", ..])
        | ("GET", ["channels", ..])
        | ("GET", ["artists", ..])
        | ("GET", ["musicgenres"])
        | ("GET", ["trailers"])
        | ("GET", ["years"])
        | ("GET", ["auth", "keys"]) => none(),
        ("GET", ["syncplay", "list"])
        | ("GET", ["plugins"])
        | ("GET", ["packages"])
        | ("GET", ["repositories"])
        | ("GET", ["movies", "recommendations"])
        | ("GET", ["system", "logs"])
        | ("GET", ["web", "configurationpages"])
        | ("GET", ["auth", "providers"])
        | ("GET", ["auth", "passwordresetproviders"]) => ok(json!([])),

        // watched, favourites, progress
        ("POST" | "DELETE", ["userplayeditems", id]) => userdata::played(&r, id, m == "POST")?,
        ("POST" | "DELETE", ["userfavoriteitems", id]) => userdata::favorite(&r, id, m == "POST")?,
        ("GET", ["useritems", id, "userdata"]) => userdata::get(&r, id)?,
        ("POST", ["useritems", id, "userdata"]) => userdata::update(&r, id)?,
        ("GET" | "POST", ["items", id, "playbackinfo"]) => playback_info(c, r.find(id)?, &r.data),
        ("GET", ["playback", "bitratetest"]) => playback_info::bitrate_test(&r)?,
        ("POST", ["sessions", "playing", "ping"]) => sessions::ping(&r)?,
        ("POST", ["sessions", "viewing"]) => done(),
        ("DELETE", ["videos", "activeencodings"]) => playback_info::stop_encoding(&r)?,
        ("POST", ["sessions", "playing"]) => sessions::playing(&r, "start")?,
        ("POST", ["sessions", "playing", "progress"]) => sessions::playing(&r, "progress")?,
        ("POST", ["sessions", "playing", "stopped"]) => sessions::playing(&r, "stop")?,
        ("POST", ["sessions", "capabilities", "full"]) => sessions::capabilities(&r)?,
        ("POST", ["sessions", "capabilities"]) => done(),
        ("POST", ["sessions", "logout"]) => sessions::logout(&r)?,
        ("GET", ["sessions"]) => sessions::list(&r)?,

        // the server itself
        ("GET", ["system", "endpoint"]) => system::endpoint(&r)?,
        // For everybody who is signed in: with this the web app finds out whether its saved sign-in
        // still counts
        ("GET", ["system", "info"]) => system::info(&r)?,
        ("GET", ["system", "info", "storage"]) => system::storage(&r)?,
        ("GET", ["system", "activitylog", "entries"]) => system::activity_log(&r)?,
        ("GET", ["system", "configuration"]) => system::configuration(&r)?,
        ("GET", ["library", "virtualfolders"]) => system::virtual_folders(&r)?,
        ("GET", ["library", "mediafolders"]) => system::media_folders(&r)?,
        ("POST", ["library", "refresh"]) => system::scan(&r)?,
        // finding the right title by hand
        ("GET", ["items", id, "externalidinfos"]) => admin::id_sites(&r, id)?,
        ("GET", ["crabaret", "own", id]) => admin::own_fields(&r, id)?,
        ("POST", ["items", "remotesearch", kind]) => {
            r.admin()?;
            identify(c, kind).await
        }
        ("POST", ["items", "remotesearch", "apply", id]) => {
            r.admin()?;
            apply(c, &norm_id(id).unwrap_or_default()).await
        }
        ("POST", ["items", _, "refresh"]) => system::scan(&r)?,
        ("GET", ["scheduledtasks"]) => system::tasks(&r)?,
        ("GET", ["scheduledtasks", SCAN_TASK]) => system::task(&r)?,
        ("POST", ["scheduledtasks", "running", SCAN_TASK]) => system::scan(&r)?,
        ("GET", ["devices"]) => system::devices(&r)?,
        ("DELETE", ["devices"]) => system::remove_device(&r)?,
        ("POST", ["system", "restart"]) => system::restart(&r)?,
        // this server's own settings
        ("GET", ["crabaret", what @ ("settings" | "folders")]) => admin::settings(&r, what).await?,
        ("POST", ["crabaret", "settings"]) => admin::change_settings(&r).await?,
        ("GET", ["crabaret", "converter"]) => admin::converter(&r)?,
        ("POST", ["crabaret", "converter", "test"]) => admin::test_converter(&r)?,
        ("DELETE", ["crabaret", "converter"]) => admin::remove_converter(&r).await?,
        ("POST", ["crabaret", "converter", "install"]) => admin::install_converter(&r)?,
        ("GET", ["crabaret", "update"]) => admin::update(&r)?,
        ("POST", ["crabaret", "update"]) => admin::check_update(&r).await?,
        ("DELETE", ["crabaret", "prepared"]) => admin::delete_prepared(&r).await?,
        ("GET", ["crabaret", "cache"]) => admin::cache(&r).await?,
        ("DELETE", ["crabaret", "cache"]) => admin::empty_cache(&r).await?,
        ("POST" | "DELETE", ["crabaret", "cache", "pin", id]) => {
            admin::pin_cached(&r, id, m == "POST").await?
        }
        ("GET", ["localization", "cultures"]) => system::cultures()?,
        ("GET", ["localization", "options"]) => {
            ok(json!([{ "Name": "English", "Value": "en-US" }]))
        }
        ("GET", ["localization", "countries" | "parentalratings"]) => ok(json!([])),
        _ => return Err(None),
    })
}

/// For the program that runs this module. Works only on the same device, with the token it was
/// given.
async fn module(c: &Ctx<'_>, m: &str, s: &[&str], raw: &[String]) -> Response {
    let app = c.app;
    if s == ["health"] {
        return ok(json!({ "ok": true }));
    }
    let given = c
        .parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let fits = app.control.as_ref().is_some_and(|t| {
        t.len() == given.len()
            && t.bytes()
                .zip(given.bytes())
                .fold(0, |a, (x, y)| a | (x ^ y))
                == 0
    });
    if !c.addr.ip().to_canonical().is_loopback() || !fits {
        return missing();
    }
    match (m, s) {
        ("GET", ["status"]) => module::status(c),
        ("POST", ["scan"]) => module::scan(c),
        ("POST", ["reload"]) => module::reload(c),
        ("POST", ["settings"]) => module::settings(c).await,
        ("POST", ["update"]) => module::check_update(c).await,
        ("GET", ["waiting"]) => module::waiting(c),
        ("POST" | "DELETE", ["waiting", _]) => module::answer_waiting(c, m == "POST", &raw[1]),
        ("POST", ["users", _, "folders"]) => module::folders(c, &raw[1]),
        ("GET", ["convert"]) => module::look(c, false).await,
        ("GET", ["convert", "next"]) => module::look(c, true).await,
        ("GET", ["live"]) => ok(crate::live::work(app)),
        ("POST", ["live", n]) => module::live_report(c, n),
        ("POST", ["convert", "now"]) => module::converting(c),
        // The phone app shows the web app's settings to whoever holds the phone, as the first
        // administrator
        ("POST", ["sign-in"]) => module::sign_in(c),
        ("POST", ["convert", _]) => module::conversion_result(c, &raw[1]).await,
        ("DELETE", ["convert"]) => module::clear_conversions(c).await,
        ("GET", ["metrics"]) => module::metrics(c),
        ("GET", ["activity"]) => module::activity(c),
        ("GET", ["users"]) => module::users(c),
        ("POST", ["users"]) => module::add_user(c).await,
        ("DELETE", ["users", _]) => module::delete_user(c, &raw[1]),
        ("POST", ["users", _, "password"]) => module::set_password(c, &raw[1]).await,
        ("POST", ["stop"]) => module::stop(c),
        _ => missing(),
    }
}
