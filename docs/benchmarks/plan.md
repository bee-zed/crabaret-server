# Benchmark plan: Crabaret and Jellyfin

Written on 25 December 2026. No counted run has been done yet; the trial runs have started. The older results (one run each) stay in `../crabaret-and-jellyfin.md` until the new ones replace them.

## What we want to know
1. How much memory and processor time does each server need when nobody uses it, and when people do?
2. How fast does it start, answer and begin a film?
3. How many people can watch at once, over real Wi-Fi?
4. Does HomeDroid 2.1.0 change the result compared with 1.2.0?
5. How do they compare on a laptop, where Jellyfin does not need HomeDroid?

## Order
| Part | Where | What | Full runs |
| --- | --- | --- | --- |
| A | S20 FE | Crabaret, and Jellyfin in HomeDroid **1.2.0** | 12 each: 6 without and 6 with screen recording |
| A2 | Galaxy A20e as the server | Start and memory at rest only: Crabaret, and Jellyfin in HomeDroid **1.2.0** | 6 each, without recording |
| B | S20 FE | Then HomeDroid is updated to **2.1.0**, and the same again | 12 each |
| C | Laptop | Crabaret and the released Jellyfin, both directly on the laptop | 12 each |

- Crabaret is measured again in part B although it did not change. If its numbers move, something else changed (heat, Wi-Fi), and we know not to blame HomeDroid.
- The two servers take turns: Crabaret, Jellyfin, Crabaret, Jellyfin. So do runs with and without recording. Heat or a busy moment then does not hit only one of them.
- Only one server runs at a time. The other is fully stopped.
- Jellyfin itself keeps the same version in A and B. Otherwise we could not tell which update made the difference. HomeDroid 1.2.0 has Jellyfin 10.11.11.

## Devices
| Device | Role |
| --- | --- |
| Galaxy S20 FE | Server in parts A and B. Also a client in one test |
| Galaxy A20e | Client, in the 2.4 GHz sitting only: it cannot use 5 GHz. Server in part A2 |
| Laptop | Several clients at once, in separate browser windows. Server in part C |

All clients use the server's address on the network (such as `192.168.1.20`), never `localhost`. The one exception is test 4, which says so.

## Two kinds of Wi-Fi
The A20e cannot see 5 GHz networks. So each part has two sittings, and the Wi-Fi is changed only between them:

| Sitting | Wi-Fi | Devices | Tests | Runs for each server |
| --- | --- | --- | --- | --- |
| 1 | 5 GHz | S20 FE (server) and laptop | 1 to 5, and 7 | 12: 6 without and 6 with recording |
| 2 | 2.4 GHz | S20 FE (server), A20e and laptop | 6 | 12: 6 without and 6 with recording |

Results from the two kinds of Wi-Fi are never mixed or compared with each other. Both servers are always tested on the same one. If the Wi-Fi comes from a router that offers both at the same time under one network, all three devices can stay connected and nothing has to be changed between sittings.

## Part A2: the A20e as the server
This shows what an old, cheap phone can do. It is a smaller test:
- 6 runs for each server, taking turns, all on HomeDroid 1.2.0 and before HomeDroid is updated anywhere.
- In each run: 60 seconds with no server (the baseline), the start until a signed-in question gets the right answer, then 2 minutes at rest. Only the start time, memory and processor use are measured.
- Films are not played, so the kind of Wi-Fi matters little. It is done on 2.4 GHz, the only one the A20e has.
- Other work on the A20e stays open and is not closed by the test. It is therefore part of the baseline, for both servers alike, and this is said beside the results.
- The results stand on their own. They are not mixed with those of the S20 FE.

## The films
Free films by the Blender Foundation, the same files for both servers:
- **Big Buck Bunny**, 1080p, 10 min 35 s, about 3.5 Mbit/s: here already
- **Caminandes: Gran Dillama** and **Tears of Steel** (1080p): downloading
- **Big Buck Bunny in several qualities** (DASH): here already
- **Big Buck Bunny in a format the browser cannot play**, so that the server has to convert it

Credit for the video: "© Blender Foundation", with the film's name and its licence. The website's credits page has the exact lines.

A few films say little about a big collection. For one extra test, both servers get 200 entries that are copies of one short clip under different names. This is said wherever the result is shown.

**Your own films are not used, opened or shown.** Your Crabaret on the S20 FE holds your library, so the tests use a second copy of the app, "Crabaret Bench", with its own settings and only the free films. Your app is stopped during the tests and started again afterwards. This also keeps your library out of the recordings.

## Keeping other programs out of the results
Before each run:
1. Close all background apps. Do Not Disturb stays as the owner has it, so that no call is missed: a run disturbed by a call is done again. Android does not let a test pause app updates and syncing, so a run in which they take part is done again.
2. Wait until the phone is below 35 °C and quiet: total processor use under 6% on average for 30 seconds, with no second above 25%, where 100% is all cores together. In a trial the S20 FE used 3.9% with no server running (the middle of 15 minutes), with short peaks, so a stricter rule would never be met. The exact temperature is set in the trial runs, because a charging phone is always somewhat warm, and it stays the same for all counted runs.
3. Measure the phone for 60 seconds **with no server running**. This is the baseline.

During each run, the processor time and memory of every program is written down each second. If anything other than the server, the player, the recorder and Android itself uses more than 5% of the processor for over 5 seconds, the run is marked spoiled and done again. Spoiled runs are kept in the raw data and counted openly.

The phone may also lower the speed of its processor when it is warm: while charging at about 42 °C, the S20 FE held its fast cores at 1.75 GHz instead of 2.4 to 2.8. So this limit is written down before and after each run, and a counted run waits until the phone reports no heat problem.

The charger stays connected with the battery above 50% in all runs, so that the phone does not slow down to save power. Battery use is the separate test 8.

## The tests in each run
| | Test | What is measured |
| --- | --- | --- |
| 1 | Start | Seconds until the server answers |
| 2 | At rest, 2 minutes | Memory and processor use: the server alone, and the whole phone minus the baseline |
| 3 | Pages over Wi-Fi, from the laptop | Time for home, list, search, one film and poster: usual, slow (95 of 100 are faster) and slowest |
| 4 | The same pages, asked on the phone itself | The server's own speed, without Wi-Fi. This one uses `localhost`, to compare with the older results |
| 5 | One real film in a browser | Seconds from pressing play to a moving picture; the same after jumping to the middle |
| 6 | Three real devices at once | S20 FE, A20e and laptop play together: start time, pauses, lost pictures, server memory and processor |
| 7 | More and more viewers | 1, 2, 4, then 8 browser windows on the laptop, until a film pauses |

Once for each server and version, not in every run:

| | Test | What is measured |
| --- | --- | --- |
| 8 | Battery, 30 minutes at rest and 30 minutes serving one film, charger off | Battery current, compared with the phone without a server |
| 9 | Converting while watching | Time to start, speed and heat. One viewer, because Crabaret converts one film at a time |
| 10 | 200 entries | Time to list and search, and memory |

## Limits to be honest about
- **Wi-Fi may be the limit before the server is.** On 2.4 GHz the links were 72 to 96 Mbit/s, and a film from phone to laptop goes through the air twice, so well under half of that is left. That is enough for the two devices that play over the air in test 6. Test 7 is done on 5 GHz for this reason. In both sittings the Wi-Fi speed is measured first, without any media server. If both servers stop at that speed, the honest result is "both filled the Wi-Fi".
- **The server phone as its own client** uses its network address, but its data never goes through the air. It adds work for the phone. It does not test Wi-Fi.
- **Eight browser windows on one laptop** are eight real players, but one Wi-Fi connection, and the laptop may tire first. Its processor use is written down too.
- Both servers are used with their own web app, as real people would. The page tests (3 and 4) use the same small program for both.
- HomeDroid does more than serve films. Its own share of the memory is shown separately.

## Screen recording
- **Phones:** Android's built-in recorder, at 720p and 8 Mbit/s. It stops itself after 3 minutes, so a run is recorded in parts. It has no sound.
- **Laptop:** the browser windows, and a results page that shows the current test, both servers' memory and processor use, and the numbers as they arrive.
- Recording costs memory and processor time on the phone. That is why 6 of the 12 runs are without it. **The published numbers come from the runs without recording.** The runs with recording show how much it costs, and give you pictures.
- Only the free films and the test user are on screen. Notifications are off.
- To save space (14 GB is free on the laptop, about 4 GB on the S20 FE), only tests 1, 3, 5, 6 and 7 are recorded, and each video moves from the phone to the laptop straight away.

**Separate recordings in full quality, for the video.** The recordings of the counted runs are only 720p, to disturb the phone less. So these are made on their own, after the counted runs of parts A and A2 and before HomeDroid is updated:
- At the phone's full screen size and 20 Mbit/s. No numbers are taken from them, and they are labelled "not a measured run".
- First the start of each server, from tapping the app until its home page is usable, **uncut**. Then memory at rest, opening the pages, starting a film, and three devices playing from one phone.
- Each one stays under 3 minutes, the recorder's limit, so that nothing has to be joined. If a start takes longer, the next part follows at once and the cut is named.
- Kept in `~/.local/share/jellyfin-dev/bench/videos/full-quality/`.

Useful shots for your video: both servers starting side by side, the memory of each at rest, three devices playing from one phone, and the moment the first film pauses in test 7.

## Results
- For each number: the middle of the 6 runs, with the lowest and highest. Not the best run.
- If the two servers' ranges overlap, it is called "no clear difference".
- Raw data of every run: `docs/benchmarks/runs/`. Videos: `~/.local/share/jellyfin-dev/bench/videos/`, not in the repository.
- After each part, the tables in `docs/crabaret-and-jellyfin.md` are replaced, with date and versions.

## How long it takes
A run in sitting 1 is about 10 minutes, so 24 runs take about 4 hours. A run in sitting 2 is about 5 minutes, so 24 runs take about 2 hours. One part is therefore about 6 hours without spoiled runs. Tests 8 to 10 add about 3 hours, once. A sitting can be split, as long as both servers get the same number of runs each time.

## What is needed from you
1. **S20 FE on a wall charger, not on the laptop's USB port**, and not plugged in or out during the runs: in a trial, a change on the USB connection was followed by a restart of Android's debugging service, which stopped the measuring. The phone also has to be unlocked, with the screen set to stay on, and not used during the runs.
2. **HomeDroid opened and Jellyfin started once.** After that the runs can start it themselves, if the phone stays unlocked.
3. **A20e on a charger**, and not used during part A2.
4. **Nothing else running on the laptop, in all parts**, because it also plays the films. In a trial it was over 90% busy with other work while it played one film. A run now waits until the laptop is under 20% busy. Builds, tests, VS Code and Firefox were using most of its memory when this was written.
5. **The 5 GHz Wi-Fi** for sitting 1, with the S20 FE and the laptop on it, and the 2.4 GHz Wi-Fi for sitting 2, with all three devices. Wireless debugging may have to be turned on again after each change.

## Still to be built or fetched first
Done: "Crabaret Bench" on the S20 FE, and the test program for sitting 1. Still needed:
- One complete trial run for each server, not counted, to check that every number is really measured
- The program for sitting 2 (three devices), for part A2 and for the full-quality recordings
- "Crabaret Bench" and the free films on the A20e
- Tears of Steel, a film the browser cannot play, and the 200 entries
- A released Jellyfin for the laptop. The one here is a development build, which would be unfair to Jellyfin
