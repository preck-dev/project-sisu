#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Small scripts with the times of Boa (fork, preck-0.22) and of the SpiderMonkey shell.
set -u
out="$JOB_RESULTS"
git clone -q https://github.com/Preckster/boa "$HOME/boa" && cd "$HOME/boa" || exit 1
git log -1 --oneline
cat > scripts.js <<'EOF'
function time(name, f) {
    let best = Infinity, result;
    for (let round = 0; round < 5; round++) {
        const start = Date.now();
        result = f();
        best = Math.min(best, Date.now() - start);
    }
    console.log(name + " " + best + " ms " + result);
}
// Many short-lived objects beside a tree that stays: what a page that renders does.
const kept = [];
for (let i = 0; i < 200000; i++) kept.push({ id: i, props: { name: "n" + i }, children: [] });
time("churn", () => {
    let sum = 0;
    for (let i = 0; i < 600000; i++) {
        const node = { key: i, props: { index: i, list: [i, i + 1] }, ref: null };
        sum = (sum + node.props.list[1]) | 0;
    }
    return sum;
});
// Large strings and arrays made again and again.
time("blocks", () => {
    let sum = 0;
    for (let i = 0; i < 40; i++) {
        const text = "abcdefgh".repeat(1 << 18);
        const bytes = new Uint8Array(1 << 22);
        for (let k = 0; k < text.length; k += 4096) bytes[k] = text.charCodeAt(k);
        sum += bytes[4096] + text.length;
    }
    return sum;
});
// A hash over the characters of a text.
const source = "The quick brown fox jumps over the lazy dog. ".repeat(4000);
time("hash", () => {
    let h = 0;
    for (let round = 0; round < 5; round++)
        for (let i = 0; i < source.length; i++) h = Math.imul(h ^ source.charCodeAt(i), 0x5bd1e995);
    return h >>> 0;
});
// A decoder: each character is looked up in a Map and the results are pushed.
const table = new Map();
for (let i = 0; i < 64; i++) table.set(String.fromCharCode(48 + i), i);
const coded = Array.from({ length: 300000 }, (_, i) => String.fromCharCode(48 + (i * 7) % 64)).join("");
time("decoder", () => {
    const parts = [];
    let value = 0, place = 1;
    for (let i = 0; i < coded.length;) {
        const digit = table.get(coded[i++]) || 0;
        if (digit < 32) {
            value += place * digit;
            parts.push(String.fromCharCode(value & 255));
            value = 0;
            place = 1;
        } else {
            value += place * (digit % 32 + 32);
            place *= 32;
        }
    }
    return parts.length;
});
EOF
cargo build --release -p boa_cli >"$out/build.log" 2>&1 || { tail -60 "$out/build.log"; exit 1; }
curl -fsSL -o js.zip https://ftp.mozilla.org/pub/firefox/nightly/latest-mozilla-central/jsshell-linux-x86_64.zip && unzip -q -o js.zip -d jsshell || exit 1
{
    echo "== Boa"; target/release/boa scripts.js
    echo "== SpiderMonkey"; LD_LIBRARY_PATH=jsshell jsshell/js scripts.js
} 2>&1 | tee "$out/times.txt"
