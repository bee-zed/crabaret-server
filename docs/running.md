# Running Crabaret

The server is a Rust program (`server/`). `cargo` is Rust's tool that downloads what is needed, builds and tests. The phone app (`android/`) is a small Java app that carries the same server inside it.

## On a computer

Finished packages for Windows and Linux: see `on-a-computer.md`. From the source code:

```
cd crabaret-server
scripts/run-on-computer.sh ~/Videos
```

The first time it asks for a username and a password. Then open http://localhost:8090. Stop with Ctrl+C. Settings and users stay in `~/.local/share/crabaret`; change folders later in the web app, under Settings, Libraries. The web app must have been built once (see below).

## On a phone

On the phone: Settings, About phone, Software information, tap Build number seven times. Then Settings, Developer options: turn on USB debugging (cable) or Wireless debugging.

- Cable: connect it and accept the question on the phone.
- Wi-Fi, first time: Wireless debugging, Pair device with pairing code, then `adb pair <address shown there>` and type the code. After that: `adb connect <address on the Wireless debugging screen>`.

```
adb devices                                    # shows the names of the phones
adb -s <name> install -r android/app/build/outputs/apk/release/app-arm64-v8a-release.apk
```

`-r` updates the app and keeps its settings. Very old phones with a 32-bit system need the file with `armeabi-v7a` in its name.

## After changing the code

| What you changed | What to run in `crabaret-server` |
| --- | --- |
| Server (`server/`) | `scripts/build-android-server.sh`, then `scripts/build-apk.sh` |
| Web app (`../jellyfin-web`) | `npm run build:production` there, then `scripts/pack-web.sh ../jellyfin-web/dist` and `scripts/build-apk.sh` here |
| Phone app (`android/`) | `scripts/build-apk.sh` |

Then install as above. On a computer, `scripts/run-on-computer.sh` builds the server by itself.

## Limits, and a reverse proxy

These settings are only in `config.json`, and count after a restart:

| Setting | Meaning |
| --- | --- |
| `address` | The only address to listen on, for example `"192.168.1.10"`. Empty, as it is at first: every address of the device. With `"127.0.0.1"` only this device gets in, for example a reverse proxy on it. The device itself always gets in at `127.0.0.1`, also when the address is one of version 6, such as `"::1"`. `"::"` means every address. The same as `--address`. |
| `ffmpegPath` | The FFmpeg to convert with (sound, and pictures too where it has x264), as a full path, for example `"/usr/bin/ffmpeg"`. Empty, as it is at first: the one the package brought, or else the added one, or else the one on the `PATH`. See `modules.md` |
| `trustedProxies` | Reverse proxies whose `X-Forwarded-For` is believed: `["127.0.0.1", "172.18.0.0/16"]`. Without it everybody behind a proxy counts as one address, and shares the limits below. Name only your own proxy: anybody named here can claim to be any address. |
| `allowedOrigins` | Websites on other addresses that may use this server from a browser. `["*"]` at first, as with Jellyfin: casting and web apps kept elsewhere need it. Sign-in is by token, never by cookie, so a website gets nothing by it that it has no token for. Example: `["https://tv.example.org"]`. |

| What | Limit |
| --- | --- |
| Wrong passwords | Five in a row for one account from one address, then a wait that doubles from 5 seconds to 15 minutes. 30 from one address for all accounts together, 50 for one account from everywhere; after that each address still gets one try every five minutes. A device that has signed in before has a count of its own, and devices that are signed in notice nothing. A home counts as one address with IPv6 too (its first 64 bits). The answer is 429 with `Retry-After` |
| Passwords | At least 4 characters for new ones |
| A user's picture | JPEG, PNG, WebP or GIF, up to 5 MB, judged by what is in the file. It is kept and sent as it came: not made smaller, and whatever the file says about where a photo was taken stays in it. Like the posters it is fetched without a sign-in, by whoever knows the user's id |
| One account | 100 signed-in devices (the oldest goes), 2,000 stored preferences of up to 128 KB each and 4 MB together, 40 live connections and 64 requests at once: more requests wait for their turn, for 15 seconds at most |
| Connections | A quarter of the open files the system allows, at most 1,024, and as many again for the device itself. When there is no room, connections that say nothing go first; films and live connections never do |
| One film | Lists of up to 8 MB with 200,000 pieces, 32 MB of subtitle text, 200 tracks. Tables of up to 64 MB in an MP4 file, which is about 24 hours at 30 pictures a second; a longer one plays, but has no length and no tracks |
| A file that stops the server | When the server dies twice while it reads the same file, it leaves that file alone, so that everything else works. The film stays in the library without details. The activity list and the page with the folders say which file it is. It gets another try when you start a scan by hand, when it changes, after an update of the server, and after a week. Stopping the server, or a phone that switches off, does not count |

A link in a film folder may lead to another drive. A link to a file outside your folders counts only when it leads from a film to a film, from a picture to a picture or from subtitles to subtitles; anything else is not sent, and the log says so. So a film whose real file has another ending, or none, does not play when that file lies outside your folders. A hard link is not a link but the file itself, and no program can tell: whoever may make hard links in your film folders can show files that way.

The web app may be shown inside another page (a frame) only by pages of the same address. Scripts come only from this server, Google's casting and YouTube. Themes, as people load them with `@import` in the field for their own CSS, work from `https` addresses, not from `http`.

## Checks

`cargo test` runs the server's own tests. `scripts/check-*.mjs` test the finished server, the web app and the phone app's screens in a browser, and `scripts/check-installer.sh` the phone app's downloader. `scripts/check-safety.mjs` tries what the limits above are there for. None of them asks anything of GitHub or The Movie Database. If `cargo` is not found, run `. ~/.cargo/env` first.
