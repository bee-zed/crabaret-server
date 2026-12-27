//! Heavy work and how much of it may run at once: it is done outside the threads that answer
//! requests, and whoever has to wait too long is told so.
use crate::http::{empty, reply};
use axum::http::{header, StatusCode};
use axum::response::Response;
use std::time::Duration;
use tokio::sync::Semaphore;

pub(super) fn too_many(t: impl Into<String>, seconds: i64) -> Response {
    let mut r = reply(StatusCode::TOO_MANY_REQUESTS, "text/plain", t.into());
    r.headers_mut().insert(header::RETRY_AFTER, seconds.into());
    r
}

pub(super) type Place = tokio::sync::SemaphorePermit<'static>;

/// Work outside the threads that answer. It keeps its place until it is really done: whoever asked
/// for it may have hung up long before.
pub(super) async fn work<T: std::marker::Send + 'static>(
    place: Place,
    f: impl FnOnce() -> T + std::marker::Send + 'static,
) -> Option<T> {
    tokio::task::spawn_blocking(move || {
        let _place = place;
        f()
    })
    .await
    .ok()
}

/// A place for the heavy work with passwords, which is done for two at a time. Err: so many wait
/// already that it is better to say so.
pub(super) async fn turn() -> Result<Place, Response> {
    static TWO: Semaphore = Semaphore::const_new(2);
    let busy = || {
        too_many(
            "Many people are signing in just now. Try again in a moment.",
            5,
        )
    };
    match tokio::time::timeout(Duration::from_secs(10), TWO.acquire()).await {
        Ok(Ok(p)) => Ok(p),
        _ => Err(busy()),
    }
}

pub(super) async fn heavy<T: std::marker::Send + 'static>(
    f: impl FnOnce() -> T + std::marker::Send + 'static,
) -> Result<T, Response> {
    work(turn().await?, f)
        .await
        .ok_or_else(|| empty(StatusCode::INTERNAL_SERVER_ERROR))
}

/// The answer to somebody who has to wait
pub(super) fn wait(what: &str, n: i64) -> Response {
    too_many(
        format!("{what}. Try again in {}.", crate::tries::words(n)),
        n,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn work_keeps_its_place_when_nobody_waits_for_it() {
        static ONE: Semaphore = Semaphore::const_new(1);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let ((begun, begins), (go, goes)) =
                    (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
                let asked = work(ONE.acquire().await.unwrap(), move || {
                    begun.send(()).unwrap();
                    let _ = goes.recv();
                });
                // Whoever asked goes away while the work is under way
                assert!(tokio::time::timeout(Duration::from_millis(50), asked)
                    .await
                    .is_err());
                begins.recv_timeout(Duration::from_secs(10)).unwrap();
                assert_eq!(ONE.available_permits(), 0);
                go.send(()).unwrap();
                assert!(tokio::time::timeout(Duration::from_secs(10), ONE.acquire())
                    .await
                    .is_ok());
            });
    }
}
