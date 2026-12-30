//! What apps are answered about the kinds of library beside films and series.
use crate::library::{Image, Item, Kind, Library};
use crate::testapi::Server;
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};

/// A library of home videos without files: `trip` holds `b` and the folder `day`, which holds
/// `a`; beside `trip` lie the video `c` and the folder `none`, which holds nothing.
struct Home {
    server: Server,
    view: String,
    trip: String,
    day: String,
    none: String,
    a: String,
    b: String,
    c: String,
}
async fn home() -> Home {
    let server = Server::new(&[], &[]).await;
    let mut view = Item::new(Kind::View, Path::new("/h"), "Home".into(), "root", "");
    view.collection = "homevideos".into();
    let v = view.id.clone();
    let mut all = vec![view];
    let mut add = |kind, path: &str, name: &str, parent: &str, created| {
        let mut i = Item::new(kind, Path::new(path), name.into(), parent, &v);
        i.created = created;
        i.primary = Some(Image {
            path: "/h/p.jpg".into(),
            tag: "t".into(),
        });
        let id = i.id.clone();
        all.push(i);
        id
    };
    let trip = add(Kind::Folder, "/h/trip", "Trip", &v, 3);
    let day = add(Kind::Folder, "/h/trip/day", "Day", &trip, 2);
    let none = add(Kind::Folder, "/h/none", "None", &v, 1);
    let a = add(Kind::Video, "/h/trip/day/a.mp4", "a", &day, 2);
    let b = add(Kind::Video, "/h/trip/b.mp4", "b", &trip, 3);
    let c = add(Kind::Video, "/h/c.mp4", "c", &v, 1);
    *server.app.lib.write().unwrap() = Arc::new(Library::of(all));
    Home {
        server,
        view: v,
        trip,
        day,
        none,
        a,
        b,
        c,
    }
}
impl Home {
    /// The names in the list that `path` answers with
    async fn names(&self, path: &str) -> Vec<String> {
        let v = self.server.get(path).await;
        let all = v.get("Items").unwrap_or(&v).as_array().unwrap();
        all.iter()
            .map(|i| i["Name"].as_str().unwrap().into())
            .collect()
    }
    async fn one(&self, id: &str) -> Value {
        self.server.get(&format!("/Items/{id}")).await
    }
}

#[tokio::test]
async fn folders_and_videos_are_answered_as_what_they_are() {
    let h = home().await;
    let (folder, video) = (h.one(&h.trip).await, h.one(&h.a).await);
    assert_eq!(folder["Type"], "Folder");
    assert_eq!(
        (&folder["IsFolder"], &folder["MediaType"]),
        (&json!(true), &json!("Unknown"))
    );
    assert_eq!(video["Type"], "Video");
    assert_eq!(
        (&video["IsFolder"], &video["MediaType"]),
        (&json!(false), &json!("Video"))
    );
    assert_eq!(video["PrimaryImageAspectRatio"], 16.0 / 9.0);
    assert_eq!(folder["PrimaryImageAspectRatio"], 2.0 / 3.0);
}

#[tokio::test]
async fn a_mixed_library_has_a_view_without_a_collection_type() {
    let s = Server::new(
        &["m/a.txt", "h/a.txt", "x/One (2001).mp4"],
        &[
            ("Mixed", "mixed", "m"),
            ("Home", "homevideos", "h"),
            ("Odd", "books", "x"),
        ],
    )
    .await;
    let views = s.get("/UserViews").await;
    let of = |name: &str| {
        let mut all = views["Items"].as_array().unwrap().iter();
        all.find(|v| v["Name"] == name).unwrap().clone()
    };
    assert_eq!(of("Mixed").get("CollectionType"), None);
    assert_eq!(of("Home")["CollectionType"], "homevideos");
    let folders = s.get("/Library/VirtualFolders").await;
    let kinds: Vec<_> = folders.as_array().unwrap().iter().collect();
    let kinds: Vec<_> = kinds.iter().map(|f| f["CollectionType"].clone()).collect();
    assert_eq!(
        kinds,
        [json!("mixed"), json!("homevideos"), json!("books")] as [Value; 3]
    );
    // Nothing is taken for a film, and the unknown kind is reported
    assert_eq!(s.get("/Items?recursive=true").await["TotalRecordCount"], 0);
    assert!(s.app.library().problems[0].starts_with("Odd: "));
}

#[tokio::test]
async fn home_videos_and_folders_count_in_all_only() {
    let h = home().await;
    let n = h.server.get("/Items/Counts").await;
    assert_eq!(n["ItemCount"], 6);
    assert_eq!(
        (&n["MovieCount"], &n["MusicVideoCount"]),
        (&json!(0), &json!(0))
    );
}

#[tokio::test]
async fn a_folder_is_watched_when_all_videos_below_it_are() {
    let h = home().await;
    let state = |v: Value| {
        let d = &v["UserData"];
        (
            d["Played"].clone(),
            d["UnplayedItemCount"].clone(),
            d["PlayedPercentage"].clone(),
        )
    };
    let watched = |id: &str| format!("/UserPlayedItems/{id}");
    assert_eq!(
        state(h.one(&h.trip).await),
        (json!(false), json!(2), json!(0.0))
    );
    assert_eq!(
        state(h.one(&h.none).await),
        (json!(true), json!(0), Value::Null)
    );
    h.server.post(&watched(&h.a), Value::Null).await;
    assert_eq!(
        state(h.one(&h.trip).await),
        (json!(false), json!(1), json!(50.0))
    );
    assert_eq!(
        state(h.one(&h.day).await),
        (json!(true), json!(0), json!(100.0))
    );
    // Marking a folder marks all videos below it, and nothing beside it
    h.server.send("DELETE", &watched(&h.a), Value::Null).await;
    let (status, data) = h.server.post(&watched(&h.trip), Value::Null).await;
    assert_eq!((status, &data["Played"]), (200, &json!(true)));
    for (id, is) in [(&h.a, true), (&h.b, true), (&h.c, false)] {
        assert_eq!(h.one(id).await["UserData"]["Played"], is);
    }
    let all = "/Items?recursive=true&sortBy=SortName";
    let unplayed = h.names(&format!("{all}&filters=IsUnplayed")).await;
    assert_eq!(unplayed, ["c"]);
    let played = h.names(&format!("{all}&isPlayed=true")).await;
    assert_eq!(played, ["a", "b", "Day", "None", "Trip"]);
}

#[tokio::test]
async fn a_folder_tells_what_is_in_it() {
    let h = home().await;
    let trip = h.one(&h.trip).await;
    assert_eq!(
        (&trip["ChildCount"], &trip["RecursiveItemCount"]),
        (&json!(2), &json!(2))
    );
    let fields = "fields=ChildCount,RecursiveItemCount";
    let listed = h
        .server
        .get(&format!("/Items?ids={}&{fields}", h.none))
        .await;
    let none = &listed["Items"][0];
    assert_eq!(
        (&none["ChildCount"], &none["RecursiveItemCount"]),
        (&json!(0), &json!(0))
    );
}

#[tokio::test]
async fn folders_and_videos_say_which_folder_holds_them() {
    let h = home().await;
    let all = h.server.get("/Items?recursive=true").await;
    let parent = |name: &str| {
        let mut items = all["Items"].as_array().unwrap().iter();
        items.find(|i| i["Name"] == name).unwrap()["ParentId"].clone()
    };
    assert_eq!(parent("Trip"), h.view.as_str());
    assert_eq!(parent("Day"), h.trip.as_str());
    assert_eq!(parent("a"), h.day.as_str());
    assert_eq!(parent("c"), h.view.as_str());
}

#[tokio::test]
async fn latest_and_resume_look_below_a_folder() {
    let h = home().await;
    let latest = |id: &str| format!("/Items/Latest?parentId={id}");
    assert_eq!(h.names(&latest(&h.trip)).await, ["b", "a"]);
    assert_eq!(h.names(&latest(&h.day)).await, ["a"]);
    assert_eq!(h.names(&latest(&h.view)).await, ["b", "a", "c"]);
    for id in [&h.a, &h.c] {
        let at = json!({ "PlaybackPositionTicks": 5_000_000_000u64 });
        h.server
            .post(&format!("/UserItems/{id}/UserData"), at)
            .await;
    }
    let resume = |id: &str| format!("/UserItems/Resume?parentId={id}");
    assert_eq!(h.names(&resume(&h.trip)).await, ["a"]);
    assert_eq!(h.names(&resume(&h.none)).await, [""; 0]);
    assert_eq!(h.names(&resume(&h.view)).await.len(), 2);
}

#[tokio::test]
async fn folders_are_browsed_level_by_level_and_come_first() {
    let h = home().await;
    let of = |id: &str| format!("/Items?parentId={id}&sortBy=IsFolder,SortName");
    // What the web app's list of a folder asks: direct children, folders first
    assert_eq!(h.names(&of(&h.view)).await, ["None", "Trip", "c"]);
    assert_eq!(h.names(&of(&h.trip)).await, ["Day", "b"]);
    let below = format!("{}&recursive=true", of(&h.trip));
    assert_eq!(h.names(&below).await, ["Day", "a", "b"]);
    let videos = format!("{below}&includeItemTypes=Video");
    assert_eq!(h.names(&videos).await, ["a", "b"]);
    let folders = format!("{below}&includeItemTypes=Folder");
    assert_eq!(h.names(&folders).await, ["Day"]);
}

#[tokio::test]
async fn search_and_favourites_take_folders_and_videos() {
    let h = home().await;
    let search = "/Items?recursive=true&searchTerm=a&includeItemTypes=Video,Folder";
    assert_eq!(h.names(search).await, ["a", "Day"]);
    let hints = h.server.get("/Search/Hints?searchTerm=Trip").await;
    assert_eq!(hints["SearchHints"][0]["Type"], "Folder");
    for id in [&h.a, &h.trip] {
        let mark = format!("/UserFavoriteItems/{id}");
        assert_eq!(h.server.post(&mark, Value::Null).await.0, 200);
    }
    let favourites = "/Items?recursive=true&filters=IsFavorite&sortBy=SortName";
    assert_eq!(h.names(favourites).await, ["a", "Trip"]);
}

#[tokio::test]
async fn folders_and_videos_cannot_be_identified() {
    let h = home().await;
    for id in [&h.a, &h.trip] {
        let sites = h.server.get(&format!("/Items/{id}/ExternalIdInfos")).await;
        assert_eq!(sites, json!([]));
        let chosen = json!({ "ProviderIds": { "Tmdb": "1" } });
        let apply = format!("/Items/RemoteSearch/Apply/{id}");
        let (status, why) = h.server.post(&apply, chosen).await;
        assert_eq!(status, 400, "{why}");
    }
}

#[tokio::test]
async fn a_scanned_home_video_is_offered_for_playing() {
    let s = Server::new(&["h/Trip/a.mp4"], &[("Home", "homevideos", "h")]).await;
    let all = s.get("/Items?recursive=true&includeItemTypes=Video").await;
    let id = all["Items"][0]["Id"].as_str().unwrap().to_string();
    let (status, info) = s
        .post(&format!("/Items/{id}/PlaybackInfo"), json!({}))
        .await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["MediaSources"][0]["Id"], id.as_str());
    let stream = format!("/Videos/{id}/stream?static=true");
    assert_eq!(s.send("GET", &stream, Value::Null).await.0, 200);
    // The folders above it, for the way back
    let above = s.get(&format!("/Items/{id}/Ancestors")).await;
    let names: Vec<_> = above
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["Name"])
        .collect();
    assert_eq!(names, ["Trip", "Home"]);
}

#[tokio::test]
async fn music_videos_tell_their_artists_and_album() {
    use crate::testfilms::mp4_saying;
    let s = Server::new(
        &["m/Tagged.mp4", "m/Written.mp4", "m/Bare.mp4", "h/Home.mp4"],
        &[("Music", "musicvideos", "m"), ("Home", "homevideos", "h")],
    )
    .await;
    let dir = s.dir.join("m");
    let tagged = mp4_saying(
        None,
        &[
            (b"\xa9ART", "Tag One; Tag Two"),
            (b"aART", "Album artist"),
            (b"\xa9alb", "Tag Album"),
            (b"\xa9day", "2015"),
        ],
    );
    std::fs::write(dir.join("Tagged.mp4"), &tagged).unwrap();
    std::fs::write(dir.join("Written.mp4"), &tagged).unwrap();
    std::fs::write(
        dir.join("Written.nfo"),
        "<musicvideo><title>By Hand</title><artist>A/B</artist><artist>Guest</artist>\
         <album>Nfo Album</album><year>2012</year></musicvideo>",
    )
    .unwrap();
    std::fs::write(s.dir.join("h/Home.mp4"), &tagged).unwrap();
    s.scan();
    let all = s
        .get("/Items?recursive=true&includeItemTypes=MusicVideo,Video")
        .await;
    let by_name = |n: &str| {
        let items = all["Items"].as_array().unwrap();
        items.iter().find(|i| i["Name"] == n).unwrap().clone()
    };
    let names = |v: &Value| -> Vec<String> {
        let all = v.as_array().unwrap();
        all.iter()
            .map(|a| a.get("Name").unwrap_or(a).as_str().unwrap().into())
            .collect()
    };
    let tagged = by_name("Tagged");
    assert_eq!(tagged["Type"], "MusicVideo");
    assert_eq!(names(&tagged["Artists"]), ["Tag One", "Tag Two"]);
    assert_eq!(names(&tagged["ArtistItems"]), ["Tag One", "Tag Two"]);
    assert_eq!(
        (&tagged["Album"], &tagged["ProductionYear"]),
        (&json!("Tag Album"), &json!(2015))
    );
    assert!(tagged.get("AlbumArtist").is_none() && tagged.get("AlbumArtists").is_none());
    let written = by_name("By Hand");
    assert_eq!(names(&written["Artists"]), ["A/B", "Guest"]);
    assert_eq!(
        (&written["Album"], &written["ProductionYear"]),
        (&json!("Nfo Album"), &json!(2012))
    );
    let bare = by_name("Bare");
    assert_eq!(
        (&bare["Artists"], &bare["ArtistItems"]),
        (&json!([]), &json!([]))
    );
    assert!(bare.get("Album").is_none());
    // A home video has none of this
    let home = by_name("Home");
    assert!(home.get("Artists").is_none() && home.get("Album").is_none());
    // An artist's id leads to the artist and to their videos
    let id = tagged["ArtistItems"][0]["Id"].as_str().unwrap().to_string();
    let artist = s.get(&format!("/Items/{id}")).await;
    assert_eq!(
        (&artist["Type"], &artist["Name"]),
        (&json!("MusicArtist"), &json!("Tag One"))
    );
    for q in ["artistIds", "parentId"] {
        let found = s.get(&format!("/Items?recursive=true&{q}={id}")).await;
        assert_eq!(names(&found["Items"]), ["Tagged"], "{q}");
    }
    // As in Jellyfin, search looks at names only
    let found = s.get("/Items?recursive=true&searchTerm=Tag%20One").await;
    assert_eq!(found["TotalRecordCount"], 0);
}

#[tokio::test]
async fn the_overview_counts_videos() {
    let s = Server::new(
        &["h/a/b.mp4", "h/c.mp4", "m/Song.mp4", "f/One (2001).mp4"],
        &[
            ("Home", "homevideos", "h"),
            ("Music", "musicvideos", "m"),
            ("Films", "movies", "f"),
        ],
    )
    .await;
    let v = s.get("/_module/status").await;
    assert_eq!(
        (&v["movies"], &v["videos"], &v["musicVideos"]),
        (&json!(1), &json!(2), &json!(1))
    );
}

#[tokio::test]
async fn the_settings_count_videos_however_deep() {
    let s = Server::new(
        &[
            "h/a/b/c.mp4",
            "h/a/d.mp4",
            "h/e.mp4",
            "f/Sub/One (2001).mp4",
            "t/Show/Season 1/Show S01E01.mp4",
        ],
        &[
            ("Home", "homevideos", "h"),
            ("Films", "movies", "f"),
            ("Series", "tvshows", "t"),
        ],
    )
    .await;
    for path in ["/_module/status", "/Crabaret/Settings"] {
        let v = s.get(path).await;
        let all = v["libraries"]
            .as_array()
            .or(v["values"]["libraries"].as_array());
        let items: Vec<_> = all.unwrap().iter().map(|l| l["items"].clone()).collect();
        assert_eq!(items, [json!(3), json!(1), json!(1)], "{path}");
    }
}
