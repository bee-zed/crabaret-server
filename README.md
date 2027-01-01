# Crabaret

A small, modern media server, written in Rust. It runs on Windows and Linux, in a container, and on Android as an app like any other, also on a phone you no longer use. It serves films, series, home videos and music videos to its own apps and to any app made for [Jellyfin](https://jellyfin.org).

Crabaret is a separate project and is not made or endorsed by the Jellyfin team. It uses a changed version of Jellyfin Web, and the media server follows the Jellyfin API. 

**Licence:** GNU General Public License, version 2 or (at your option) any later version, see `LICENSE`. The finished programs also contain parts under the Apache License 2.0, which fits with version 3 but not with version 2, so they are shared under version 3 (`LICENSE-GPL-3`). The files in `source/` were made from Jellyfin's own server and keep its licence; they are for reference and are not part of the program.

**State: early version.** Tested on a Linux laptop, and on a phone for basic use. It keeps sending in the phone's deep sleep. Long runs, battery use over a day and starting with the phone are not tested yet.

## What works
- Sign-in, users, administrators, changing passwords
- Films and series from folders, with names, posters and `.nfo` files as Jellyfin and Kodi use them (also `tvshow.nfo` for a series and `season.nfo` for a season)
- While a JPEG or PNG poster or background loads, apps can show a blurred placeholder of it (BlurHash), as with Jellyfin. The server makes them in the background after a scan; other kinds of picture, such as WebP, get none.
- Episode numbers as Jellyfin reads them: `S01E02` and `1x02`, and also `01 - Title`, `Episode 16`, `E01`, `Show - 101` and others, with the season from the folder, whose name is read as Jellyfin reads it (`Season 2`, `Show S02`, `2. Staffel`, `Temporada 2` and more). Shows named after their day (`Show 2024-03-17`) are listed in the order of their days.
- A Blu-ray copied to a folder (`BDMV` in it) is one film, named after the folder. What plays is its largest piece, which on most discs is the film itself; the pieces are not joined. Each disc of a film on several is a film of its own, shown as `Film - Disc 1` and `Film - Disc 2` (Jellyfin joins some of them into one; we could only play the first). In a series a disc is one episode where its folder says which (`Show S01E03`); otherwise the pieces on it are listed one by one.
- A camcorder's card (`AVCHD`, or `.MTS` files in `BDMV`) is not such a disc: every recording on it is listed (Jellyfin shows the card as one film).
- What Jellyfin always leaves out is left out: recycle bins, what NAS boxes keep for themselves (such as `@eaDir`), `lost+found`, `metadata`, `subs` and samples.
- Libraries with one folder or several, as in Jellyfin: the same series in two folders is one
- Five kinds of library, named as in Jellyfin: Movies, Shows, Home videos, Music videos, and Mixed movies and shows. Home videos and music videos are browsed folder by folder; a music video gets its artists and album from its `.nfo` file or from tags in MP4, MOV and MKV files. No pictures are made from the videos themselves yet, photos are not listed, and there are no pages for artists
- Browsing, search, filters, similar titles, resume, next up, watched, favourites
- Playing files as they are (MP4, MKV and others the player supports), with seeking, and `.srt`/`.vtt` subtitle files. These may be Unicode or a Windows character set: the language in the name (`Film.ru.srt`) says which; without it Western European, Cyrillic and Arabic are told apart by guessing.
- Subtitles inside MKV and MP4 files (SRT, WebVTT, ASS and MP4 text). They are taken out the first time somebody chooses one, and kept. ASS is shown as plain text, unless the player reads it from the film itself.
- The audio and subtitles a person chose for each film and episode, also in the next episode
- Films that are already cut into pieces: HLS (`.m3u8`) and DASH (`.mpd`, MP4 pieces). Nothing is converted. For DASH the server writes matching HLS lists, so apps made for Jellyfin play both. Put each film in its own folder, for example `Film (2020)/master.m3u8` or `Film (2020)/hls/master.m3u8`.
- Converting a film while it is watched, with the phone's own video chip, when the player cannot play it as it is: 720p at most, for one viewer at a time. It starts at the point where the viewer is and stays a little ahead. It can be turned off.
- On a computer or in a container, FFmpeg converts films while they are watched. Where the player can play the picture as it is, only the sound is converted, for up to three viewers. Otherwise, or for a slow connection, the picture is made into H.264 at 720p, 480p or 360p with x264, from H.264 and HEVC films in MKV, MP4 and MOV: one viewer at a time for each eight processor cores, and a size that the computer converts slower than the film plays gives way to the next smaller one. The converted pieces are kept in the cache. The Docker image and the Windows and Linux packages bring FFmpeg 8.1.4 with x264 (under the GPL 2 or later); nothing needs to be installed. An FFmpeg named in `config.json` still goes first. The Android apps do not use FFmpeg. See `docs/modules.md`.
- One set of settings: folders, users, posters and prepared films are changed in the web app's Settings, from any device. The phone app opens the same Settings, and keeps only what belongs to the phone.
- Playing in another app (such as MX Player or VLC) from the Jellyfin app: the link opens that one film without a sign-in, for twelve hours or until the device that made it signs out
- Finding the server on the home network, and live updates in open apps
- Posters and descriptions from The Movie Database, if you add your own free key. Titles and years are then sent there. Names, pictures and `.nfo` files next to your films always win.
- Preparing films, if you switch it on: the phone's own video chip makes a 720p version (H.264 and stereo AAC) of films that some players or slow Wi-Fi cannot manage. Only while charging and below 40 °C, one at a time, within the space you allow (10 GB unless you change it). Your own files stay as they are. There is no FFmpeg in the app.
- Telling an administrator when there is a newer version. The server asks GitHub once a day, sends nothing about itself, and can be told not to. The phone app downloads and installs it when somebody presses the button.
- In the phone app: a Monitor page (data sent, processor, memory, plays, storage, recent activity, battery level and heat), and a pause when the phone gets too hot or nearly empty

This product uses the TMDB API but is not endorsed or certified by TMDB.

## What does not, yet
- DASH with WebM pieces, in several parts (periods), copy-protected or live; subtitles listed inside HLS or DASH lists (`.srt` and `.vtt` files beside them work)
- Converting in 10-bit or HDR. Converting the picture works in the phone app only, for one viewer at a time.
- Subtitles made of pictures (PGS from Blu-ray, VobSub from DVD), except in players that read them from the film itself; the look of styled subtitles (ASS) in the web app
- Music, photos, books, live TV, collections, playlists, watching together, plugins
- Limits per user (libraries, age ratings, disabling). The server refuses them instead of pretending.
- Choosing another audio track in browsers that can only play the first one, when the server runs on a computer without the converter (on a phone, or with the converter, the film is converted for it)
- HTTPS and access from outside the home network. See "Limits, and a reverse proxy" in `docs/running.md`

## Layout
| Where | What |
| --- | --- |
| `server/` | The media server, in Rust |
| `desktop/`, `packaging/` | What people start on a computer, and the packages for Windows and Linux: see `docs/on-a-computer.md` |
| `android/` | The phone app (Java, no libraries). Screens are in `app/src/main/assets/ui`, modules in `assets/modules` |
| `docs/modules.md` | How to make a module |
| `scripts/` | Build scripts |
| `spec/`, `.se/`, `source/`, `tools/` | The Jellyfin API spec: see `docs/api-spec.md` |

## Building
Needs Rust with the targets `aarch64-linux-android` and `armv7-linux-androideabi`, the Android SDK (platform 36) and NDK 28, JDK 21 and Gradle 8.14.

```
cargo test
cargo build --release                          # for this computer
scripts/build-android-server.sh                # for phones
scripts/pack-web.sh <production web build>     # the web app
scripts/build-apk.sh                           # the phone app
```

`build-apk.sh` works offline and expects the needed Gradle files to be in the local cache. The signing key is read from `~/.local/share/crabaret-signing/signing.properties`, or the file named in `CRABARET_SIGNING`. Without one the app is not signed.

For the Play Store, which updates its apps itself: `scripts/build-apk.sh -Pstore :app:assembleRelease`. That build does not look for updates and cannot install any.

For step by step instructions see `docs/running.md`. By hand, on a computer: `media-server --data <folder> --add-user <name>` (password on standard input), write `<folder>/config.json`, then `media-server --data <folder> --web <web build>`.

```json
{ "serverName": "Living room", "port": 16192, "libraries": [{ "name": "Films", "kind": "movies", "path": "/media/films" }] }
```

A library with several folders has them in `paths`, see `docs/modules.md`, "Libraries and their folders".
