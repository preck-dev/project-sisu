#!/bin/sh
# Copyright (c) Preck.Dev
# The message boxes: build, tests, Clippy, the engine test and pictures of the screen.
set -u
export OUT="${OUT:-${JOB_RESULTS:?}}"
export JOB_RESULTS="$OUT"
export PATH="$PWD/.venv/bin:$PATH"
command -v xdotool >/dev/null && command -v import >/dev/null || sudo apt-get install -y xdotool imagemagick xvfb >"$OUT/apt.log" 2>&1
run() { name="$1"; shift; "$@" >"$OUT/$name.log" 2>&1; echo "$name: $?" | tee -a "$OUT/summary.txt"; grep -E "test result: F|FAILED|panicked|^error|^warning" -A6 "$OUT/$name.log" | head -40; }
run unit cargo test --locked -p preck-shell --lib
run nowindow cargo test --locked -p preck-shell --no-default-features --lib page_message
run broker cargo test --locked -p preck-broker --test embedder --test shown --test inventory
run engine xvfb-run -a cargo test --locked -p servo --test engine -- --test-threads=1 dialog
run clippy cargo clippy --locked -p preck-shell -p preck-broker --all-targets -- --deny warnings
run build cargo build --locked -p preck-shell
cat >"$OUT/drive.sh" <<'DRIVE'
name="$1"; shift
out="${JOB_RESULTS:?}"
python3 -m http.server 8736 --bind 127.0.0.1 --directory preck/shell/tests/pages >"$out/$name-server.log" 2>&1 &
server=$!
sleep 1
target/debug/preck-shell --no-profile "$@" http://127.0.0.1:8736/messages.html >"$out/$name.log" 2>&1 &
shell=$!
sleep 15
window=$(xdotool search --sync --onlyvisible --pid "$shell" | head -n 1)
xdotool windowfocus "$window"
if [ "$name" = private ]; then
    xdotool key ctrl+shift+n
    sleep 6
    window=$(xdotool search --onlyvisible --pid "$shell" | tail -n 1)
    xdotool windowfocus "$window"
    xdotool key ctrl+l
    xdotool type "127.0.0.1:8736/messages.html"
    xdotool key Return
    sleep 8
fi
shot() { sleep 3; import -window root "$out/$name-$1.png"; }
press() { xdotool mousemove --window "$window" "$1" "$2" click 1; }
press 400 300; shot 1-confirm
xdotool key Return; shot 2-answered
press 400 520; shot 3-prompt
xdotool type "Grace"; shot 4-typed
xdotool key Return; shot 5-said
press 400 300; xdotool key ctrl+l; shot 6-address
xdotool key ctrl+t; shot 7-new-tab
xdotool key ctrl+w; shot 8-back
kill "$shell" "$server" 2>/dev/null
wait "$shell" 2>/dev/null
DRIVE
for case in one software multiprocess private; do
    case $case in
        software) flags=--software ;;
        multiprocess) flags=--multiprocess ;;
        *) flags= ;;
    esac
    timeout 200 xvfb-run -a -s "-screen 0 1280x800x24" sh "$OUT/drive.sh" "$case" $flags
    echo "pictures $case: $?" | tee -a "$OUT/summary.txt"
done
cat "$OUT/summary.txt"
