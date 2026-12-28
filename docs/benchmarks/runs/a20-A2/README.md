# Part A2: an old phone as the server

Galaxy A20e (SM-A202K, 3 GB of memory), 27 December 2026. Crabaret Server 0.4.2 and Jellyfin 10.11.11 in HomeDroid 1.2.0, 6 counted runs each, taking turns, without screen recording. The same two films in both. How it was done: [plan](../../plan.md).

Middle of the 6 runs, with the lowest and highest:

| | Crabaret | Jellyfin in HomeDroid |
| --- | ---: | ---: |
| From start until the library can be used | 2.3 s (1.8 to 2.8) | 72.0 s (70.1 to 73.7) |
| First answer of any kind | 2.2 s (1.7 to 2.4) | 8.5 s (7.4 to 8.8) |
| Processor time used by the start | 1.6 s (1.1 to 1.9) | 174.9 s (173.3 to 177.8) |
| Memory with the app open | 128 MB (124 to 132) | 321 MB (317 to 327) |
| Memory at rest | 129 MB (126 to 132) | 308 MB (290 to 318) |
| Processor at rest, share of one core | 0.21 % (0.17 to 0.33) | 0.38 % (0.33 to 0.42) |

## How to read this
- **The start is mostly not Jellyfin's library work.** At every start Jellyfin asks FFmpeg what it can do. Inside HomeDroid's Linux layer this takes long on this phone. On a computer Jellyfin starts much faster, so this says something about Jellyfin in HomeDroid on an old phone, not about Jellyfin everywhere.
- The clock began when Crabaret's app was opened, which starts its server by itself, and when "Start server" was pressed in HomeDroid, whose app was already open.
- Memory counts everything that belongs to the app: for Crabaret also its screen (a web page), for HomeDroid also its web server and remote access.
- At rest both use almost no processor.
- Other apps on the phone stayed open. Two runs were repeated because such apps were busy; they are here as `spoiled` and are not counted.
- Jellyfin can do more than Crabaret (music, live TV, plugins and more).
