# What Crabaret improves over Jellyfin

Notes for a video. Everything here was checked on 24 and 25 December 2026, against Jellyfin's own source code (13.0.0, unreleased) or by measuring.

## In one sentence
Crabaret turns the old phone in your drawer into a home media server, with a new look, and still works with apps made for Jellyfin.

## Say this correctly
- Crabaret is a fork of Jellyfin. The **web app** is Jellyfin's, heavily redesigned. The **server** is new, written from scratch in Rust, and follows Jellyfin's API so that existing apps work.
- It is a separate project, not made or endorsed by the Jellyfin team. Jellyfin is free, volunteer-made and far more complete. Without it there would be no Crabaret.

## Benchmarks: Crabaret against Jellyfin
**In short, on a Galaxy S20 FE:** Crabaret answers 0.3 seconds after starting, and Jellyfin in HomeDroid after 75 to 84 seconds. Crabaret takes 5 times less memory, uses 8 times less processor time to send a film, and shows a list of films about 450 times faster.

### On two phones, against Jellyfin in HomeDroid
Measured on 25 December 2026. Jellyfin 10.11.11 ran in HomeDroid 1.2.0, the usual way to have it on a phone. Only one server ran at a time, and background apps were cleared before each test.

#### Galaxy S20 FE (Android 13)

| | Crabaret | Jellyfin in HomeDroid | Difference |
| --- | --- | --- | --- |
| From starting it until the server answers | 0.3 s | 75 to 84 s | about 250 times |
| Memory, app closed | 70 MB (the server itself: 4.9 MB) | 376 MB (Jellyfin itself: 285 MB) | 5 times less |
| Memory with 10 simulated viewers at 8 Mbit/s | 82 MB | 392 MB | 5 times less |
| Processor when nobody is watching | 0.2% of one core | 0.5% of one core | both very low |
| List of 10 films | 0.26 ms (0.34) | 117 ms (129) | about 450 times |
| Details of one film | 0.27 ms (0.70) | 47 ms (52) | about 170 times |
| Search | 0.90 ms (1.1) | 73 ms (105) | about 80 times |
| Getting ready to play | 0.63 ms (1.5) | 69 ms (71) | about 110 times |
| Sending a film as fast as possible | 312 MB/s | 104 MB/s | 3 times |
| Processor time for each GB sent | 3.1 s | 26 s | 8 times less |
| Size | 11.6 MB | HomeDroid 52 MB, and 364 MB for Jellyfin and what it needs | 36 times smaller |

#### Galaxy A20e (Android 11, 3 GB of memory)

| | Crabaret | Jellyfin in HomeDroid | Difference |
| --- | --- | --- | --- |
| From starting it until the server answers | 0.6 s | 63 to 65 s | about 100 times |
| Memory, app closed | 59 to 86 MB (the server itself: 3.8 MB) | 375 MB (Jellyfin itself: 290 MB) | 4 to 6 times less |
| Memory with 10 simulated viewers at 8 Mbit/s | 75 to 97 MB | 377 MB | 4 to 5 times less |
| List of 10 films | 1.9 ms (2.1) | 164 ms (192) | about 90 times |
| Details of one film | 1.3 ms (1.5) | 108 ms (145) | about 85 times |
| Search | 1.6 ms (1.8) | 196 ms (198) | about 120 times |
| Getting ready to play | 1.2 ms (1.5) | 95 ms (129) | about 80 times |
| Sending a film as fast as possible | 200 MB/s | 42 MB/s | 5 times |
| Processor time for each GB sent | 6.5 s | 59 s | 9 times less |

#### How to read it
- The first number is the usual case; 95 of 100 requests were faster than the number in brackets.
- Requests were made on the phone itself, so Wi-Fi is not included. Over Wi-Fi people wait for the network as well.
- **This compares two ways of running a server on a phone, not two servers in general.** HomeDroid runs Jellyfin inside a small Linux system with a helper (proot) that slows every file and network operation. Jellyfin on a normal computer does not have that burden and was not part of this test. Say "Jellyfin in HomeDroid, on this phone".
- **The 10 viewers were simulated.** A test program on the phone itself read the film at the speed of 10 viewers, without Wi-Fi and without 10 real devices. Say "simulated viewers".
- **One full run for each server and phone.** Only the start of Jellyfin was timed three times. Another run may give somewhat different numbers.
- Both could serve the 10 simulated viewers at 8 Mbit/s without falling behind (Jellyfin at most 0.3 s). While a film plays, nobody would notice a difference. Starting, browsing and the memory left for other apps are where it can be felt.
- HomeDroid is more than a media server: its own dashboard, SSH and web hosting are part of its memory (about 90 MB).
- The libraries were not the same. On the S20 FE Crabaret had 5 films and 45 episodes, and Jellyfin 2 films, which is easier for Jellyfin. On the A20e both had the same 13 folders, which Jellyfin showed as 36 films, because it lists the loose pieces of DASH and HLS films.
- Crabaret's requests were made 100 times each, Jellyfin's 25 times, because 100 took too long.
- Posters are left out: Crabaret sent the original (238 KB), Jellyfin a smaller copy (55 KB).
- Battery use is not measured.

### On a laptop, without HomeDroid
| | Crabaret | Jellyfin |
| --- | --- | --- |
| Memory after starting | 11 MB, with 43 titles | 287 MB, with an empty library |
| Time until it answers | 0.04 seconds | 6 to 11 seconds |

Both on the same laptop. The Jellyfin was a development build and the laptop was busy, so a released version may do better: say "in my test". On a Galaxy A20e, the server program itself used 4.4 MB, plus 47 MB for the app around it.

### Raw data
The complete results are in `docs/benchmarks/` (four JSON files). The test is `scripts/bench/bench.py`; `scripts/bench/raw.py` makes these tables from the files. "Middle" is the median: half of the requests were faster.

Starting Jellyfin was timed by hand, from pressing "Start server" in HomeDroid until Jellyfin answered:
- Galaxy S20 FE: 75.2, 84 and 84 seconds. One more try was given up because the timer's limit was too short.
- Galaxy A20e: 64.7, 64.8 and 63.0 seconds
- Crabaret: 0.26 seconds on the S20 FE, 0.64 on the A20e, from opening the app

#### Raw data: Galaxy S20 FE
Measured 2026-12-25 02:35 (Crabaret) and 2026-12-25 02:42 (Jellyfin). Times in milliseconds.

| Request | Crabaret: middle | 95 of 100 | slowest | bytes | Jellyfin: middle | 95 of 100 | slowest | bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Server information | 0.15 | 0.66 | 0.92 | 206 | 23.91 | 31.19 | 34.35 | 209 |
| Libraries | 0.26 | 0.7 | 1.4 | 3,397 | 112.67 | 118.83 | 121.36 | 1,170 |
| Home: continue watching | 0.2 | 0.49 | 1.45 | 2,061 | 114.1 | 121.93 | 122.97 | 48 |
| Home: newest | 0.2 | 0.97 | 1.23 | 1,339 | 73.12 | 77.55 | 83.31 | 1,424 |
| List of 10 films | 0.26 | 0.34 | 1.82 | 3,721 | 116.61 | 129.32 | 133.32 | 1,530 |
| Search | 0.9 | 1.09 | 1.48 | 22,279 | 72.59 | 105.47 | 495.95 | 1,440 |
| One film | 0.27 | 0.7 | 1.43 | 4,113 | 47.1 | 52.41 | 56.62 | 4,863 |
| Ready to play | 0.63 | 1.52 | 1.83 | 1,863 | 68.78 | 71.11 | 74.62 | 2,158 |
| Poster | 3.39 | 6.56 | 7.32 | 238,185 | 46.68 | 52.94 | 54.12 | 54,917 |

| | Unit | Crabaret | Jellyfin in HomeDroid |
| --- | --- | ---: | ---: |
| Memory, app closed | MB | 70.4 | 375.9 |
| Memory after the requests | MB | 73.5 | 387.6 |
| Memory with 10 simulated viewers | MB | 82.0 | 391.9 |
| Processor when idle | % of one core | 0.19 | 0.48 |
| Processor time per request | ms | 0.56 | 97.62 |
| One viewer, as fast as possible | MB/s | 311.8 | 103.9 |
| One viewer: first byte after | ms | 4.0 | 109.3 |
| One viewer: processor time per GB | s | 3.14 | 26.44 |
| 10 simulated viewers: slowest first byte | ms | 14.6 | 163.6 |
| 10 simulated viewers: furthest behind | s | 0.00 | 0.14 |
| 10 simulated viewers: processor time per GB | s | 8.06 | 45.25 |
| Processes |  | 2 | 5 |
| App size | MB | 11.6 | 52.3 |
| Battery temperature at the end | °C | 34.0 | 35.0 |

Memory by program: Crabaret: `com.crabaret.hub` 65.5 MB, `libmedia_server.so` 4.9 MB; Jellyfin: `libcaddy.so` 35.2 MB, `libsshd.so` 5.1 MB, `libproot.so` 1.3 MB, `jellyfin` 284.7 MB, `dev.homedroid` 53.9 MB.

#### Raw data: Galaxy A20e
Measured 2026-12-25 02:31 (Crabaret) and 2026-12-25 02:26 (Jellyfin). Times in milliseconds.

| Request | Crabaret: middle | 95 of 100 | slowest | bytes | Jellyfin: middle | 95 of 100 | slowest | bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Server information | 0.9 | 1.31 | 1.46 | 206 | 29.58 | 57.79 | 59.28 | 209 |
| Libraries | 0.9 | 1.34 | 1.5 | 1,163 | 143.47 | 170.56 | 171.02 | 1,360 |
| Home: continue watching | 0.5 | 0.73 | 0.84 | 685 | 154.47 | 193.38 | 196.07 | 48 |
| Home: newest | 0.88 | 1.12 | 1.45 | 4,219 | 110.91 | 118.66 | 145.18 | 10,452 |
| List of 10 films | 1.88 | 2.1 | 3.54 | 6,308 | 164.1 | 191.79 | 193.54 | 8,771 |
| Search | 1.57 | 1.82 | 3.06 | 4,362 | 195.78 | 197.56 | 220.2 | 8,843 |
| One film | 1.26 | 1.51 | 1.77 | 4,080 | 108.31 | 144.81 | 148.87 | 4,863 |
| Ready to play | 1.16 | 1.5 | 2.0 | 1,870 | 94.5 | 129.16 | 130.11 | 2,158 |
| Poster | 5.04 | 7.83 | 9.96 | 238,185 | 90.26 | 98.45 | 100.58 | 54,917 |

| | Unit | Crabaret | Jellyfin in HomeDroid |
| --- | --- | ---: | ---: |
| Memory, app closed | MB | 85.5 | 375.1 |
| Memory after the requests | MB | 86.7 | 374.0 |
| Memory with 10 simulated viewers | MB | 96.8 | 376.8 |
| Processor when idle | % of one core | 0.0 | 0.19 |
| Processor time per request | ms | 1.18 | 138.13 |
| One viewer, as fast as possible | MB/s | 200.3 | 41.6 |
| One viewer: first byte after | ms | 4.4 | 423.2 |
| One viewer: processor time per GB | s | 6.49 | 58.88 |
| 10 simulated viewers: slowest first byte | ms | 65.3 | 388.0 |
| 10 simulated viewers: furthest behind | s | 0.01 | 0.33 |
| 10 simulated viewers: processor time per GB | s | 14.43 | 86.54 |
| Processes |  | 2 | 8 |
| App size | MB | 11.6 | 52.3 |
| Battery temperature at the end | °C | 33.2 | 32.3 |

Memory by program: Crabaret: `com.crabaret.hub` 81.5 MB, `libmedia_server.so` 3.8 MB; Jellyfin: `setsid` 2.4 MB, `libsshd.so` 6.5 MB, `libcaddy.so` 33.0 MB, `libproot.so` 1.1 MB, `jellyfin` 290.3 MB, `dev.homedroid` 41.8 MB.

## Everything that is better or different
"Fixed" means that the code with the fault came from Jellyfin's web app, in the version Crabaret started from. It was tested with Crabaret's server. Whether people with a Jellyfin server run into it as often was not tested, so do not say how often it happens there.

### 1. The server runs on a phone, as an ordinary app
Jellyfin's server runs on .NET, for which Microsoft offers no web server package for Android. Running it on a phone takes a Linux environment inside Android. The free app HomeDroid does this well: it installs Jellyfin for you, about 420 MB by its own figure. Crabaret Server is one app of about 12 MB: install, choose folders, create a user.
- Your films stay where they are on the phone. You point to folders.
- It can start by itself when the phone starts, and run only while charging.
- If you forget a password, the phone app can set a new one.

### 2. It is very light
The server is new, written in Rust. It is one small program without a runtime such as .NET. See the benchmarks above.

### 3. It plays DASH and HLS films from your library
Put a film that is already cut into pieces (`.mpd` or `.m3u8`) in its own folder and it appears like any other. Jellyfin's libraries do not list these file types as videos. Nothing is converted, so the phone does almost no work, and each viewer gets the quality their connection manages.

### 4. It uses the phone's own video chip
When a player cannot play a film, the phone converts it while you watch, with Android's built-in converter. Jellyfin supports seven kinds of hardware converter; Android's is not among them. (HomeDroid adds it from outside: its Jellyfin can write video with the phone's chip, while reading it is done by the processor, according to its guide. So do not say that Jellyfin cannot use a phone's chip at all.) On the Galaxy A20e:
- starts in 5 to 7 seconds
- converts 2.8 times faster than you watch
- up to 720p, for one viewer at a time

AV1 films work too on phones that have no chip for AV1, if Android on them can read it. On the Galaxy S20 FE an AV1 film with Dolby Digital Plus sound started after 2 seconds and was converted three times faster than you watch. The A20e cannot read AV1 at all.

It can also prepare smaller versions in advance, while the phone is charging.

On a computer or in a container it is different (from 0.5.4). Jellyfin ships its own FFmpeg and converts picture and sound. Crabaret brings a small FFmpeg with its Docker image and its Windows and Linux packages (from 0.6.3; before, an administrator adds it), about 2.5 MB more to download. It converts the **sound**, to stereo AAC, for up to three viewers, and from 0.7.1 the **picture** too, with x264: H.264 and HEVC films to 720p, 480p or 360p, one viewer at a time for each 8 processor threads, and what is converted is kept (see `modules.md`). Jellyfin converts many more kinds of film, uses the computer's video chip, maps HDR and draws subtitles into the picture; Crabaret does none of these. Up to 0.7.0 the FFmpeg of the packages had no x264 and converted only sound. It was tried in Chromium and Firefox on one Linux laptop, with test films of our own.

### 5. It looks after the phone
- It pauses when the phone gets too hot (45 °C, unless you choose another limit or none) or the battery is nearly empty (8%), and goes on when it is safe again.
- Preparing films in advance happens only while charging and 5 °C below the heat limit you chose (40 °C as installed), one film at a time, within a space limit you choose.
- A Monitor page shows data sent, processor, memory, battery and heat, storage, and recent activity.

### 6. Playing films
- **Fixed: films that never start no longer lock the app.** Before, the loading screen covered everything, and Back and Home did nothing. Now leaving always closes it. A start that shows no progress is tried once more and then ends with a message.
- **A small starting card instead of a full loading screen.** Jellyfin covers the whole window with a picture and a spinner, with no button to leave. Crabaret keeps the page visible and shows a small card with the title and a Cancel button. Escape works too. After 8 seconds it says that it takes longer than usual.
- **Fixed: resumed films that often never began.** A part of the player broke when the web app was built. In the test, 6 of 6 resumed films got stuck before, and none after.
- **Fixed: a failed start no longer forgets where you were** in the film.
- A film that keeps failing is tried twice more, and then you are told.
- One message with the real reason when a film cannot be played, instead of a general one.
- A quality menu, with Auto as the default, for films in several sizes.
- Text subtitles inside MKV and MP4 files are taken out once and kept. All languages come in one go.

**It remembers the audio and subtitles you chose** (from 0.3.2)
- A film or episode opens with the audio and subtitles you last chose for it, also when that was "subtitles off". It is kept per person on the server, so it is the same on the phone and in the browser.
- The next episode carries the choice on by language and kind (forced, external), not by track number, because the order often differs. What you once chose for that very episode wins. When an episode lacks the language it plays as usual, and the one after it goes back to your choice.
- When the file is replaced, the track is found again by language and kind, not by its number.
- Only a choice made by a person counts. A track that was picked automatically is not kept, so a new preferred language works everywhere at once. Jellyfin keeps the track number of whatever was playing, picked by a person or not.
- Two switches, "Remember audio" and "Remember subtitles", in the settings of both apps. They are on at first. Off means neither used nor saved. What was kept before comes back when they are turned on again.
- If a browser cannot play the remembered audio because it is not the first, it says so and asks you to choose the first one, instead of playing another language without a word. Where the server can convert the sound (the phone app, or a computer with the converter), it converts the chosen one instead. The choice stays for devices that can play it. A sound carried over from the episode before is only a wish: if the browser cannot play it, the episode starts with one it can.

How other apps fit in, for developers:
- A media source from this server has a field of its own, `TrackChoices`: `{"Audio":{"Index":2,"Carried":false},"Subtitle":{"Index":-1,"Carried":false}}`, or `{}` when nothing is kept. Index -1 means subtitles off, and `Carried` that it came from the episode before. `DefaultAudioStreamIndex` and `DefaultSubtitleStreamIndex` follow it, so apps made for Jellyfin begin with the right tracks without knowing the field.
- An app that sends `TrackChoices` in its reports (even `{}`) says itself what the person chose, and nothing else counts.
- For apps that do not send it, the rule is: a track number that changes between two reports of the same playing is a choice. The number in the first report is not, nor one after stopping and starting again. So changes made inside such an app are kept, but a track picked before the film starts is not.
- On a Jellyfin server our Android app follows what that server gives as the default tracks, and names a track in its reports only when a person chose it or it was carried on. Remembered picture subtitles are not started there, because Jellyfin does not say whether a person chose them. This part has unit tests but was not tried with a real Jellyfin server.

### 7. A new look
- **A home page that fills up:** favourites, new titles, the rest of each library, rows by genre, and "Because you watched"
- Large artwork on the home page, a sidebar, and redesigned film pages, search and player
- Dark from the start. Light and automatic can be chosen.
- Hearts are outlined, and turn red and filled when something is a favourite. Before, they were filled in both states in the player, cards and lists.
- Better margins on phones, and room between text and the edge of text fields
- A name and logo of its own

### 8. Settings and users
- **One Settings.** Jellyfin has separate places for your own settings and for managing the server. Here they are one list, and the phone app opens the same one.
- Shorter settings pages for the server: General, Users, Libraries, Converting films
- **Profile pictures**, as in Jellyfin: you set your own, and an administrator anybody's. Differences: up to 5 MB, JPEG, PNG, WebP or GIF, and the picture is kept and sent as it came, without being made smaller.
- Administrators can set their own password without typing the old one.
- **The username is separate from the name others see.** In Jellyfin one name does both jobs, so the name shown on the screen is also half of the sign-in. In Crabaret a user has a username, a display name, a password and, if they like, an email address. Only the username signs in. Two people may show the same name. People change their own display name; only administrators change usernames.
- **New people can sign up on their own, if an administrator allows it.** It is off at first, never makes an administrator, and does not work before there is one. Creating the first administrator from another device is off too, so that a stranger on the Wi-Fi cannot take over a new server.
- **New accounts wait for an administrator.** This is on by itself when sign-up is turned on. The administrator approves somebody and chooses their folders in one step, in the browser or in the phone app. Jellyfin has no sign-up of its own.
- **Folders per person**, as in Jellyfin: all folders, or a list. It counts at once, also for a film that is playing. The first screen of the phone app says when people wait.
- Your Movie Database key is hidden, and the server never sends it back to a screen. On a phone it is saved encrypted, with the help of Android's Keystore. On a computer it is in a file that only its owner can read, but not encrypted.
- Posters and descriptions from The Movie Database use your own key. Names, pictures and `.nfo` files beside your films always win.
- **Identify**, as in Jellyfin: when a film or series got the wrong details, an administrator searches by name, year, TMDb number or IMDb number and picks the right one. The choice stays after scans and restarts. Differences: the pictures in the results come through your own server, so the browser asks nothing of The Movie Database. The page also says what stays because it comes from your own files, and why a search failed.
- **It says when there is a newer version** (from 0.3.0). Once a day the server asks GitHub for one small file, and sends nothing about itself. Administrators see it in Settings, General. In the phone app a button downloads and installs it: the app checks that the file is the right one and signed with the same key, and Android asks before installing. The daily look can be turned off. Tested on a laptop, not yet on a phone.
- **Licences in About**, in the web app and in the phone app: every library and typeface inside, with its licence.
- **Every password field has an eye** that shows what you type, in the web app and in the phone app.

### 9. A native Android app for watching (early version)
Written for Android, with the same look. It plays films with the phone's own player and tells the server what the phone can play, so fewer films need converting. It has the same single Settings list, light and dark, and is about 2.5 MB. Usernames, the hidden key and the starting card with Cancel are in it too. A film that will not start ends in a message after a minute at most, and your place in it is kept.

From 0.3.1, a wide film opens sideways and a tall one upright, and a button turns the picture by hand. The player says at what time the film ends, and a tap on the length shows the time left. Films, episodes, seasons and whole series can be marked as watched, and administrators can identify films and series in the app. Tested on a Galaxy A20e.

## How many people can watch at once?
Measured on the Galaxy A20e, all viewers on one 2.4 GHz Wi-Fi with a DASH film:
- 12 at 360p, or 4 at 720p, without waiting
- 4 at 1080p was too much

The Wi-Fi was the limit. The phone alone could send about 550 Mbit/s.

## What Jellyfin still does better
Say this in the video. It is fair, and commenters will ask.
- Music, photos, books, live TV, collections and playlists
- Plugins, and watching together
- Converting the picture to more than 720p, 10-bit films with the phone's chip, HDR films with their colours mapped, and several pictures at once on a phone or a small computer
- Keeping more than two sound channels when it converts
- Picture subtitles (from Blu-ray and DVD) and styled subtitles
- Other limits per user, such as age ratings and hours of the day
- HTTPS and access from outside your home
- Apps for TVs, iPhones and many other devices, and years of testing

## Still pending
Being worked on now:
- The native Android app: downloads, casting and a layout for tablets and TVs are missing

Planned:
- Converting 10-bit and HDR films
- Picture subtitles, and the look of styled subtitles
- HTTPS, then an installable web app for iPhones and computers
- Backup, and moving to another phone
- Permission from The Movie Database for a built-in key, so that nobody has to get their own
- Website at crabaret.com, with a way to support the project
- Publishing the code and the apps. The licence is decided: GNU GPL version 2 or later for the code, and version 3 for the finished apps, because they contain Apache 2.0 parts. The list of parts and their licences is inside the server's app, the web app and the packages for computers.

Buttons that can be seen but do not work yet. They stay visible as a reminder. All of them are in the "more" menu of a film, series, season or episode. Each one was pressed in a browser on 25 December 2026.

| Button | What happens now |
| --- | --- |
| Edit metadata | A form with empty fields opens, and loading never ends. Nothing can be saved |
| Edit images | A window opens and loading never ends. The present pictures are not listed |
| Edit subtitles | The window opens. Searching for subtitles never ends |
| Add to collection | The form opens. OK makes nothing, and loading never ends |
| Add to playlist | The form opens. Add makes nothing and says nothing |
| Refresh metadata | Only looks for new and changed files, whatever is chosen. "Replace all metadata" replaces nothing |

These do work: Play, Shuffle, Download, Download All, Copy Stream URL, Identify and Media Info. Delete is not in the menu, because the server refuses to delete any film.

Still to be tested:
- The Huawei Mate 9, long films, and a phone running for days
- Battery use

Ideas, not decided:
- Running other small servers on the phone too. That would be something like HomeDroid, but built for native speed. It does not exist, so do not promise it.
- Pictures taken from your own videos when no artwork is found
- Music and photos
- Paid help with setting up

## Do not claim yet
- "Uses less power" or "saves battery": not measured.
- "Works on any old phone": tested on two Galaxy phones. It needs Android 8 or newer.
- "Safe to leave plugged in for years": not tested.
- "Faster than Jellyfin" in general. What was measured: Jellyfin in HomeDroid on two phones, and starting time and memory on a laptop. Say it that way.

## Before you record
- **Repeat the test.** The saved files hold one full run for each server and phone. Do three for each, and use the middle result.
- **Use the same films on both servers.** This time they differed, as described under "How to read it".
- **Update HomeDroid first.** The test used 1.2.0. Version 2.0.2 was already out on 24 December. They may be faster or slower.
- **Say "simulated viewers"** for the test with 10 viewers. They ran on the phone itself, without Wi-Fi.
- After a new test, change the numbers in this file, and the version and date beside them.

## Questions people may ask
**What happened when you ran Crabaret inside HomeDroid?**
It has not been tried. HomeDroid 1.2.0, the version in the tests, cannot load ready-made images (Docker images). Version 2.1.0, from 25 December 2026, says that it can. Crabaret would need an image for ARM phones, which has not been built yet. It is not needed either: Crabaret Server is an app of its own. In the tests, only Jellyfin ran inside HomeDroid.

**Which Jellyfin apps have been connected to Crabaret?**
- **Jellyfin for Android**, on the Galaxy A20e, on 23 December. It found the server by itself, signed in, and played a film through MX Player. After that, Google Play kept the app closed until it was updated, so DASH films and later server versions were not tested in it.
- No others so far: not Findroid, Swiftfin, or the apps for TVs. Say "made to work with apps for Jellyfin, tested with Jellyfin for Android".
- Our own web app (in Chrome and Firefox) and our own Android app work with it, but these are not Jellyfin's apps.

**What is a real example of you guiding Claude?**
The best one for the video, because it can be shown:
- **Films that locked the whole app.** You noticed that an episode stayed on its picture with a spinner, that Back and Home changed the address but nothing else, and that only a full reload helped. Claude then reproduced it with a test film: stuck 6 times out of 6 on the A20e. The cause was a broken part of the video player in our web build. After the repair: 0 of 8. You then said that a cover without a way out is bad design in itself, and it became a small card with a Cancel button.

Others:
- You questioned a home page that showed 3 of 9 films. It now shows many more rows.
- You said that the name people see should not be used to sign in. Usernames and display names are now separate.
- You saw that the Movie Database key was readable on the screen. It is now hidden, and encrypted on phones.
- You asked for all background apps to be closed before each benchmark, which made the comparison fairer.
- You set a limit: never open your own films without permission. Faults were reproduced with test films instead.

## Good things to film
1. An old phone from a drawer, then the same phone serving a film to a laptop.
2. The start: tap Start and the web page opens at once.
3. Four screens playing the same DASH film at 720p from one phone.
4. A film the browser cannot play, starting after a few seconds, with the Monitor page showing the work.
5. The old and new home pages side by side.
6. Memory use of both servers in a system monitor.

Use films you may show, such as Big Buck Bunny or Sintel (Blender Foundation, free to use with credit). Posters come from The Movie Database: show its credit line, "This product uses the TMDB API but is not endorsed or certified by TMDB."

## Suggested order for the video
1. The problem: working phones thrown away, while a home server costs money.
2. The moment: a film playing from an old phone.
3. How: a small Rust server and the phone's own video chip.
4. The look, and the one Settings.
5. What it cannot do yet, and thanks to Jellyfin.
6. Where to get it, and how to help.
