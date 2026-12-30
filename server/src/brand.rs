//! Names. The product name people see lives here and nowhere else.
pub const NAME: &str = "Crabaret";
/// Apps made for Jellyfin compare this exact text before they will connect, so it is part of the
/// protocol, not a label.
pub const PROTOCOL_PRODUCT: &str = "Jellyfin Server";
/// What this server offers to apps, a whole number of its own and not the version. GET
/// /Crabaret/Version tells it. Raise API by one when an app would notice: a new address or field
/// that apps are meant to use, or another meaning of an old one. Not for repairs. Raise OLDEST_API
/// only when apps made for an older number stop working with this server, to the oldest number that
/// still works. 1: version 0.2.0, which had no such address. 2: this address, updates, folders per
/// person, approval, Identify. 3: home video, music video and mixed libraries, and the item types
/// Folder, Video and MusicVideo.
pub const API: u32 = 3;
pub const OLDEST_API: u32 = 1;
pub fn platform() -> &'static str {
    if cfg!(target_os = "android") {
        "android"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}
pub fn version() -> serde_json::Value {
    serde_json::json!({
        "Version": env!("CARGO_PKG_VERSION"),
        "Api": API,
        "OldestApi": OLDEST_API,
        "Platform": platform(),
    })
}
/// The Jellyfin release whose behaviour this server follows.
pub const PROTOCOL_VERSION: &str = "12.4.0";
#[cfg(test)]
mod tests {
    use super::*;
    /// The native app reads these names. Changing them breaks apps that are already out there.
    #[test]
    fn the_version_as_apps_read_it() {
        let v = version();
        assert_eq!(
            v.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["Api", "OldestApi", "Platform", "Version"]
        );
        assert!(
            v["Api"].as_u64().unwrap() >= v["OldestApi"].as_u64().unwrap()
                && v["OldestApi"].as_u64().unwrap() >= 1
        );
        assert!(
            crate::update::numbers(v["Version"].as_str().unwrap()).is_some()
                && ["android", "windows", "linux"].contains(&v["Platform"].as_str().unwrap())
        );
    }
}
