#!/bin/sh
# Copyright (c) Preck.Dev
# #2939: the web platform tests in css/ with the change, what is unexpected again without it, and
# in part 1 the time of an update of a page of 20,000 rows before and after, with Edge beside it.
# Temporary.
set -u
out=${JOB_RESULTS:?}
part=${JOB_PART:?}
parts=${JOB_PARTS:?}
pages=$(mktemp -d)

page() { # name, class of the list
    cat > "$pages/$1.html" <<EOF
<!DOCTYPE html>
<style>
body { margin: 0; font: 16px sans-serif }
.row { height: 24px; white-space: nowrap; border-left: 300px solid #c60 }
.hidden .row { overflow: hidden }
#box { display: inline-block; width: 50px; background: teal }
</style>
<div id="list" class="$2"></div>
<script>
const list = document.getElementById("list");
for (let i = 0; i < 20000; i++) {
  const row = document.createElement("div");
  row.className = "row";
  row.textContent = "Row " + i + " of a long list ";
  list.appendChild(row);
}
const box = document.createElement("span");
box.id = "box";
box.textContent = "0";
list.children[3].appendChild(box);
let n = 0;
const step = () => {
  n++;
  if (n % 2) box.textContent = String(n % 1000); else box.style.width = (50 + n % 50) + "px";
  console.log("T2939 frame " + Math.round(performance.now() * 1000));
  if (n < 120) requestAnimationFrame(step); else window.close();
};
requestAnimationFrame(step);
</script>
EOF
}
page hidden hidden
page plain plain

# The median time from one frame to the next of the frames in a log.
gap() {
    python3 - "$1" <<'EOF'
import re, statistics, sys
at = [int(x) for x in re.findall(r"T2939 frame (\d+)", open(sys.argv[1], errors="replace").read())]
gaps = [(b - a) / 1000 for a, b in zip(at, at[1:])][10:]
print(len(at), "frames, median ms", round(statistics.median(gaps), 2) if gaps else "none")
EOF
}

build() {
    ./mach build --release --features spidermonkey > "$out/build-$1.log" 2>&1 ||
        { tail -40 "$out/build-$1.log"; exit 1; }
    cp target/release/servoshell "target/release/servoshell-$1"
}

wpt() { # name of the logs, then what to run
    name=$1
    shift
    ./mach test-wpt --release --log-raw "$pages/$name.raw" "$@" > "$pages/$name.txt" 2>&1
    echo "wpt $name: $?"
    # Only what was not expected is worth keeping.
    python3 - "$pages/$name.raw" > "$out/$name-unexpected.txt" <<'EOF'
import json, sys
count = 0
for line in open(sys.argv[1], errors="replace"):
    event = json.loads(line)
    if event.get("action") not in ("test_status", "test_end"):
        continue
    count += 1
    if "expected" in event and event["status"] not in event.get("known_intermittent", []):
        print(event["test"], "|", event.get("subtest", ""), "|", event["status"], "not", event["expected"])
print("results read:", count, file=sys.stderr)
EOF
    tail -20 "$pages/$name.txt"
    wc -l < "$out/$name-unexpected.txt"
}

build after
git apply -R etc/job/change.patch || exit 1
build before

if [ "$part" = 1 ]; then
    edge=$(command -v microsoft-edge || command -v microsoft-edge-stable)
    [ -n "$edge" ] && "$edge" --version
    for round in 1 2 3; do
        for p in hidden plain; do
            for v in before after; do
                timeout 300 "target/release/servoshell-$v" --headless "file://$pages/$p.html" \
                    > "$pages/run.log" 2>&1
                echo "$v $p $round: $(gap "$pages/run.log")" | tee -a "$out/times.txt"
            done
            [ -n "$edge" ] || continue
            timeout 60 "$edge" --headless=new --disable-gpu --enable-logging=stderr --log-level=0 \
                --user-data-dir="$(mktemp -d)" "file://$pages/$p.html" > "$pages/run.log" 2>&1
            echo "edge $p $round: $(gap "$pages/run.log")" | tee -a "$out/times.txt"
        done
    done
fi

# The change is in again for the whole of css/.
git apply etc/job/change.patch || exit 1
cp target/release/servoshell-after target/release/servoshell
wpt after --total-chunks "$parts" --this-chunk "$part" css

# What was unexpected, once more without the change.
cut -d' ' -f1 "$out/after-unexpected.txt" | sort -u > "$pages/again"
if [ -s "$pages/again" ]; then
    cp target/release/servoshell-before target/release/servoshell
    # shellcheck disable=SC2046
    wpt before $(sed 's,^/,tests/wpt/tests/,' "$pages/again")
fi
