//! The cache in a whole server: what the scan and the settings do to it, and the addresses for
//! administrators
use super::transcode::{form, piece, Quality, Track};
use super::*;
use crate::testapi::Server;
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
            sound: 1,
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
