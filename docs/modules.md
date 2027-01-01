# Modules

A module is a server program plus a description. The phone app reads the description and runs the program. The module shows its own settings, as pages of its web app. The app has no code for any particular module.

## Adding one
1. Build the program for Android and put it in `android/app/src/main/jniLibs/<abi>/lib<name>.so`. It is a normal program; the name is only so that Android unpacks it as a file that may be started.
2. Add `android/app/src/main/assets/modules/<id>/module.json`.

In this version modules are part of the app package. Installing them separately is not built yet.

## module.json
| Field | Meaning |
| --- | --- |
| `id`, `name`, `description`, `version` | Shown to the owner. `id` is also the folder name for its data. |
| `program` | File name in `jniLibs` |
| `arguments` | `{data}`, `{config}` and `{web}` are replaced by paths private to the module |
| `web` | Optional zip next to `module.json`, unpacked to `{web}` when the app version changes |
| `open` | Address opened by the Open button |
| `exits` | Meaning of exit codes. `port-in-use` stops the retries and tells the owner. `restart` starts the module again at once: it asked for that itself. |
| `settingsPages` | Addresses in the module's own web app: `all` (its settings), `folders` and `convert`. The app opens them in a window that has no access to the phone. |
| `extras` | Ready-made screens the module supports: `users`, `scan`, `libraries`, `metrics`, `activity` |
| `discovery` | Name of the switch that needs network broadcasts to reach the phone |
| `convert` | Name of the switch that lets the phone convert films for this module, see below |
| `settings` | List of `key`, `type` (`text`, `number`, `switch`, `folders`), `label`, `help`, `default`, `min`, `max`, `kinds`. `optional` lets a text be empty. `live` means the setting counts after `reload`, without a restart. `recommend` is a line on the first screen while the setting is empty. A setting named `port` is required. |

Settings live in `{config}` as JSON, and only there. The app writes the file before a start, with defaults for what is missing. While the module runs, both may change it: change only the keys you mean to, write a new file and rename it over the old one.

## What the program must do
- Listen on the `port` from its settings.
- Answer `GET /_module/health` with `{"ok": true}` once ready.
- Accept other `/_module/` addresses only from the device itself and with `Authorization: Bearer <MODULE_TOKEN>`. The token is in the environment and changes at every start.
- Offer only folders inside the places in `MODULE_ROOTS` (one per line): the phone's storage.
- After changing its own settings, print the line `@settings` on standard output. The app then reads them again.
- Never write a password or key plainly. `MODULE_SECRET` in the environment is 64 hexadecimal digits (32 bytes) to encrypt them with. The app keeps it encrypted by a key in Android's Keystore. It is missing when the Keystore does not work: then keep what is already encrypted as it is.
- End within five seconds of a TERM signal, or when standard input closes (the app has gone).
- Write messages to standard error, one per line. They are shown in the log and nothing else. Standard output is only for the lines that begin with `@`, so nothing that a message quotes from outside can pass for one. Anything else there is ignored.
- Use no processor time while nobody uses it.

Other programs than the phone app can run the server too. With `--restarts` it knows that code 10 starts it again, also without `MODULE_TOKEN`. Leave that token out when nothing converts films: with it the server tells players that it can.

| Address | Needed for |
| --- | --- |
| `GET /_module/status` | Numbers on the first screen |
| `POST /_module/update` | The switch `checkUpdates`: looks for a newer version now, see Updates |
| `POST /_module/reload` | Settings marked `live` |
| `POST /_module/sign-in` | Signs the owner in to the module's settings pages: `token`, `user`, `server`, `name` |
| `POST /_module/scan` | `scan` |
| `GET /_module/metrics` | `metrics`: `upSeconds`, `memoryBytes`, `cores`, `minutes` (the last hour, only minutes in which something happened: `at` in ms, `bytes`, `requests`, `cpuMs`), `plays` (times in ms, 7 days), `storage` (`name`, `bytes`) |
| `GET /_module/activity` | `activity`: newest first, `at` in ms, `text`, `severity` |
| `GET`, `POST /_module/users`, `DELETE /_module/users/{id}`, `POST /_module/users/{id}/password` | `users`. `POST` takes `username`, `name`, `email`, `password`; the first one becomes administrator. `GET` also gives `admin`, `allFolders` and `folders` (ids) |
| `POST /_module/users/{id}/folders` | `EnableAllFolders`, `EnabledFolders`: what this person sees |
| `GET /_module/waiting`, `POST`, `DELETE /_module/waiting/{id}` | People who wait for approval. `POST` approves, with the same two fields; `DELETE` removes the account |
| `POST /_module/settings` | Sign-up settings on the users page. The same as `POST /Crabaret/Settings` |

## Converting films (`convert`)
The app can make smaller versions of videos with the phone's own video chip. It works on one at a time, while the phone is charging and 5 °C below the heat limit (40 °C as installed), and only while the switch is on. The module decides what is converted.

| Address | Meaning |
| --- | --- |
| `GET /_module/convert/next` | The next job, or `null`. The same job is given again until it is finished: the app goes on where it stopped. |
| `POST /_module/convert/{id}` | `{"done": true, "report": "..."}`, or `{"error": "...", "final": true}`. Without `final` it may be tried again. |
| `GET /_module/convert` | `on`, `ready`, `bytes`, `waiting`, `full`, `refused` (`name`, `reason`) |
| `DELETE /_module/convert` | Deletes everything that was made |
| `POST /_module/convert/now` | What the phone is doing: `name`, `percent`, `why` (the reason for waiting), or `null` |

A job has `id`, `name`, `input` (file), `output` (folder, made by the app), `seconds`, `fps`, `width`, `height`, `videoBitsPerSecond`, `pieceSeconds` and `audio` (`index`, `mime`, `language`). The result is an HLS package: `master.m3u8` is written last, and `tracks.json` names the sounds that are in it, by their `index`.

If the program ends by itself it is started again after 2, 5, 15, 60 and then every 300 seconds.

## Converting while somebody watches (`@live`)

For a film that a player cannot play as it is. The module promises the player the whole film as pieces of equal length, and the app makes the pieces the player asks for, starting anywhere. This needs neither the charger nor the switch for converting in advance; that work waits while somebody watches.

The module prints the line `@live` on standard output whenever there is something new to ask for. The app then uses:

| Address | |
|---|---|
| `GET /_module/live` | `null` when nobody is watching. Otherwise a job as above, with `pieceSeconds` (whole pictures), `count` (pieces in the film), at most one `audio` (`mime`, `codec`, `language`, `sameBefore`: tracks of the same kind before it, `place`: sounds of any kind before it, `sounds`: how many there are), and `run`, `from`, `until`, `end`, `busy`. |
| `POST /_module/live/{run}/{name}` | Hands over one finished piece: the body is the piece itself, 16 MB at most. The answer comes at once. |
| `POST /_module/live/{run}` | The run is over: `{"report": "..."}`, or `{"error": "...", "final": true}`. `final`: this phone can never convert the film. |

A new number in `run` means: leave the present work and begin at piece `from`. Numbers are never used twice, also not after a restart. The app stops after piece `until` and goes on when it grows. It never makes piece `end` or one beyond: the run is over when it gets there, because the module has that piece already or the film has no more. A run so covers only pieces that are missing. After 30 seconds without a new wish it gives the video chip back and reports the run as over; the module starts a new run when the viewer needs more. `busy` is false while nothing is to be made.

Piece `n` holds the film from `n * pieceSeconds` on. The pieces are named `v-start.mp4`, `v-00000.m4s` and so on for the picture, and `a-...` for the sound. The app writes no files: it holds a piece in memory, hands it over, and goes on when the module has taken it. Each run hands over the start piece of a track before that track's first piece.

A piece is refused (400 with `{"error": "..."}`) when its run is not the present one, its name is not one of the four kinds above, the film has no such piece (or no sound), or it is empty. A larger body is answered with 413, and a request without the module's token with 404. A refusal or no answer ends the run with an error in its report.

What the module takes goes into the cache (below), under the group of this film in this quality: maker, size, bit rate, codec, piece length, sound track and a settings version (`SETTINGS` in `live/phone.rs`, to be raised whenever the converting changes what comes out). The player gets its pieces from there. They stay when the viewer leaves, so a second viewing does not convert them again. A piece that the cache cannot store is held in memory, and made again if it is asked for after it was dropped. When an administrator empties the cache while somebody watches, the run goes on, and missing pieces are made anew.

Where no phone app is there to convert (a computer or a container), FFmpeg can make the pieces instead: of the sound only, or of picture and sound where it can convert pictures. See below.

## Converting with FFmpeg (the converter)

Not a module: the server itself runs FFmpeg. It is used only where the server is not run by the phone app (no `MODULE_TOKEN`), converting while watching is on, and an FFmpeg passed the checks. On Android there is none. It converts in one of two ways, chosen in one place (`convert` in `live.rs`):

- **Sound only**: the film's sound becomes stereo AAC and its picture is copied, into MP4 pieces. This is taken wherever the player can play the picture as it is, as it is much less work.
- **Picture and sound**: everything the phone's chip converts, FFmpeg converts too, where it **can convert pictures**: it has the `libx264` encoder and the `scale` filter, and converts the self-test film's picture. When a film is converted, at which size, and what the player is told are the same as with the phone. The status says in `Pictures` whether it can. The FFmpeg that the packages and the download bring (8.1.4-1) cannot: it goes on converting sound only.

### Converting the picture

Only MKV, MP4 and MOV with an H.264 or HEVC picture, 8 or 10 bit. HDR films come out with pale colours, as nothing maps them, and the server does not yet read what would tell them apart.

The size is the phone's: 1280x720, 854x480 or 640x360 at most, by the connection, never larger than the film, in the film's shape. x264 with preset `veryfast`, `-crf 23` held to the size's bit rate (`-maxrate`, and `-bufsize` twice that), `yuv420p`, and a key picture at the start of every piece and nowhere else. The sound is the chosen track in stereo AAC; a film may have none.

Pieces are of one length, as the phone's (whole pictures, about 3 seconds), and **the sound is inside them**: picture and sound share one fragment, so one run's pieces meet another's without either drifting. A run seeks exactly, half a second before its first piece and on a whole number of AAC frames, and what it makes before that piece is dropped. Every run writes the same start piece.

The pieces go to the cache, into the group of this film in this quality (`ffmpeg x264`; `PICTURE_SETTINGS` in `ffmpeg.rs` is to be raised whenever the command changes what comes out). Nothing is written to `watching/`. A run covers only what is missing: it starts at the first missing piece a viewer needs and stops before the next one that is there. It waits when it is a minute ahead, and is stopped when the viewer leaves or has gone past its end. A film that FFmpeg failed on is not offered again until the converter is tested again or the server restarts.

One picture is converted at a time for each 8 logical processors (1 for up to 8, 2 for up to 16). A viewer who finds no place is answered as with a busy phone (`RateLimitExceeded`). Viewers of converted sound are counted apart.

**A computer that is too slow for a size** gets the next smaller one. A run measures seconds of film made for each second of work, while it is not waiting and after its first piece; a measure counts after 20 seconds of film and only if no other picture was converted meanwhile. The last one of each size (720, 480, 360) is kept in `picture-speeds.json` in the data folder, for one FFmpeg (path, version, size and time of the file): another forgets them. Below 1.1 a size is too slow and tried again later: after an hour when one measure found it slow, after a day when the next one did too, and after 7 days from then on (one slow measure may only mean that the computer was busy). A measure that is fast enough begins the count anew; 360 is given in any case. The converter's status gives each size's `TooSlow` and `TriedAgain` (unix seconds, or null).

### Where the code is

All in `server/src/`.

| File | What is in it |
| --- | --- |
| `addon.rs` | Finding an FFmpeg and checking it (what it can read and write, and a test on `assets/converter-selftest.mkv`), the state, and the jobs behind the API |
| `install.rs` | The table `BUILDS`, download, size and SHA-256 checks, where the program is kept, and the one that came with a package |
| `ffmpeg.rs` | The command lines, and taking FFmpeg's output apart into the start piece and timed fragments |
| `keyframes.rs` | Keyframe times from the index of an MKV or MP4, where the pieces start, and which sound is which |
| `running.rs` | One FFmpeg run over a film: giving pieces to the viewer's folder or to the cache, waiting while far enough ahead, stopping |
| `live.rs` | The places for viewers, the playlist, and what a film needs to be converted |
| `live/phone.rs` | The phone's side: its group in the cache, what a run covers, taking in a piece |
| `live/picture.rs` | FFmpeg converting the picture: which films, the size, its group in the cache, when a run starts |
| `speeds.rs` | How fast pictures are converted, by size |
| `playback.rs` | Whether a player could take the film if only its sound were converted (`sound_only`), and which other sound to take (`other_sound`) |

`api/playback_info.rs` chooses the way to play, and `api/admin.rs` answers the API below.

The server looks for FFmpeg in this order: `ffmpegPath` in `config.json`, the included one, the added one, the first on the `PATH`. The first that passes is used. It does so at the start and when asked to test. `ffmpegPath` is read from the file only: the settings pages do not take it, or a stolen administrator sign-in could run any program. An added FFmpeg is run only if its size and SHA-256 are those in `BUILDS`. It is kept in `addons/ffmpeg/<version>/` in the data folder.

The included one is the file `crabaret-ffmpeg` (`crabaret-ffmpeg.exe` on Windows) in the folder of the server's own program. The Docker image and the Windows and Linux packages bring it; the Android apps do not. It too is run only with the size and SHA-256 of `BUILDS`; another file there is passed over and the reason is told. `packaging/ffmpeg.sh` puts it into a package, with the licences of its release in a folder `ffmpeg` and a `NOTICE.txt`, and checks a finished package (`ffmpeg.sh check`). It takes the build from `BUILDS`, from the release or from the folder `FFMPEG_DIR`.

Where only the sound is converted, the pieces go into `watching/` in the data folder. Three viewers at once (`WITH_FFMPEG`). One viewer needs 600 MB of free space, and each further one 400 MB more. A film is refused when its longest piece, at the film's average bitrate, would be over 128 MB. Only MKV, MP4 and MOV.

### The API

For administrators. Every address answers with the status below. `POST` returns at once, so ask with `GET` until `State` is no longer `downloading` or `testing`. `DELETE` waits until it is done. A refusal is 400 with `{"error": "..."}`. There is one job at a time, so a second one is refused as busy. On Android, `POST` and `DELETE` are refused.

| Address | What it does |
| --- | --- |
| `GET /Crabaret/Converter` | The status |
| `POST /Crabaret/Converter/Install` | Downloads this computer's build, tries it, and only then keeps it |
| `POST /Crabaret/Converter/Test` | Looks for an FFmpeg again and tries it |
| `DELETE /Crabaret/Converter` | Removes what the server added. It stops those who watch with it. The included one stays |
| `DELETE /Crabaret/Converter/Speeds` | Forgets how fast pictures were converted, so that every size is tried again |

| Field | Meaning |
| --- | --- |
| `State` | `unavailable` (the phone app), `absent`, `downloading`, `testing` (also the look at the start, and removing), `ready`, `failed` |
| `Source` | `system`, `included`, `added`, or `null` when no usable FFmpeg is known. It and `Version` can be set during a job, beside a working FFmpeg |
| `Version` | What that FFmpeg says of itself, or `null` |
| `Pictures` | Whether the FFmpeg in use converts pictures too |
| `PicturesWhy` | Why it does not, or `null` |
| `Speeds` | The measures: for each size `Height`, `Speed` (times the film's own speed), `Measured` (Unix seconds), `TooSlow` |
| `Configured` | The one in use is the one that `ffmpegPath` names |
| `DownloadBytes`, `InstalledBytes` | Of the build for this computer, or `null` without one |
| `Done` | Bytes downloaded, 0 unless `downloading` |
| `CanInstall` | There is a build for this computer, and the included FFmpeg is not the one in use. `POST .../Install` is refused while it is |
| `Added` | There is something in the add-on's folder, working or not |
| `About` | The release page with the source and licences, or `null` |
| `Why` | Why it failed, or `null`. It can be set while `State` is `ready` |

`GET /Crabaret/Settings` has `canConvertLive`: a phone app is there, or an FFmpeg was found. A media source of which only the sound is converted has `SoundOnly: true`.

### A new FFmpeg

It is built by `scripts/ffmpeg` in the [main repository](https://github.com/bee-zed/crabaret/tree/main/scripts/ffmpeg), and published as a release of its own there. The release holds `server-table.txt`, with a `Build { ... }` line for each system. Copy those lines into `BUILDS` in `install.rs`, and set `SUMS_SHA` in `packaging/ffmpeg.sh` to the SHA-256 of the release's `SHA256SUMS`. A newer FFmpeg reaches the packages with a new version of Crabaret. Take them from the very files that were published: another build can give other bytes. Each published build needs a `version` of its own, because it names the folder. `url` must be an address that `update::may_ask` allows. After an update of the server with new lines, an added copy of the old build is not used until it is installed again. After publishing, try **Install** against the real release once, on a server without an included one. Then check the settings page, the docs and the web app's text for the old version number and address.

### Differences from Jellyfin

- FFmpeg has its own `/Crabaret/Converter` addresses. The included FFmpeg is a small one; Jellyfin ships with a full one of its own.
- Sound is always converted to stereo AAC; Jellyfin keeps more channels when the player takes them. A picture is converted to H.264 of 720p at most, from H.264 and HEVC, with x264 only: no hardware encoders, no subtitles burnt in.
- The server measures how fast it converts and gives a smaller size where it is too slow. Jellyfin does not.
- The address is `/Videos/{id}/live/{ticket}/main.m3u8`, which is itself the list of pieces. Its only query parameter is `PlaySessionId`.
- Fields of our own: `ErrorText`, `CanConvert`, `SoundOnly`. There is no `TranscodeReasons` or `TranscodingInfo`, so apps may show "Transcoding" where Jellyfin would show a remux.
- A player must take HLS with MP4 pieces and AAC. One that takes only TS pieces is refused. Without an FFmpeg that converts pictures, so is a request for a smaller version.
- Where the picture is copied, a film without usable keyframe times is refused (or converted whole, where pictures can be). Jellyfin cuts pieces of equal length.
- FFmpeg is held back by not reading what it writes, without Jellyfin's throttler and segment cleaner.
- There is a limit on viewers.
- When the usual sound can be converted, another language is never played in its place. Only a sound of the same language that plays as it is may be taken.
- The user policy still reports audio transcoding and remuxing as not allowed, and nothing enforces it.

### Known limits

In early experiments, starting in the middle of a film moved the player's clock by about 60 to 220 ms. Picture and sound move together, but subtitles from separate files would be that far off. It has not been measured again since.

## The cache

The server keeps what it has converted, so that a second viewing does not convert again. Its first kind, `transcode`, holds converted pieces of films, for each film and quality. Converting the picture while somebody watches fills it: the phone's (`@live`, above) or FFmpeg's (above). Converting only the sound with FFmpeg does not: its pieces hold the film's own picture, copied, and are as large as the film, so they stay in `watching/` and go when the viewer leaves. Converting in advance keeps its own folder too. Jellyfin has no lasting cache of converted pieces: this goes beyond Jellyfin.

### How it works

- One manager, on a thread of its own, is the only code that writes, renames or deletes in the cache folder and that reads or writes the table. Everything else talks to it through a channel. Whether a piece is there is answered from memory.
- A **group** is everything cached for one thing in one form: one film in one quality. It may have holes. Its id is a hash of the kind, the item's id and the key, which says everything that changes the bytes: who converted, size, bit rate, codec, piece length, sound track and the maker's settings version.
- A **piece** is a file, `<cache folder>/<kind>/<group id>/<name>`. It is written under a temporary name and renamed when it is whole.
- A start piece that differs from the stored one empties the group: the other pieces would not play with it.
- Pieces are never replaced. One made twice is kept as it was first.
- A stored file that has been deleted from outside is noticed when it is asked for, and the piece is made again.

### Limits and making room

| Setting | Default | Meaning |
| --- | --- | --- |
| `cacheGb` | 5 | The most the whole cache may take. 0 turns it off |
| `cacheTranscodeGb` | `null` | The most converted films may take, when they have a limit of their own. Never more than `cacheGb`. 0 turns this kind off |
| `cacheDays` | 30 | A group that nobody read or wrote for this long goes |
| `cacheSpareGb` | 2 | Free space the cache leaves on the storage |

They are in `config.json`, and `GET` and `POST /Crabaret/Settings` show and change them. A change counts from the next piece on; a lower limit makes room at once.

Whether a piece can be stored is decided before a byte is written, and what has to go is deleted first, so the files never add up to more than the limit. Whole groups go, the least recently used first; the expired ones are the oldest. A group that somebody watches, or that is pinned, never goes. When that leaves no room, nothing is deleted and the piece is **not stored**: it is held in memory for those who watch (48 MB a group at most, and dropped when all viewers are 5 pieces past it).

Reading or writing any piece counts for the whole group, so all its pieces expire together. The time is kept in memory and written to the database at most every 5 minutes, when the last viewer leaves, and when the server stops. A pinned group does not expire.

### A film that changed

When a group is opened, the film's size and time of change are compared with those noted when the pieces were made. Both the same: trusted. Another size: the pieces are deleted. The same size at another time: a hash of 64 KB from the start, the middle and the end decides. A whole film is never read for this. After a scan that could read every folder, the cache also forgets the films that are gone or of another size.

### Cleaning up

At the start and then once a day: folders without a row, rows without a folder, half-written files and expired groups are deleted, and the sizes are counted again from the files, one group at a time. If the table cannot be read, nothing is written or deleted.

### The table

`cache_groups` in the server's database, one row for each group that has stored pieces:

| Column | Meaning |
| --- | --- |
| `id` | The group, and the name of its folder |
| `kind` | `transcode` |
| `owner` | The item's id |
| `key` | The form, as readable text |
| `facts` | About the source file: size, time of change, hash of three parts (JSON) |
| `made`, `used` | Unix seconds: when it was made, and last read or written |
| `pinned` | 1: never expires and never goes to make room |

There are no sizes: they are counted from the files.

### The API for administrators

| Address | What it does |
| --- | --- |
| `GET /Crabaret/Cache` | The state, below |
| `DELETE /Crabaret/Cache` | Empties it, also pinned and watched groups; who watches goes on. `?kind=`, `?owner=` (an item's id) and `?group=` empty a part; given together, all must fit. Answers with the state. Anything else in the address is refused and empties nothing |
| `POST /Crabaret/Cache/Pin/{id}` | Pins a group |
| `DELETE /Crabaret/Cache/Pin/{id}` | Unpins it |

A refusal is 400 with `{"error": "..."}`.

| Field | Meaning |
| --- | --- |
| `Limits` | `TotalBytes`, `Days`, `SpareBytes` |
| `Bytes`, `FreeBytes` | Used by stored pieces, and free on the storage |
| `FilledBy` | What fills the cache on this server: `"phone"` for the phone's converting, `"ffmpeg"` for an FFmpeg that converts pictures (both also while the owner has converting switched off), `null` where nothing does |
| `Kinds` | For each: `Kind`, `Bytes`, `LimitBytes` (what it may really use) |
| `Groups` | `Id`, `Kind`, `Owner`, `Key`, `Bytes`, `Pieces` (stored files, start pieces included), `LastUsed` (Unix seconds), `Pinned`, `Open` (somebody watches it), `Name` (the film's; an episode's after its series'; `null` when it is no longer in the library), `Width`, `Height`, `BitRate` (picture bits a second), `HasSound` |

### Where the code is

All in `server/src/`.

| File | What is in it |
| --- | --- |
| `cache.rs` | What the rest of the program uses: the handle, a viewer, a writer, the limits, and the manager's thread |
| `cache/manager.rs` | The groups: opening, taking in pieces, holding in memory, closing, forgetting, the table |
| `cache/room.rs` | Making room |
| `cache/clean.rs` | Cleaning up and expiry |
| `cache/source.rs` | What is noted about the converted file |
| `cache/disk.rs` | Writing, listing and deleting files |
| `cache/admin.rs` | What the API asks for |
| `cache/transcode.rs` | The first kind: what its groups and pieces are called |

## Accounts without anybody signed in

A setting with `"people": "first"` in `module.json` is a switch under Phone options, Users, as long as there is no administrator (`administrator` in `status`). After that the page Users has the people, those who wait, and the switches for sign-up. `status` has what it needs: `waiting` (a number), `signUp` (`open`, `approval`, `allFolders`, `folders`) and in `libraries` each library's `id`, `name`, `kind`, `path` (its first folder), `paths` (all of them) and `items`.

| Setting | Meaning |
| --- | --- |
| `setUpFromOtherDevices` | Off at first. The first administrator may be created from the web app or another device. Works only while there is none, and turns itself off once there is one, however that one was made. On a computer or in a container the start option `--allow-set-up` does the same without writing it down. Narrower, and what the packages for computers use: a program that starts the server gives it 32 characters or more in `SET_UP_KEY`, new each time, and opens `/Crabaret/Start/<key>` in the browser of the same computer. Only that browser may then create the first administrator |
| `openSignUp` | Off at first. People may make an account of their own. Never as administrators, and only when there is an administrator |
| `signUpApproval` | New accounts wait for an administrator. Goes on each time `openSignUp` is turned on, unless the same request says otherwise. Turning it off approves nobody who waits already |
| `signUpAllFolders`, `signUpFolders` | What new people see without approval. Nothing, until an administrator chooses |

| Address, no sign-in needed | |
| --- | --- |
| `GET /Crabaret/Welcome` | `HasAdministrator`, `MaySetUp`, `MaySignUp`, all true or false. Nothing else |
| `POST /Crabaret/SetUp`, `POST /Crabaret/SignUp` | `Username`, `Password` (4 characters or more), optional `Name` and `Email`. Answers 200 with `Id`, `Username`, `Name`, `IsAdministrator`, `Waiting`. When `Waiting` is true the account needs approval, and the app says so; otherwise it signs in as usual. Otherwise a sentence as plain text with 400 (something to correct), 403 (not allowed) or 429 (too often) |

One address can make 5 accounts in 24 hours and try 30 times in an hour. The counts start again when the server does. Behind a reverse proxy everybody has the proxy's address and shares them, unless the proxy is named in `trustedProxies` (see `running.md`). At most 20 people can wait at the same time; after that sign-up is refused until an administrator has decided about some.

Signing in to a waiting account answers 403 with a sentence, and only after the right password. A wrong password gets the usual 401.

| Address, for administrators | |
| --- | --- |
| `GET /Crabaret/Waiting` | A list with `Id`, `Username`, `Name`, `Email`, `Since` |
| `POST /Crabaret/Waiting/{id}` | Approves: `EnableAllFolders` (needed), `EnabledFolders` |
| `DELETE /Crabaret/Waiting/{id}` | Refuses: the account is removed |

## Identify

Only for administrators, with the addresses and forms Jellyfin uses, for films and series. For anything else the answer is 400 with a sentence.

| Address | |
| --- | --- |
| `GET /Items/{id}/ExternalIdInfos` | The kinds of number that can be searched for: `Tmdb` and `Imdb` |
| `POST /Items/RemoteSearch/Movie`, `.../Series` | `SearchInfo` with `Name`, `Year`, `ProviderIds`. A number counts more than a name. An empty list: nothing found |
| `POST /Items/RemoteSearch/Apply/{id}?replaceAllImages=` | One of the results. Answers 204 when the new details can be seen |
| `GET /Crabaret/Own/{id}` | `Fields`: what comes from the folder itself and stays. `Below`: whether seasons or episodes have something of their own |
| `GET /Crabaret/Found/{name}` | A small picture for a result, fetched by the server. Only addresses from a search are answered |

When it fails, the answer is a sentence as plain text: 400 (no key, or something to correct), 502 (key refused, no connection, busy), 503 (somebody else is saving), 504 (too slow). A search takes 20 seconds at most, saving 45. The key is never in an answer or a log.

A chosen title is marked as chosen in the table `details`, and the automatic search never replaces it. Seasons and episodes, also new ones, are looked up by the number that was chosen. This happens after the answer. `scripts/check-identify.mjs` tests it with a stand-in for The Movie Database.

## Updates

`GET /Crabaret/Version` needs no sign-in: `Version`, `Api`, `OldestApi`, `Platform`. An app looks there first, to know whether it and the server fit together. `server/src/brand.rs` says when to raise the two numbers.

The setting `checkUpdates` (on by default) lets the server ask for `latest.json` in the newest release on GitHub: the first time 5 to 15 minutes after starting, then every 24 to 26 hours. It asks for nothing else and sends nothing about itself. The result is kept in `update.json` in the data folder, so that a new start does not ask again.

| Address | For administrators |
| --- | --- |
| `GET /Crabaret/Update` | `Supported`, `On`, `Version`, `Platform`, `CheckedAt` (ms), `IsNewer`; only when newer: `Newest`, `Notes` (a page), `File` (for phones). The same is in `status` as `update` |
| `POST /Crabaret/Update` | Looks now and answers the same, with `Problem` in words when that failed |

The file is used as a whole or not at all: versions are three numbers, and every address has to begin with the project's releases on GitHub. Redirects are followed only to `github.com` and `*.githubusercontent.com`.

Only the phone app installs, and only after a press (`android/app/src/updates`). It reads the file again itself, so this works also when the server does not start. Before Android's installer gets the download, the app checks its size, SHA-256, package name, version code and that it is signed with the app's own key.

`-Pstore` builds the app without any of this, and without the permission `REQUEST_INSTALL_PACKAGES`. It starts the server with `UPDATE_CHECK=off`. The test copy (`-Pbench`) has none of it either. For tests, `UPDATE_FILE` names another address and `UPDATE_WAIT` the seconds until the first look.

## Libraries and their folders

A library is of one kind and has one folder or several, as in Jellyfin. What is in its folders shows as one library. `libraries` in `POST /Crabaret/Settings` is the whole list; in the settings file it has the same form.

| Field | Meaning |
| --- | --- |
| `name`, `kind` | `kind` is `movies`, `tvshows`, `homevideos`, `musicvideos` or `mixed` (films and series together). A library of a kind the server does not know stays empty, and the server says so |
| `path` | The first folder. Older versions of the server and older apps know only this one |
| `paths` | All folders, the first one first. Counts wherever it is given. The settings file leaves it out when there is one folder |
| `id` | Made by the server, never by the sender. Send it back, so that the library stays the same one |

A sender that gives only `path`, and names the first folder of a library that is there, keeps all folders of that library. A folder may be in one library once. `GET /Library/VirtualFolders` lists the folders in `Locations` and `PathInfos`; Jellyfin's addresses for changing them are not there.

- The same series in two folders of a library is one series: same folder name, and no different year or number in `tvshow.nfo`. The first folder gives the series its id. Where several could be meant, the one with the same year is, and without such a one the folder stays apart. Two folders of series inside one folder stay two.
- The same film in two folders is two entries, as in Jellyfin.

An older version of the server reads such a file and shows only the first folder of each library. When it saves settings it drops the others, and the ids. It makes a library's id from its first folder, so where the folder a library began with has been removed, people who are limited to some libraries lose that one until an administrator chooses it again.

## Folders per person

(Here "folders" are libraries, as apps made for Jellyfin call them.)

The policy of a user has `EnableAllFolders` and `EnabledFolders`, as in Jellyfin. The ids are those of `/UserViews`, and `libraries` in `/Crabaret/Settings` has them too. Administrators always see everything.

- The rule is in one place, `server/src/access.rs`: each request gets a library made for the person behind it, in which other folders do not exist. So every address answers as it does for an unknown id, and a new address follows the rule by itself, as long as it uses the library of the request.
- A library keeps its id, also when its name changes or folders come and go. A library that was removed and added again, or that changed from films to series, is a new one, and limited people do not see it until an administrator chooses it for them.
- Limits are per library, not per folder.
- A film that is in two libraries, because a folder of one lies inside a folder of the other, is there for somebody who may see one of them.
- Changes count at once, also for tokens and tickets given out before. A film that is being sent stops.
- Pictures are fetched without a sign-in, as in Jellyfin. Their tag has a mark that says for whom it was made, so apps must send tags as they got them.
- With `mediaSignIn` off, files without a sign-in come only from folders that everybody may see.

`scripts/check-folder-limits.mjs` walks through every address in `api.rs` as a limited person. `scripts/check-people.mjs` tests the screens.
