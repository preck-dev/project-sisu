#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# What the checks do not try on the window built on Boa (docs/design/boa-swap/gate.md, issue #2069):
#
#   - a profile that the other engine's window wrote, both ways: the tabs, localStorage and a cookie;
#   - WebAssembly in a content process under the ban on new machine code;
#   - on Linux, the page tests of preck-shell (on Windows the checks run them).
#
# A job by hand (docs/checks/jobs-by-hand.md), one part, on Linux or Windows. Debug builds. Each
# trial is a line of summary.md; the script ends with 1 if one of them failed.

set -o errexit
set -o nounset
set -o pipefail
# A failed trial must not stop the ones after it: `try` records it and the script ends with 1.
set +o errexit

results=${JOB_RESULTS:-${1:?usage: window_on_boa.sh OUT_DIR}}
mkdir -p "${results}"
results=$(cd "${results}" && pwd)
exe=""
media=()
display=()
if [[ "${OS:-}" == "Windows_NT" ]]; then
    exe=".exe"
    media=(--media-stack dummy)
    results=$(cygpath -m "${results}")
elif [[ -z "${DISPLAY:-}" ]]; then
    display=(xvfb-run -a -s "-screen 0 1280x1024x24")
fi
python=(uv run --frozen python)
sm_engine=(--no-default-features --features "window,spidermonkey")
boa=(--no-default-features --features "window,boa")
failed=0
summary="${results}/summary.md"
printf '# The window on Boa, %s, %s\n\n' "${JOB_SYSTEM:-$(uname -s)}" "$(git rev-parse HEAD)" >"${summary}"

# try NAME COMMAND...: runs the command, keeps its output in NAME.log and notes how it ended.
try() {
    local name=$1 status=0 started=${SECONDS}
    shift
    "$@" >"${results}/${name}.log" 2>&1 || status=$?
    if ((status == 0)); then
        echo "- ${name}: passed ($((SECONDS - started)) s)" | tee -a "${summary}"
    else
        echo "- ${name}: FAILED with status ${status} ($((SECONDS - started)) s)" | tee -a "${summary}"
        tail -n 40 "${results}/${name}.log"
        failed=1
    fi
    return "${status}"
}

# "mach build" ends with an error while there is no servoshell to be found.
mkdir -p target/debug
[[ -e "target/debug/servoshell${exe}" ]] || : >"target/debug/servoshell${exe}"
sm="target/debug/preck-shell-spidermonkey${exe}"
on_boa="target/debug/preck-shell-boa${exe}"

try build-window-spidermonkey "${python[@]}" mach build --locked -p preck-shell ${media[@]+"${media[@]}"} "${sm_engine[@]}" || exit 1
cp "target/debug/preck-shell${exe}" "${sm}"
cargo fetch --locked >/dev/null
try build-window-boa "${python[@]}" mach build --locked -p preck-shell ${media[@]+"${media[@]}"} "${boa[@]}" || exit 1
cp "target/debug/preck-shell${exe}" "${on_boa}"

# A page that stores, and one that tells the server what it finds.
pages="${results}/pages"
mkdir -p "${pages}"
cat >"${pages}/server.py" <<'PY'
import http.server
import sys

WRITE = b"""<!doctype html><title>write</title><script>
localStorage.setItem("kept", "storage-ok");
document.cookie = "kept=cookie-ok; max-age=3600; path=/";
new Image().src = "/wrote?" + localStorage.getItem("kept");
</script>"""
READ = b"""<!doctype html><title>read</title><script>
new Image().src = "/got?" + localStorage.getItem("kept") + "&" + document.cookie;
</script>"""


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        with open(sys.argv[2], "a") as seen:
            seen.write(self.path + "\n")
        body = WRITE if self.path == "/write" else READ if self.path == "/read" else b""
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
with open(sys.argv[1], "w") as port:
    port.write(str(server.server_port))
server.serve_forever()
PY

window() {
    timeout 300 ${display[@]+"${display[@]}"} "$@"
}

# storage WRITER READER OPTION...: WRITER's window stores, READER's window reads the same profile.
storage() {
    local writer=$1 reader=$2
    shift 2
    local profile
    profile=$(mktemp -d "${results}/storage.XXXXXX")
    local seen="${profile}.seen" port_file="${profile}.port" status=0
    "${python[@]}" "${pages}/server.py" "${port_file}" "${seen}" &
    local server=$!
    for _ in $(seq 100); do
        [[ -s "${port_file}" ]] && break
        sleep 0.1
    done
    local url
    url="http://127.0.0.1:$(cat "${port_file}")"
    window "${writer}" "$@" --profile "${profile}" --screenshot "${profile}-write.png" "${url}/write" || status=1
    window "${reader}" "$@" --profile "${profile}" --screenshot "${profile}-read.png" "${url}/read" || status=1
    kill "${server}"
    cat "${seen}"
    grep -qxF '/wrote?storage-ok' "${seen}" || status=1
    grep -qxF '/got?storage-ok&kept=cookie-ok' "${seen}" || status=1
    return "${status}"
}

# tabs FIRST SECOND OPTION...: FIRST's window leaves its tabs, SECOND's window starts with them.
tabs() {
    local first=$1 second=$2
    shift 2
    local profile
    profile=$(mktemp -d "${results}/tabs.XXXXXX")
    window "${first}" "$@" --check-tabs --profile "${profile}" &&
        window "${second}" "$@" --check-tabs-again --profile "${profile}"
}

for processes in one split; do
    options=()
    [[ ${processes} == split ]] && options=(--multiprocess)
    # The same engine first: without these, a failure below says nothing about the change of engine.
    for pair in "spidermonkey spidermonkey" "spidermonkey boa" "boa spidermonkey"; do
        read -r from to <<<"${pair}"
        first=${sm} second=${sm}
        [[ ${from} == boa ]] && first=${on_boa}
        [[ ${to} == boa ]] && second=${on_boa}
        try "storage-${from}-then-${to}-${processes}" storage "${first}" "${second}" ${options[@]+"${options[@]}"}
        try "tabs-${from}-then-${to}-${processes}" tabs "${first}" "${second}" ${options[@]+"${options[@]}"}
    done
done

if [[ -z "${exe}" ]]; then
    try page-tests-boa env PRECK_SHELL_TEST_MULTIPROCESS=1 PRECK_SHELL_TEST_SANDBOX=1 \
        "${display[@]}" cargo test --locked -p preck-shell "${boa[@]}" --test '*' --no-fail-fast
    grep -E '^ +Running |^test result|^test .* (FAILED|ignored)' "${results}/page-tests-boa.log" >>"${summary}"
    try page-tests-under-the-ban grep -qE '^\[content ([0-9]+)\] preck-lockdown: content process \1: (open, socket and exec are refused .*)?new machine code is banned' \
        "${results}/page-tests-boa.log"
fi

# tests/boa/wasm-compile with the pages in a content process under the test lockdown.
wasm() {
    local run=tests/boa/wasm-compile/run.py banned=tests/boa/wasm-compile/run_banned.py
    sed -e 's/^\( *\)"--headless",/&\n\1"--multiprocess",\n\1"--sandbox",/' \
        -e 's/^\( *\)output = log.read()/&\n\1print(output)/' "${run}" >"${banned}"
    local status=0
    "${python[@]}" "${banned}" "target/debug/servoshell${exe}" >"${results}/wasm-banned-output.log" 2>&1 || status=1
    cat "${results}/wasm-banned-output.log"
    grep -qE 'preck-lockdown: content process [0-9]+: .*new machine code is banned' "${results}/wasm-banned-output.log" || status=1
    rm -f "${banned}"
    return "${status}"
}

rm -f "target/debug/servoshell${exe}"
if try build-servoshell-boa "${python[@]}" mach build --locked ${media[@]+"${media[@]}"} --features boa; then
    try wasm-in-a-content-process-under-the-ban wasm
fi

# The profiles are not results.
rm -rf "${results}"/storage.?????? "${results}"/tabs.??????
exit "${failed}"
