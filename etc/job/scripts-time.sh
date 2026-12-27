#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Small scripts: Boa built as the browser has it (no "trace"), before and after the switch
# table, and the SpiderMonkey shell with and without its compilers.
set -u
export JOB_RESULTS="${JOB_RESULTS:-${OUT:-}}"
out=$JOB_RESULTS
scripts=$PWD/etc/job/scripts-time.js
work=${RUNNER_TEMP:-/tmp}/scripts-time
mkdir -p "$work" && cd "$work" || exit 1
git clone -q https://github.com/Preckster/boa && cd boa || exit 1
cat >"$work/run.rs" <<'EOF'
use boa_engine::{Context, JsValue, NativeFunction, Source, js_string};

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let text = std::fs::read(path).expect("readable");
    let mut context = Context::default();
    context
        .register_global_builtin_callable(
            js_string!("print"),
            1,
            NativeFunction::from_fn_ptr(|_, args, context| {
                let mut line = Vec::new();
                for arg in args {
                    line.push(arg.to_string(context)?.to_std_string_escaped());
                }
                println!("{}", line.join(" "));
                Ok(JsValue::undefined())
            }),
        )
        .expect("new name");
    context
        .eval(Source::from_bytes("var console = { log: print };"))
        .expect("runs");
    if let Err(error) = context.eval(Source::from_bytes(&text)) {
        println!("ERROR {error}");
        std::process::exit(1);
    }
}
EOF
for side in before:7d4a2199c0c6ce0bcc2fe4b00991d2c0842f60cd after:ed08f58458482b396ab5acc3883db26433c3aefa; do
    name=${side%:*}
    git checkout -qf "${side#*:}" || exit 1
    mkdir -p core/engine/examples && cp "$work/run.rs" core/engine/examples/preck_run.rs
    cargo build --release -p boa_engine --example preck_run --features annex-b,intl_bundled,xsum >"$out/$name.log" 2>&1 || { tail -40 "$out/$name.log"; exit 1; }
    cp target/release/examples/preck_run "$work/boa-$name"
done
curl -fsSL -o "$work/js.zip" https://ftp.mozilla.org/pub/firefox/nightly/latest-mozilla-central/jsshell-linux-x86_64.zip && unzip -q -o "$work/js.zip" -d "$work/jsshell" || exit 1
js() { LD_LIBRARY_PATH="$work/jsshell" "$work/jsshell/js" "$@"; }
status=0
{
    nproc; cat /proc/loadavg
    echo "== Boa before"; "$work/boa-before" "$scripts" || status=1
    echo "== Boa after"; "$work/boa-after" "$scripts" || status=1
    echo "== SpiderMonkey, interpreter only"; js --no-ion --no-baseline "$scripts" || status=1
    echo "== SpiderMonkey"; js "$scripts" || status=1
} >"$out/times.txt" 2>&1
cat "$out/times.txt"
exit $status
