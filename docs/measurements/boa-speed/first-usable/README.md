<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What holds a page up until it can be used

The tools and figures of [first-usable.md](../../../design/boa-swap/first-usable.md). Recordings and the output of `first_usable.py tasks` hold other people's addresses and scripts: keep them outside the repository.

| File | What it is |
| --- | --- |
| `probe.patch` | For `dev` at `dbeb78715c`, only to measure: the browser prints each task, script, picture, notch and answer (`FU=1`), turns the wheel by itself (`T_NOTCH=300`, milliseconds) and tries three changes: `T_SCROLL=1` scrolls without the script thread, `T_SPLIT=1` runs one script for each task (not quite: one task can still run one async, one in-order and one deferred script), `T_PARSE=50` lets the parser take a break after so many milliseconds |
| `count-functions.patch` | For the fork at `af9f2752`, only to measure: time and calls of each function, and of the built-ins it calls, written to the folder `OPCOUNT_DIR` |
| `first_usable.py` | Reads the lines of `probe.patch`: one row for each visit, or the tasks of one visit |
| `visits.tsv` | What it gave on 31 December 2026: seconds, three visits for each way. `told` is the wait as it was, `ran` the wait if the answer went at once (worked out); `late` counts notches that waited over 0.45 s. Ways: `plain`, `scroll`, `split`, `parse` (with `split`), `all` |
| `loops.js`, `loops.tsv` | The small loops: nanoseconds for one round, `nothing` not taken off, three runs of each engine |

```sh
cd docs/measurements/boa-speed
FU=1 T_NOTCH=300 python3 replay/counted_visit.py replay RECORDING https://SITE/ OUT/100-plain-1.json .../servoshell \
    --pref=dom_intersection_observer_enabled --pref=dom_web_animations_enabled --pref=dom_fontface_enabled
python3 first-usable/first_usable.py visits --question PART_OF_THE_SCRIPTS_ADDRESS OUT/*.json.log
python3 first-usable/first_usable.py tasks OUT/100-plain-1.json.log 0.3
node --jitless first-usable/loops.js
```

`counted_visit.py` keeps the browser's output beside its result, as `OUT/100-plain-1.json.log`. The visits here were cut after 25 s by a script around servoshell (`timeout -s KILL 25`). The program with `probe.patch` was built with a recorded profile, the one with `count-functions.patch` was not.
