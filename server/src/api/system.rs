//! About the server itself: what it is, where its files are, its log, scans, devices, languages.
use super::signed::Signed;
use super::{no, Out, NOBODY};
use crate::http::{done, ok, reply};
use crate::util::{dashed, iso, parse_date};
use crate::{dto, platform, query};
use axum::http::{header, StatusCode};
use serde_json::json;

// Handlers: each answers one line of the route table in api.rs

/// Whether the app is on the same device or home network
pub(super) fn endpoint(r: &Signed) -> Out {
    let ip = r.c.addr.ip().to_canonical();
    Ok(ok(
        json!({ "IsLocal": ip.is_loopback(), "IsInNetwork": at_home(ip) }),
    ))
}

pub(super) fn info(r: &Signed) -> Out {
    let c = r.c;
    let app = c.app;
    let host = c.parts.headers.get(header::HOST);
    let mut v = dto::public_info(app, host.and_then(|h| h.to_str().ok()).unwrap_or(""));
    // Where things are is for administrators only
    let (dir, web) = if r.me.user.admin {
        (app.dir.display().to_string(), app.web.clone())
    } else {
        Default::default()
    };
    let extra = json!({
        "OperatingSystemDisplayName": "",
        "HasPendingRestart": false,
        "IsShuttingDown": false,
        "SupportsLibraryMonitor": false,
        "WebSocketPortNumber": app.config().port,
        "CompletedInstallations": [],
        "CanSelfRestart": app.restarts,
        "CanLaunchWebBrowser": false,
        "ProgramDataPath": dir,
        "WebPath": web,
        "ItemsByNamePath": dir,
        "CachePath": dir,
        "LogPath": dir,
        "InternalMetadataPath": dir,
        "TranscodingTempPath": dir,
        "HasUpdateAvailable": false,
        "EncoderLocation": "NotFound",
        "SystemArchitecture": match std::env::consts::ARCH {
            "aarch64" => "Arm64",
            "arm" => "Arm",
            _ => "X64",
        },
        "CastReceiverApplications": [],
    });
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    Ok(ok(v))
}

pub(super) fn storage(r: &Signed) -> Out {
    r.admin()?;
    let app = r.c.app;
    let f = |p: &std::path::Path| {
        let (free, used) = platform::space(p).unwrap_or_default();
        json!({
            "Path": p.to_string_lossy(),
            "FreeSpace": free,
            "UsedSpace": used,
            "StorageType": "Fixed",
            "DeviceId": "/",
        })
    };
    let d = f(&app.dir);
    let libs: Vec<_> =
        r.l.views()
            .map(|v| {
                let folders: Vec<_> = v.folders.iter().map(|p| f(p)).collect();
                json!({ "Id": dashed(&v.id), "Name": v.name, "Folders": folders })
            })
            .collect();
    Ok(ok(json!({
        "ProgramDataFolder": d,
        "WebFolder": app.web.as_deref().map(f),
        "ImageCacheFolder": d,
        "CacheFolder": d,
        "LogFolder": d,
        "InternalMetadataFolder": d,
        "TranscodingTempFolder": d,
        "Libraries": libs,
    })))
}

pub(super) fn activity_log(r: &Signed) -> Out {
    r.admin()?;
    let q = &r.c.q;
    let min = q.get("mindate").and_then(parse_date).unwrap_or(0);
    let v: Vec<_> =
        r.c.app
            .store
            .activity()
            .into_iter()
            .filter(|a| a.at >= min && q.flag("hasuserid").is_none_or(|h| h == (a.user != NOBODY)))
            .collect();
    let (v, n, st) = query::page(v, r.start, r.limit);
    let entries = v
        .iter()
        .map(|a| {
            let mut j = json!({
                "Id": a.id,
                "Name": a.name,
                "Type": a.kind,
                "Date": iso(a.at),
                "UserId": a.user,
                "Severity": a.severity,
            });
            if !a.detail.is_empty() {
                j["ShortOverview"] = a.detail.clone().into()
            }
            j
        })
        .collect();
    Ok(ok(dto::page(entries, n, st)))
}

pub(super) fn configuration(r: &Signed) -> Out {
    Ok(ok(json!({
        "ServerName": r.c.app.config().server_name,
        "IsStartupWizardCompleted": true,
        "PreferredMetadataLanguage": "en",
        "MetadataCountryCode": "US",
        "UICulture": "en-US",
        "EnableMetrics": false,
        "QuickConnectAvailable": false,
        "MinResumePct": 5,
        "MaxResumePct": 90,
        "MinResumeDurationSeconds": 300,
    })))
}

/// The libraries with their folders, as the settings of the web app show them
pub(super) fn virtual_folders(r: &Signed) -> Out {
    r.admin()?;
    let busy = r.c.app.scanning.load(std::sync::atomic::Ordering::Relaxed);
    let all: Vec<_> =
        r.l.views()
            .map(|v| {
                let paths: Vec<_> = v.folders.iter().map(|p| json!({ "Path": p })).collect();
                let mut j = json!({
                    "Name": v.name,
                    "Locations": v.folders,
                    "CollectionType": v.collection,
                    "ItemId": v.id,
                    "RefreshStatus": if busy { "Active" } else { "Idle" },
                    "LibraryOptions": {
                        "Enabled": true,
                        "EnableRealtimeMonitor": false,
                        "PathInfos": paths,
                        "TypeOptions": [],
                        "SaveLocalMetadata": false,
                    },
                });
                if v.primary.is_some() {
                    j["PrimaryImageItemId"] = v.id.clone().into()
                }
                j
            })
            .collect();
    Ok(ok(all.into()))
}

pub(super) fn media_folders(r: &Signed) -> Out {
    let v: Vec<_> = r.l.views().collect();
    Ok(r.list(v))
}

/// Looks at the folders again
pub(super) fn scan(r: &Signed) -> Out {
    r.admin()?;
    r.c.app.scan_all();
    Ok(done())
}

/// The list of background tasks, which is the scan and nothing else
pub(super) fn tasks(r: &Signed) -> Out {
    r.admin()?;
    Ok(ok(json!([r.c.app.task()])))
}

pub(super) fn task(r: &Signed) -> Out {
    r.admin()?;
    Ok(ok(r.c.app.task()))
}

/// The devices that are signed in
pub(super) fn devices(r: &Signed) -> Out {
    r.admin()?;
    let store = &r.c.app.store;
    let v: Vec<_> = store
        .sessions()
        .iter()
        .map(|x| {
            json!({
                "Name": x.device,
                "AccessToken": "",
                "Id": x.device_id,
                "LastUserName": store.user(&x.user).map(|u| u.name),
                "AppName": x.client,
                "AppVersion": x.version,
                "LastUserId": x.user,
                "DateLastActivity": iso(x.seen),
            })
        })
        .collect();
    let n = v.len();
    Ok(ok(dto::page(v, n, 0)))
}

/// Signs a device out
pub(super) fn remove_device(r: &Signed) -> Out {
    r.admin()?;
    let store = &r.c.app.store;
    let id = r.c.q.get("id").unwrap_or("");
    for x in store.sessions().iter().filter(|x| x.device_id == id) {
        store.sign_out(&x.token)
    }
    Ok(done())
}

pub(super) fn restart(r: &Signed) -> Out {
    r.admin()?;
    let app = r.c.app;
    if !app.restarts {
        return no(reply(
            StatusCode::BAD_REQUEST,
            "text/plain",
            "This server cannot start itself again.",
        ));
    }
    app.start_again();
    Ok(done())
}

pub(super) fn cultures() -> Out {
    let all: Vec<_> = dto::LANGUAGES
        .iter()
        .map(|(three, two, name)| {
            json!({
                "Name": name,
                "DisplayName": name,
                "TwoLetterISOLanguageName": two,
                "ThreeLetterISOLanguageName": three,
                "ThreeLetterISOLanguageNames": [three],
            })
        })
        .collect();
    Ok(ok(all.into()))
}

fn at_home(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local(),
        std::net::IpAddr::V6(v) => {
            v.is_loopback()
                || (v.segments()[0] & 0xfe00) == 0xfc00
                || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}
