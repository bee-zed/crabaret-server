//! What apps are answered about the kinds of library beside films and series.
use crate::testapi::Server;
use serde_json::{json, Value};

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
