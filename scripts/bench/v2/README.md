# The benchmark program

Measures two media servers in the same way, for [the plan](../../../docs/benchmarks/plan.md). This is sitting 1: the server on a phone and the clients on the laptop. The same program does part C, with both servers on the laptop (`"device": "laptop"`).

| File | What it does |
| --- | --- |
| `run.py` | Does the runs, decides whether they count, writes the results |
| `device.py` | Starts, stops and asks the phone (with adb), or the laptop |
| `tool.rs` | Runs on the phone and the laptop: notes what every process uses each second, asks for pages, plays many viewers, measures the Wi-Fi |
| `viewers.mjs` | Real players: a separate Chromium for each viewer |
| `analyse.py` | Turns the notes into numbers, and finds programs that disturbed |
| `results.html`, `record-page.mjs` | The page with live numbers, and its recording for the video |

## Use
```sh
./build-tool.sh                                  # once: tool-linux and tool-arm64
cp settings.example.json ~/.local/share/jellyfin-dev/bench/v2/s20fe.json   # then put in the serial number and the address
export BENCH_PW=...                              # the test user's password on both servers; it is never written down
S=~/.local/share/jellyfin-dev/bench/v2/s20fe.json
OWN_USER=... OWN_PW=... ./run.py $S prepare --stop-own   # keeps the phone's settings; stops the owner's server, only if nobody watches
./run.py $S check                                # right servers, same films, nothing online
./run.py $S trial crabaret; ./run.py $S trial jellyfin --record    # not counted
# now set heat_at_most and the other limits in $S from what the trials showed: the first counted run fixes them
./run.py $S run A 4                              # the next 4 runs of part A; without a number all that are left
./run.py $S status A; ./run.py $S summary A
./run.py $S extra battery none 30                # also: battery crabaret|jellyfin, convert <server>, many <server>
./run.py $S restore                              # puts the settings back and starts the owner's server again
```
`run` can be stopped at any time, also by a power cut: it goes on with the next run that is missing. A run that was cut off is done again.

## What a run must have to count
- Exactly the server that is meant, with exactly the films that are meant, and no lookups online
- A cool and quiet phone before it, and a baseline without any server
- Every film sent as it is (`DirectPlay`), read from the server's own list of sessions
- No other program that takes more than `percent` of the whole processor (all cores together are 100) for more than `seconds` in a row
- Every number there. A missing one spoils the run

The summary names a better server only with 6 counted runs of each in that table, and compares the whole processor only when the baselines are alike.

Spoiled runs are kept as `...spoiled-1.json` and counted in the summary. The rules can be tuned during trials. The first counted run writes them to `frozen-rules.json`, and from then on the program refuses other rules, times or program files.

## How things are measured
- **Processor:** from the counters of every process, once a second, noted on the phone itself. Programs that end in between are counted through their parent. The pages inside an app are drawn by a process with its own user id: it is counted with the app.
  A part shorter than 5 s says `too short to measure`, because its samples hold the parts next to it too. For the pages, `cpu_ms_per_question` and `cpu_ms_per_question_network` are read directly and are right for any length.
- **Memory:** Android's PSS including what was pressed out to swap, only between the measured parts because asking for it is slow. `server_rss_mb` in each part is the simple count, which includes shared parts more than once.
- **Ready:** the first right answer to a signed-in question about the library. `first_answer_s` is the first answer of any kind.
- **A pause:** the picture stands still for more than `pause_ms` in total with nothing left to show (`starved_ms`). `stalled_ms` also holds moments when the laptop could not keep up.
