//! Makes the blurred placeholders of pictures (BlurHash) in the background, after each scan: one
//! picture at a time with a pause after it, as the device may be an old phone. Until a picture has
//! one, lists simply name none; no notice is sent, the next list an app asks for has it.
use crate::{blurhash, library, library::Library, picture, store::Store, util::log, App};
use std::{
    collections::HashSet,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// The placeholder of one picture; empty if none can be made of it. None: try again later.
fn of(path: &Path) -> Option<String> {
    match picture::shrink(path) {
        Ok(s) => {
            let (across, down) = blurhash::components(s.whole.0, s.whole.1);
            Some(blurhash::encode(&s.rgb, s.width, s.height, across, down))
        }
        Err(picture::Fail::Never) => Some(String::new()),
        Err(picture::Fail::Read) => None,
    }
}

/// Forgets those of pictures that the library no longer has
pub fn tidy(store: &Store, l: &Library) {
    let there: HashSet<String> = l.pictures().map(|p| p.path.display().to_string()).collect();
    store.tidy_blurs(|p| there.contains(p))
}

/// The pictures that have not been looked at yet, each once
fn work(store: &Store, l: &Library) -> Vec<library::Image> {
    let mut seen = HashSet::new();
    l.pictures()
        .filter(|p| !store.blurred(&p.tag) && seen.insert(&p.tag))
        .cloned()
        .collect()
}

async fn all(app: &Arc<App>) {
    let todo = work(&app.store, &app.library());
    if todo.is_empty() {
        return;
    }
    let (mut new, mut made, mut saved) = (vec![], 0, Instant::now());
    let total = todo.len();
    for x in todo {
        let begun = Instant::now();
        let path = x.path.clone();
        // A mistake in a decoder ends this picture only
        let hash = tokio::task::spawn_blocking(move || {
            let hash = of(&path)?;
            // Not if the file was changed meanwhile: the next scan gives it another tag
            let tag = library::image(&path)?.tag;
            Some((tag, hash))
        })
        .await
        .unwrap_or_else(|_| Some((x.tag.clone(), String::new())));
        if let Some((_, hash)) = hash.filter(|h| h.0 == x.tag) {
            made += usize::from(!hash.is_empty());
            new.push((x.path.display().to_string(), x.tag, hash));
        }
        if new.len() >= 50 || saved.elapsed() >= Duration::from_secs(10) {
            app.store.save_blurs(&new);
            new.clear();
            saved = Instant::now();
        }
        // Busy a quarter of the time at most
        let pause = (begun.elapsed() * 3).clamp(Duration::from_millis(10), Duration::from_secs(10));
        tokio::time::sleep(pause).await;
    }
    app.store.save_blurs(&new);
    log(format!(
        "made blurred placeholders for {made} of {total} pictures"
    ));
}

/// Waits for scans, and ends with the server
pub async fn run(app: Arc<App>) {
    loop {
        app.unblurred.notified().await;
        all(&app).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::random_hex;

    #[test]
    fn a_picture_is_looked_at_once() {
        let d = std::env::temp_dir().join(format!("blurring-{}", random_hex(8)));
        std::fs::create_dir_all(d.join("films/One (2001)")).unwrap();
        let file = |n: &str, b: &[u8]| std::fs::write(d.join("films/One (2001)").join(n), b);
        file("One (2001).mkv", b"x").unwrap();
        let mut dots = vec![];
        let mut e = png::Encoder::new(&mut dots, 8, 8);
        e.set_color(png::ColorType::Rgb);
        e.write_header()
            .unwrap()
            .write_image_data(&[90; 192])
            .unwrap();
        file("poster.png", &dots).unwrap();
        file("fanart.webp", b"RIFF\0\0\0\0WEBP").unwrap();
        let store = Store::open(&d.join("data")).unwrap();
        let libs: Vec<crate::config::LibraryConfig> = serde_json::from_value(serde_json::json!([
            { "name": "Films", "kind": "movies", "paths": [d.join("films")] }
        ]))
        .unwrap();
        let l = library::scan(&libs, &store, true, &|| false).unwrap();
        let todo = work(&store, &l);
        assert_eq!(todo.len(), 2);
        let done: Vec<_> = todo
            .iter()
            .map(|x| {
                let path = x.path.display().to_string();
                (path, x.tag.clone(), of(&x.path).unwrap())
            })
            .collect();
        store.save_blurs(&done);
        assert!(work(&store, &l).is_empty());
        assert!(store.blur(&todo[0].tag).is_some() && store.blur(&todo[1].tag).is_none());
        tidy(&store, &l);
        assert!(store.blurred(&todo[0].tag));
        tidy(&store, &Library::default());
        assert!(!store.blurred(&todo[0].tag));
        drop(store);
        std::fs::remove_dir_all(d).unwrap();
    }
}
