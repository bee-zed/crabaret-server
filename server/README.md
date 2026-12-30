# The media server: a guide to the code

This is for somebody who can program, but is new to Rust. Rust words are explained where they come
up first.

The server is one program, `media-server`. It reads folders of films, and answers the same web
addresses as Jellyfin, so that apps made for Jellyfin work with it.

## Words you meet at once

- **Crate**: one unit that is compiled, a program or a library. **Package**: what `Cargo.toml`
  describes. There are two here, `media-server` (`server/`) and `crabaret-desktop` (`desktop/`).
- **Cargo**: the tool that builds, tests and fetches other people's crates. `Cargo.toml` lists what
  we use. `Cargo.lock` notes the exact versions.
- **Module**: usually one file. `mod store;` brings `store.rs` into the program. `api.rs` has more
  modules inside it, in the folder `api/`.
- `use`: a shortcut, so that `crate::store::User` can be written as `User`. `crate` means "this
  program", `super` means "the module above".
- `pub`: visible outside its own module. `pub(super)`: visible to the module above, and no further.
- **struct**: named fields together. **enum**: one of several shapes, each may carry data. `impl`
  holds the functions that belong to a struct or an enum.
- **Option**: `Some(value)` or `None`. There is no null. **Result**: `Ok(value)` or `Err(problem)`.
- `?` after a call: "if this is `None` or `Err`, leave this function now and hand that back".
- `match`: a `switch` that can take values apart. The compiler checks that no case is forgotten.
- `&x`: **borrow** `x`, look at it without taking it. `&mut x`: borrow it to change it. A value has
  one owner, and is freed when the owner is gone. There is no garbage collector.
- `Arc<T>`: a shared owner, which counts how many hold the value. `Mutex<T>` and `RwLock<T>`: a lock
  around a value, so that two threads cannot change it at once.
- `|a, b| ...`: a function without a name (a **closure**).
- `name!(...)`: a **macro**, code that writes code. `json!`, `format!` and `vec!` are common here.
- `async fn` and `.await`: the function can pause while it waits, for the network for example, and
  the thread does other work meanwhile. **tokio** is the library that runs these pauses.
- `#[...]`: a note to the compiler. `#[cfg(windows)]`: only part of the program on Windows.
  `#[test]`: a test.
- `unsafe { ... }`: a place where the compiler cannot check, here calls into the system. Each has a
  `// SAFETY:` comment that says why it is sound.
- `//!` describes the file it stands in. `///` describes the thing below it.

## How a request travels

1. `main.rs` reads the command line and the settings, opens the database, and builds one `App`: the
   struct that everything shares. It then starts listening (`run`).
2. `connections.rs` accepts each connection (`serve`), and decides who must go when there are too
   many. The library **hyper** reads HTTP from the connection and calls `api::handle`.
3. `api/request.rs`, `handle`: adds the headers that every answer gets, and calls `route`.
4. `route` cuts the path into parts, finds out who asks (from the token), reads the body, and picks
   the library that this person may see (`access.rs`). All of it goes into a `Ctx`.
5. `route` then tries the route tables in `api.rs`:
   - `module`: addresses under `/_module/`, for the program that runs the server (the phone app);
   - `open`: what anyone may ask without signing in;
   - `signed_in`: what needs a sign-in.

   Sending films is the exception: `/Videos/...` for streams, subtitles and pieces is picked out in
   `route` itself and goes to `media_file`, `pack_piece` or `live_piece` in `api/files.rs`.
6. A route table is one `match` on the method and the parts of the path. For example
   `("GET", ["items", id])` means `GET /items/<something>`, and calls the text in that place `id`.
7. Each line calls a **handler**, a function in a file of `api/`, which makes the answer. In
   `signed_in`, the handler gets a `Signed` (`api/signed.rs`): who asks, their library, what they
   have watched. A handler may stop early with an error answer, which is what `?` and `no(...)` do
   there.
8. An address that no table knows is written to the log as `not supported`, and answered with "not
   found".

The web app's own files (`/web/`) are sent by `api/web.rs`: `route` does that first of all, before
it looks for a sign-in. The live connection for open apps (`/socket`) goes to `socket.rs`.

## The files

Sizes differ a lot. The first line of each file says what it is for.

### Start, and what everything uses

| File | What it is for |
| --- | --- |
| `main.rs` | Command line, the shared `App`, starting and stopping, scanning. |
| `brand.rs` | The product's name and version, in one place. |
| `config.rs` | The settings file, `config.json`. |
| `util.rs` | Small helpers: ids, times, hashes, the log. |
| `platform.rs` | Everything that differs between Linux/Android and Windows. |
| `http.rs` | Reading requests and building answers, also sending parts of files. |
| `connections.rs` | Who may stay connected when it gets full. |

### The web addresses

| File | What it is for |
| --- | --- |
| `api.rs` | The route tables, and what they share (`Ctx`, `Caller`). |
| `api/request.rs` | From a raw request to a route table. |
| `api/signed.rs` | What handlers for signed-in people get. |
| `api/public.rs` | Answers for people who are not signed in. |
| `api/accounts.rs` | Users, signing in, new accounts, rights. |
| `api/items.rs` | Browsing and searching. |
| `api/home.rs` | The rows of the home screen. |
| `api/userdata.rs` | Watched, progress, favourites. |
| `api/sessions.rs` | What apps report while they play; who is connected. |
| `api/playback_info.rs` | How a film should be played. |
| `api/files.rs` | Sending films, subtitles, pictures and pieces. |
| `api/tickets.rs` | Passes for players that cannot sign in. |
| `api/system.rs` | About the server: information, log, scans, devices. |
| `api/admin.rs` | Settings, updates, choosing the right title. |
| `api/module.rs` | Answers for the program that runs the server. |
| `api/web.rs` | The web app's files. |
| `api/work.rs` | A limit on how much heavy work runs at once. |

### The rows of the home screen

The server chooses them, so that the web app and the Android app show the same. An app only draws
what it gets, under what it builds itself from Jellyfin's answers (Continue watching, Next up).

`GET /Crabaret/Home/Rows` (signed in). `userId`: an administrator may name somebody else.
`fields`: as for lists. `limit`: the most rows, 10 at most. The answer:

```
{ "Rows": [ { "Id": "genre-comedy", "Kind": "Genre", "Title": "More Comedy", "Subject": "Comedy",
              "Items": [ …as in a list… ], "More": { …or null } } ] }
```

`Title` is English. `Kind` and `Subject` let an app word it itself. `More` holds the query (encode
its values for the address: a genre may hold `&`) for
`/Users/{id}/Items` that shows the whole row; it may also list some that the row left out (no room,
already in two other rows, or begun). Without rows the answer is `{"Rows":[]}`.

The kinds of row. "Unseen" means neither watched nor begun. On the screen the order is: the best
unseen, a genre, released lately, a genre, a decade, short films, a genre, watch again, favourites,
an actor or director. A kind without enough items is left out.

| `Kind` | `Subject` | What is in it |
| --- | --- | --- |
| `TopUnseen` | | Unseen with a rating, best first. |
| `Genre` | the genre | Up to three: the genres watched most, lately watched weighing more, else the largest. Unwatched first, then by rating. |
| `Recent` | | Unseen from this year and last, newest first. |
| `Decade` | `1990` | One decade, another one on another day. |
| `Short` | | Unseen films under 90 minutes. |
| `Again` | | Watched more than 180 days ago, or watched and a favourite. |
| `Favourites` | | Favourites. |
| `Actor`, `Director` | the name | One row: who has the most among the unseen. |

Rules for all of them:

- Films and series only, and only those with a poster.
- A row has at least 6 items and at most 20. An item stands in two rows at most, the first ones.
- A genre that would repeat more than half of a row already there is passed over.
- At most 10 rows: one of each kind, and three genres.
- The same all day (UTC) for the same person; what is watched or marked can change it.

### What is behind the addresses

| File | What it is for |
| --- | --- |
| `library.rs` | Finds films, series, home videos and music videos in folders and understands their names. |
| `tags.rs` | Artist, album and date from the tags inside MP4, MOV and MKV files. |
| `skipped.rs` | Files and folders that a scan leaves out. |
| `numbers.rs` | Episode numbers in the other forms that Jellyfin understands. |
| `disc.rs` | Blu-ray discs that were copied to a folder, and camcorders' cards. |
| `seasons.rs` | Which season a folder is, from its name. |
| `query.rs` | Filtering, searching and sorting. |
| `rows.rs` | Which films and series make the rows of the home screen. |
| `dto.rs` | Turns our data into the JSON that Jellyfin apps expect. |
| `store.rs` | The database: users, sign-ins, progress, preferences. |
| `access.rs` | Which folders each person may see. |
| `joining.rs` | Rules for the first administrator and for sign-up. |
| `tries.rs` | Slows down password guessing. |
| `settings.rs` | What an administrator can change. |
| `details.rs` | Posters and descriptions from The Movie Database. |
| `discovery.rs` | Lets apps find the server on the home network. |
| `blurring.rs` | Makes placeholders of pictures in the background, after scans. |
| `picture.rs` | Reads a JPEG or PNG picture, shrunk. |
| `blurhash.rs` | Writes a shrunk picture as a BlurHash. |
| `socket.rs` | The live connection to open apps. |
| `update.rs` | Looks for a newer version. |
| `metrics.rs` | What happened in the last hour. |

### Films themselves

| File | What it is for |
| --- | --- |
| `probe.rs` | Reads the header of a film file: length, picture, sound, chapters. |
| `length.rs` | The length of AVI and TS files. |
| `avi.rs` | The tracks of AVI files. Only listed: such a film is sent as it is. |
| `ts.rs` | The tracks of transport streams (TS, M2TS, MTS), only listed too. |
| `headers.rs` | Size, speed and channels, from the start of a picture or sound stream. |
| `mkv.rs` | Walks through an MKV file. |
| `guard.rs` | Remembers which file was being read, in case it brings the server down. |
| `subtitles.rs` | SRT and WebVTT text. |
| `charsets.rs` | The Windows character sets of old subtitle files. |
| `embedded.rs` | Subtitles stored inside a film. |
| `tracks.rs` | Which sound and subtitles a person chose. |
| `playback.rs` | Can this player play this file as it is? |
| `pack.rs` | Films already cut into pieces (HLS and DASH). |
| `live.rs` | Converting while somebody watches (the phone does the work). |
| `prepare.rs` | Smaller versions made in advance (the phone does the work). |

### The computer program (`desktop/src/`)

A small separate program that starts the server, opens the browser and offers a way to stop.
`main.rs` is the start, `server.rs` runs `media-server` as a child process, `linux.rs` and
`windows.rs` are what a person sees on each system.

## Where data is kept

In the folder given with `--data`. `scripts/run-on-computer.sh` uses `~/.local/share/crabaret`.

| In that folder | What it is |
| --- | --- |
| `config.json` | Settings: port, folders of films, switches. |
| `server.db` | A SQLite database: users, sign-ins, progress, preferences, what the last scans learned, placeholders of pictures. |
| `pictures/` | Posters and backgrounds that were fetched. |
| `subtitles/` | Subtitles taken out of films. |
| `prepared/` | Smaller versions of films. |
| `watching/` | Pieces of the film being converted now. Emptied at every start. |
| `reading` | A note of the file being read just now. |
| `update.json` | What the last look for a new version found. |

The films are only read, never changed. The list of films is held in memory and made again by each
scan.

## Build, run, test

Install Rust with [rustup](https://rustup.rs). Then, from the top folder of the repository:

```
cargo build                        # builds the server
cargo test --workspace             # all tests, also the desktop program's
cargo fmt --all                    # tidies the layout of the code
cargo clippy --workspace --all-targets   # a second pair of eyes: points out clumsy code
scripts/run-on-computer.sh <folder with films>    # builds and runs; needs the built web app
```

To run it by hand, without the web app:

```
cargo run -p media-server -- --data ~/crabaret-try --add-user me    # type a password (4 or more)
cargo run -p media-server -- --data ~/crabaret-try --port 8099
```

`scripts/build-android-server.sh` builds the server for phones.

`scripts/check-same.py <server program> <output file>` starts a server with made-up films, sends it
about a thousand requests and writes down the answers. Run it on the program before and after a
change that should change nothing, then compare the two files.

Tests stand at the end of the file they test, in `mod tests`.

## A reading order

Easiest first. Do not try to understand every line.

1. `brand.rs`, `discovery.rs`, `metrics.rs`: short and self-contained.
2. `util.rs`, then `subtitles.rs`: plain functions, with tests to read along.
3. `api.rs`: only the tables. Pick an address you know.
4. `api/public.rs`, `api/userdata.rs`, then `api/accounts.rs`: handlers.
5. `api/signed.rs` and `api/request.rs`: how they are called.
6. `main.rs`: the `App` struct and how it starts.
7. `store.rs`, `query.rs`, `dto.rs`.
8. `library.rs`, `probe.rs`, `playback.rs`.
9. Last: `connections.rs`, `live.rs`, `pack.rs`, `mkv.rs`.

A good first change: add a field to what `time` answers in `api/public.rs`, run the server, and open
`/GetUtcTime` in a browser. If the compiler complains, read the whole message: it usually says what to do.
