#!/usr/bin/env bash

# Copyright (c) Preck.Dev
# Our Boa fork, topic intl-dates: what a small script prints before and after.
set -u
export RUSTUP_TOOLCHAIN=1.99.1
out=$JOB_RESULTS
rustup toolchain install 1.99.1 --profile minimal
git clone -q https://github.com/Preckster/boa "$RUNNER_TEMP/boa" && cd "$RUNNER_TEMP/boa" || exit 1
cat > "$RUNNER_TEMP/probe.js" <<'JS'
const t = { timeZone: "UTC" };
const at = new Date(Date.UTC(2022, 11, 24, 14, 6, 7, 89));
const show = (s, f) => { try { console.log(s, JSON.stringify(f())); } catch (e) { console.log(s, String(e)); } };
const f = (l, o, d = at) => new Intl.DateTimeFormat(l, { ...t, ...o }).format(d);
show("minute+second", () => f("en-US", { minute: "2-digit", second: "2-digit" }));
show("second", () => f("en-US", { second: "numeric" }));
show("toLocaleTimeString m:s", () => at.toLocaleTimeString("en-US", { timeZone: "UTC", minute: "2-digit", second: "2-digit" }));
show("weekday long numeric", () => f("en-US", { weekday: "long", year: "numeric", month: "numeric", day: "numeric" }));
show("weekday short long month", () => f("en-US", { weekday: "short", month: "long", day: "numeric" }));
show("dayPeriod", () => f("en-US", { hour: "numeric", dayPeriod: "short" }));
show("dayPeriod alone", () => f("en-US", { dayPeriod: "short" }));
show("timeStyle long", () => f("en-US", { timeStyle: "long" }));
show("offset +23", () => f("en-US", { timeZone: "+23:00", hour: "numeric" }));
show("h24 ext", () => f("en-US-u-hc-h23", { timeStyle: "short" }) + " / " + f("en-US-u-hc-h24", { timeStyle: "short" }));
show("ms", () => f("en", { hour: "numeric", minute: "numeric", second: "numeric", fractionalSecondDigits: 3 }, new Date(Date.UTC(2019, 7, 10, 1, 2, 3, 234))));
show("range", () => new Intl.DateTimeFormat("en-US", { ...t, month: "short", day: "numeric", year: "numeric" }).formatRange(Date.UTC(2019, 0, 3), Date.UTC(2019, 0, 5)));
show("resolved", () => new Intl.DateTimeFormat("en-US", t).resolvedOptions().month);

JS
for side in 86499678b:before fd619fe09561f2e51f61f45cb9aae086a4de259c:after; do
    git checkout -q "${side%:*}" || exit 1
    cargo build -q --locked --release -p boa_cli --no-default-features --features boa_engine/annex-b,boa_engine/intl_bundled 2> "$out/build-${side#*:}.log" || exit 1
    ./target/release/boa "$RUNNER_TEMP/probe.js" > "$out/probe-${side#*:}.txt" 2>&1
    echo "== ${side#*:}"; cat "$out/probe-${side#*:}.txt"
done
