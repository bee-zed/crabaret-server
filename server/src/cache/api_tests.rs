//! The cache in a whole server: what the scan and the settings do to it, and the addresses for
//! administrators
use super::transcode::{form, piece, Quality, Track};
use super::*;
use crate::testapi::Server;
use serde_json::{json, Value};
use std::fs;

/// One film in 480p
fn film(item: &str) -> Form {
    form(
        item,
        &Quality {
            maker: "chip".into(),
            width: 854,
            height: 480,
            bit_rate: 2_000_000,
            codec: "h264".into(),
            piece_length: 3.0,
            sound: Some(1),
            settings: 1,
        },
    )
}

/// Puts `pieces` pieces of 100 bytes of a film into the cache, as a viewer and a maker would
fn fill(server: &Server, item: &str, pieces: usize) -> Form {
    let form = film(item);
    let source = server.dir.join("source");
    fs::write(&source, "the film").unwrap();
    let viewer = server.app.cache.open(&form, &source).unwrap();
    for n in 0..pieces {
        viewer.writer().put(piece(Track::Picture, n), vec![0; 100]);
    }
    drop(viewer);
    server.app.cache.settle();
    form
}

/// The id of the film with this name
async fn item(server: &Server, name: &str) -> String {
    let items = server
        .get("/Items?includeItemTypes=Movie&recursive=true")
        .await;
    let all = items["Items"].as_array().unwrap();
    let one = all.iter().find(|i| i["Name"] == name).unwrap();
    one["Id"].as_str().unwrap().into()
}

fn there(server: &Server, form: &Form) -> bool {
    folder(&server.app.dir)
        .join(form.kind)
        .join(form.id())
        .exists()
}

#[tokio::test]
async fn the_scan_forgets_films_that_changed_or_are_gone() {
    let films = [
        "films/Stays (2001).mp4",
        "films/Changes (2002).mp4",
        "films/Goes (2003).mp4",
    ];
    let server = Server::new(&films, &[("Films", "movies", "films")]).await;
    let stays = fill(&server, &item(&server, "Stays").await, 2);
    let changes = fill(&server, &item(&server, "Changes").await, 2);
    let goes = fill(&server, &item(&server, "Goes").await, 2);
    // As if it was deleted while the server was not running
    let unknown = fill(&server, &"0".repeat(32), 2);

    fs::write(server.dir.join("films/Changes (2002).mp4"), "longer").unwrap();
    fs::remove_file(server.dir.join("films/Goes (2003).mp4")).unwrap();
    server.scan();
    server.app.cache.settle();
    assert!(there(&server, &stays));
    assert!(!there(&server, &changes));
    assert!(!there(&server, &goes));
    assert!(!there(&server, &unknown));
}

#[tokio::test]
async fn a_folder_that_cannot_be_read_forgets_nothing() {
    let server = Server::new(&["films/One (2001).mp4"], &[("Films", "movies", "films")]).await;
    let one = fill(&server, &item(&server, "One").await, 2);
    // As when a memory card is taken out
    fs::rename(server.dir.join("films"), server.dir.join("away")).unwrap();
    server.scan();
    server.app.cache.settle();
    assert!(there(&server, &one));
}

/// The group of this id in an answer
fn group<'a>(report: &'a Value, id: &str) -> Option<&'a Value> {
    report["Groups"].as_array()?.iter().find(|g| g["Id"] == id)
}

#[tokio::test]
async fn an_administrator_sees_what_the_cache_holds() {
    let server = Server::new(&[], &[]).await;
    let owner = "1".repeat(32);
    let form = fill(&server, &owner, 3);
    let r = server.get("/Crabaret/Cache").await;
    assert_eq!(r["Limits"]["TotalBytes"], 5u64 << 30);
    assert_eq!(r["Limits"]["Days"], 30);
    assert_eq!(r["Limits"]["SpareBytes"], 2u64 << 30);
    assert_eq!(r["Bytes"], 300);
    assert!(r["FreeBytes"].as_u64().unwrap() > 0);
    assert_eq!(
        r["Kinds"],
        json!([{ "Kind": "transcode", "Bytes": 300, "LimitBytes": 5u64 << 30 }])
    );
    let g = group(&r, &form.id()).unwrap();
    assert_eq!(g["Kind"], "transcode");
    assert_eq!(g["Owner"], owner);
    assert_eq!(g["Key"], form.key);
    assert_eq!((&g["Bytes"], &g["Pieces"]), (&json!(300), &json!(3)));
    assert_eq!((&g["Pinned"], &g["Open"]), (&json!(false), &json!(false)));
    assert!(g["LastUsed"].as_i64().unwrap() > 1_700_000_000);

    let source = server.dir.join("source");
    let _watching = server.app.cache.open(&form, &source).unwrap();
    let r = server.get("/Crabaret/Cache").await;
    assert_eq!(group(&r, &form.id()).unwrap()["Open"], true);
}

#[tokio::test]
async fn the_report_names_the_films_and_their_quality() {
    let files = [
        "films/One (2001).mp4",
        "series/Show/Season 01/Show S01E02 Two.mp4",
    ];
    let libraries = [
        ("Films", "movies", "films"),
        ("Series", "tvshows", "series"),
    ];
    let server = Server::new(&files, &libraries).await;
    let film = fill(&server, &item(&server, "One").await, 1);
    let episodes = server
        .get("/Items?includeItemTypes=Episode&recursive=true")
        .await;
    let episode = &episodes["Items"][0];
    let text = |k: &str| episode[k].as_str().unwrap();
    let episode_form = fill(&server, text("Id"), 1);
    let gone = fill(&server, &"1".repeat(32), 1);

    let r = server.get("/Crabaret/Cache").await;
    assert_eq!(r["FilledBy"], "phone");
    let of = |form: &Form| group(&r, &form.id()).unwrap().clone();
    let one = of(&film);
    assert_eq!(one["Name"], "One");
    assert_eq!(
        [&one["Width"], &one["Height"], &one["BitRate"]],
        [854, 480, 2_000_000]
    );
    assert_eq!(one["HasSound"], true);
    let name = format!("{} - {}", text("SeriesName"), text("Name"));
    assert_eq!(of(&episode_form)["Name"], name);
    assert_eq!(of(&gone)["Name"], Value::Null);

    let server = Server::alone(&[], &[]).await;
    assert_eq!(server.get("/Crabaret/Cache").await["FilledBy"], Value::Null);
}

#[tokio::test]
async fn an_administrator_empties_the_cache_or_a_part_of_it() {
    let server = Server::new(&[], &[]).await;
    let (a, b) = ("a".repeat(32), "b".repeat(32));
    let one = fill(&server, &a, 1);
    let two = fill(&server, &b, 1);
    let delete = |q: String| {
        let server = &server;
        async move {
            server
                .send("DELETE", &format!("/Crabaret/Cache{q}"), Value::Null)
                .await
        }
    };
    // What is not understood empties nothing
    for q in [
        "?gruop=x",
        "?group=",
        "?group",
        "?group=not-an-id",
        "?kind=films",
        "?owner=",
        &format!("?group={}", "c".repeat(32)),
        &format!("?owner={a}&all=true"),
    ] {
        let (status, v) = delete(q.to_string()).await;
        assert_eq!(status, 400, "{q}: {v}");
        assert!(v["error"].is_string(), "{q}: {v}");
    }
    assert!(there(&server, &one) && there(&server, &two));

    let (status, r) = delete(format!("?owner={a}")).await;
    assert_eq!((status, &r["Bytes"]), (200, &json!(100)), "{r}");
    assert!(!there(&server, &one) && there(&server, &two));

    let one = fill(&server, &a, 1);
    let (status, _) = delete(format!("?group={}", two.id())).await;
    assert_eq!(status, 200);
    assert!(there(&server, &one) && !there(&server, &two));

    // Also a watched one, whose viewer then gets nothing until it is made again
    let watching = server
        .app
        .cache
        .open(&one, &server.dir.join("source"))
        .unwrap();
    let (status, r) = delete("?kind=transcode".into()).await;
    assert_eq!((status, &r["Bytes"]), (200, &json!(0)), "{r}");
    assert!(watching.get(&piece(Track::Picture, 0)).is_none());
    watching
        .writer()
        .put(piece(Track::Picture, 0), vec![0; 100]);
    server.app.cache.settle();
    assert!(there(&server, &one));

    let (status, r) = delete(String::new()).await;
    assert_eq!((status, &r["Bytes"]), (200, &json!(0)), "{r}");
    assert!(!there(&server, &one));
}

#[tokio::test]
async fn an_administrator_pins_and_unpins_a_group() {
    // A real film: changing a setting scans again, which forgets what belongs to no film. The
    // test server's libraries are written down, or that scan would find none.
    let server = Server::new(&["films/One (2001).mp4"], &[("Films", "movies", "films")]).await;
    let written = server.app.config().clone().save(&server.app.conf_path);
    written.unwrap();
    let form = fill(&server, &item(&server, "One").await, 1);
    let address = format!("/Crabaret/Cache/Pin/{}", form.id());
    let pinned = || async {
        let r = server.get("/Crabaret/Cache").await;
        group(&r, &form.id()).map(|g| g["Pinned"] == true)
    };
    assert_eq!(server.post(&address, Value::Null).await.0, 204);
    assert_eq!(pinned().await, Some(true));
    // A pinned group stays when the limit leaves no room for it
    let off = json!({ "cacheGb": 0 });
    assert_eq!(server.post("/Crabaret/Settings", off).await.0, 200);
    server.app.cache.settle();
    assert_eq!(pinned().await, Some(true));
    let unpin = server.send("DELETE", &address, Value::Null).await;
    assert_eq!(unpin.0, 204);
    assert_eq!(pinned().await, None, "unpinned, it goes at once");

    let unknown = format!("/Crabaret/Cache/Pin/{}", "0".repeat(32));
    let (status, v) = server.post(&unknown, Value::Null).await;
    assert_eq!(status, 400, "{v}");
    assert_eq!(v["error"], "There is no such group in the cache.");
}

#[tokio::test]
async fn the_cache_is_for_administrators() {
    let mut server = Server::new(&[], &[]).await;
    let form = fill(&server, &"1".repeat(32), 1);
    let pin = format!("/Crabaret/Cache/Pin/{}", form.id());
    let all = [
        ("GET", "/Crabaret/Cache"),
        ("DELETE", "/Crabaret/Cache"),
        ("POST", pin.as_str()),
        ("DELETE", pin.as_str()),
    ];
    server.become_ordinary().await;
    for (method, address) in all {
        let status = server.send(method, address, Value::Null).await.0;
        assert_eq!(status, 403, "{method} {address}");
    }
    server.sign_out();
    for (method, address) in all {
        let status = server.send(method, address, Value::Null).await.0;
        assert_eq!(status, 401, "{method} {address}");
    }
    assert!(there(&server, &form));
}

#[tokio::test]
async fn the_limits_are_set_through_the_settings() {
    let server = Server::new(&[], &[]).await;
    let values = || async { server.get("/Crabaret/Settings").await["values"].clone() };
    let v = values().await;
    assert_eq!(
        [
            &v["cacheGb"],
            &v["cacheTranscodeGb"],
            &v["cacheDays"],
            &v["cacheSpareGb"]
        ],
        [&json!(5), &Value::Null, &json!(30), &json!(2)]
    );
    let new = json!({ "cacheGb": 3, "cacheTranscodeGb": 5, "cacheDays": 7, "cacheSpareGb": 0 });
    assert_eq!(server.post("/Crabaret/Settings", new).await.0, 200);
    let r = server.get("/Crabaret/Cache").await;
    assert_eq!(r["Limits"]["TotalBytes"], 3u64 << 30);
    assert_eq!(r["Limits"]["Days"], 7);
    assert_eq!(r["Limits"]["SpareBytes"], 0);
    assert_eq!(
        r["Kinds"][0]["LimitBytes"],
        3u64 << 30,
        "never more than the whole"
    );
    assert_eq!(values().await["cacheTranscodeGb"], 5);
    let none = json!({ "cacheTranscodeGb": null });
    assert_eq!(server.post("/Crabaret/Settings", none).await.0, 200);
    assert_eq!(values().await["cacheTranscodeGb"], Value::Null);
    for bad in [
        json!({ "cacheGb": -1 }),
        json!({ "cacheGb": 2001 }),
        json!({ "cacheGb": null }),
        json!({ "cacheTranscodeGb": "1" }),
        json!({ "cacheDays": 0 }),
        json!({ "cacheSpareGb": 1.5 }),
    ] {
        assert_eq!(
            server.post("/Crabaret/Settings", bad.clone()).await.0,
            400,
            "{bad}"
        );
    }
}
