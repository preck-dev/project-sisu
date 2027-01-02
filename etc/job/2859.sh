#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# Issue #2859: why the Wayland trials of the Linux archive stood still on Fedora.
# Part 1: the published 0.9.0 archive and compositors that go idle, never go idle, or are woken.
# Part 2: the archive of the passing 0.9.1 trial built again, then 30 fresh and 30 shared compositors.
set -uo pipefail

work="$(mktemp -d)"
results="${JOB_RESULTS:?}"
mkdir -p "${results}"
summary="${results}/summary.md"
repo_url="https://github.com/preck-dev/project-sisu"

say() { echo "$*" | tee -a "${summary}"; }

# The displays, as in etc/ci/linux-release/test.sh.
displays() {
    docker rm --force display app > /dev/null 2>&1
    docker run --detach --name display --ipc shareable --volume x11:/tmp/.X11-unix --volume wayland:/run/wayland \
        ubuntu:24.04 sleep infinity > /dev/null
    docker exec display bash -c 'apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq xvfb weston wayland-utils xdotool procps > /dev/null'
    docker exec --detach display Xvfb :99 -screen 0 1280x960x24 -ac -nolisten tcp
    docker exec display bash -c 'chmod 700 /run/wayland; dpkg-query -W weston'
    sleep 3
}

declare -A born
# weston SOCKET [options]
weston() {
    local socket="${1}"
    shift
    docker exec --detach --env XDG_RUNTIME_DIR=/run/wayland --env DISPLAY=:99 display bash -c \
        "exec weston --socket=${socket} --width=1280 --height=960 --debug $* > /run/wayland/${socket}.log 2>&1"
    born[${socket}]="$(date +%s)"
    local _
    for _ in $(seq 50); do
        docker exec display test -S "/run/wayland/${socket}" && return 0
        sleep 0.1
    done
    say "compositor ${socket} did not start"
    docker exec display cat "/run/wayland/${socket}.log"
    return 1
}

weston_stop() {
    docker exec display pkill -f "^weston --socket=${1} " || true
    local _
    for _ in $(seq 50); do
        docker exec display pgrep -f "^weston --socket=${1} " > /dev/null || return 0
        sleep 0.1
    done
}

age() { echo $(($(date +%s) - born[${1}])); }

wait_age() {
    local left=$((${2} - $(age "${1}")))
    if ((left > 0)); then sleep "${left}"; fi
}

# Whether the compositor answers, what it says about itself, and its log.
state() {
    local socket="${1}" name="${2}"
    {
        echo "## age $(age "${socket}") s"
        echo "## round trip (wayland-info)"
        docker exec --env XDG_RUNTIME_DIR=/run/wayland --env WAYLAND_DISPLAY="${socket}" display \
            sh -c 'timeout 10 wayland-info > /tmp/info.txt 2>&1; echo "exit $?"; grep -c "^interface" /tmp/info.txt'
        echo "## process"
        docker exec display sh -c "ps -o pid,stat,time,wchan:30,args -C weston"
        echo "## scene graph"
        docker exec --env XDG_RUNTIME_DIR=/run/wayland --env WAYLAND_DISPLAY="${socket}" display \
            timeout 10 weston-debug scene-graph
        echo "## log"
        docker exec display cat "/run/wayland/${socket}.log"
    } > "${results}/state-${name}.txt" 2>&1
    say "state ${name}: age $(age "${socket}") s, round trip $(sed -n '/## round trip/{n;p;n;p}' "${results}/state-${name}.txt" | tr '\n' ' ')globals"
}

# A Fedora with what README.txt says to install. app ARCHIVE ASSET
app() {
    local archive="${1}" asset="${2}" packages
    docker run --detach --name app --ipc container:display --volume x11:/tmp/.X11-unix \
        --volume wayland:/run/wayland --volume "$(dirname "${archive}"):/out:ro" fedora:latest sleep infinity > /dev/null
    docker exec app sh -c "tar -xzf /out/$(basename "${archive}") -C /opt && cat /etc/os-release | head -n 2"
    packages="$(docker exec app cat "/opt/${asset}/README.txt" | awk -v RS= '/sudo dnf install/' |
        tr -d '\\' | sed 's/sudo dnf install//' | tr '\n' ' ')"
    echo "Installing: ${packages}"
    docker exec app bash -c "dnf install -y -q --setopt=install_weak_deps=False ${packages}" > /dev/null
    app_dir="/opt/${asset}"
    docker exec app sha256sum "${app_dir}/preck-shell.bin"
}

# check SOCKET NAME [docker exec options]; sets `status` and `took`.
check() {
    local socket="${1}" name="${2}" began was
    shift 2
    was="$(age "${socket}")"
    began="$(date +%s)"
    docker exec --env XDG_RUNTIME_DIR=/run/wayland --env WAYLAND_DISPLAY="${socket}" "$@" --workdir "${app_dir}" app \
        timeout 240 ./preck-shell --check > "${results}/run-${name}.txt" 2>&1
    status=$?
    took=$(($(date +%s) - began))
    say "${name}: compositor age ${was} s, exit ${status}, ${took} s, last: $(grep -E '^preck-shell: (step|the check)' "${results}/run-${name}.txt" | tail -n 1)"
}

part_mechanism() {
    local asset=shell-0.9.0-linux-x86_64 n
    curl -fsSL -o "${work}/${asset}.tar.gz" "${repo_url}/releases/download/v0.9.0/${asset}.tar.gz"
    curl -fsSL -o "${work}/${asset}.tar.gz.sha256" "${repo_url}/releases/download/v0.9.0/${asset}.tar.gz.sha256"
    (cd "${work}" && sha256sum -c "${asset}.tar.gz.sha256") || exit 1
    displays
    app "${work}/${asset}.tar.gz" "${asset}"

    say "### A. as test.sh starts it (no --idle-time)"
    weston never --backend=headless --idle-time=0
    weston plain --backend=headless
    check plain A1-young
    wait_age plain 310
    # One run with the protocol written out: which request is never answered.
    docker exec --env XDG_RUNTIME_DIR=/run/wayland --env WAYLAND_DISPLAY=plain --env WAYLAND_DEBUG=1 \
        --workdir "${app_dir}" app timeout 240 ./preck-shell --check > "${work}/debug.txt" 2>&1 &
    local debugged=$!
    sleep 60
    state plain A-old
    wait "${debugged}"
    say "A2-old-protocol: exit $?; frame requests $(grep -cE 'wl_surface[#@][0-9]+\.frame\(' "${work}/debug.txt"), callbacks done $(grep -cE 'wl_callback[#@][0-9]+\.done' "${work}/debug.txt")"
    grep -nE '\.frame\(|wl_callback[#@][0-9]+\.done|^preck-shell' "${work}/debug.txt" | tail -n 40 > "${results}/protocol-A-old.txt"
    cat "${results}/protocol-A-old.txt"
    check plain A3-old

    say "### B. --idle-time=10, 20 s old; and --idle-time=0, 6 minutes old"
    weston short --backend=headless --idle-time=10
    wait_age short 20
    check short B1-idle10
    state short B-idle10
    wait_age never 360
    for n in $(seq 10); do check never "B2-never-${n}"; done
    state never B-never

    say "### C. woken by a person: weston in a window of Xvfb, --idle-time=10, pointer moved and clicked"
    weston wake --backend=x11 --renderer=pixman --idle-time=10
    sleep 20
    docker exec --env XDG_RUNTIME_DIR=/run/wayland --env WAYLAND_DISPLAY=wake --workdir "${app_dir}" app \
        timeout 240 ./preck-shell --check > "${results}/run-C-woken.txt" 2>&1 &
    local woken=$!
    sleep 60
    say "C: after 60 s asleep the check is $(kill -0 "${woken}" 2> /dev/null && echo 'still waiting' || echo 'over'), at: $(grep '^preck-shell: step' "${results}/run-C-woken.txt" | tail -n 1)"
    state wake C-asleep
    # Keep the pointer busy: each movement is input, the click answers the shell's unlock dialog.
    local began i
    began="$(date +%s)"
    i=0
    while kill -0 "${woken}" 2> /dev/null && ((i < 100)); do
        docker exec --env DISPLAY=:99 display xdotool mousemove 640 480 click 1 sleep 0.3 mousemove 660 490 sleep 0.3
        sleep 1
        i=$((i + 1))
    done
    wait "${woken}"
    say "C-woken: exit $?, ended $(($(date +%s) - began)) s after the first movement: $(grep -E '^preck-shell: (step|the check)' "${results}/run-C-woken.txt" | tail -n 1)"
    state wake C-after
}

part_archive() {
    local commit=b8c2de12a20da0ffdfe1b42c5a15e5b4400dcf71 asset=shell-0.9.1-linux-x86_64-trial-spidermonkey
    sudo fallocate -l 16G /swap-2859 && sudo chmod 600 /swap-2859 && sudo mkswap /swap-2859 && sudo swapon /swap-2859
    git init --quiet "${work}/source"
    git -C "${work}/source" fetch --quiet --depth 1 "${repo_url}" "${commit}" || exit 1
    git -C "${work}/source" checkout --quiet FETCH_HEAD
    # As the release build calls it. Its own trials run at the end and do not stop this job.
    REPOSITORY="${repo_url}" ORIGIN="a job by hand" PLAIN=false bash "${work}/source/etc/ci/linux-release/archive.sh" \
        "${work}/source" "${work}/out" v0.9.1 "${commit}" "${asset}" > "${work}/build.txt" 2>&1
    say "archive.sh of ${commit}: exit $?"
    grep -E '^(=================== |FAILED|--- wayland[a-z-]*: exit)' "${work}/build.txt"
    tail -n 5 "${work}/build.txt"
    [[ -f "${work}/out/${asset}.tar.gz" ]] || { cp "${work}/build.txt" "${results}/build.txt"; exit 1; }

    displays
    app "${work}/out/${asset}.tar.gz" "${asset}"
    local n passed
    say "### D. a new compositor for each of 30 checks (no --idle-time)"
    passed=0
    for n in $(seq 30); do
        weston "fresh${n}" --backend=headless
        check "fresh${n}" "D-${n}"
        ((status == 0)) && passed=$((passed + 1))
        weston_stop "fresh${n}"
    done
    say "D: ${passed} of 30 passed"

    say "### E. one compositor for 30 checks, --idle-time=0, the checks begin when it is 360 s old"
    weston keeps --backend=headless --idle-time=0
    say "### F. one compositor for 30 checks (no --idle-time), from its start; then 10 more after 310 s"
    weston shared --backend=headless
    passed=0
    for n in $(seq 30); do
        check shared "F-${n}"
        ((status == 0)) && passed=$((passed + 1))
    done
    say "F young: ${passed} of 30 passed, the compositor is $(age shared) s old"
    wait_age keeps 360
    passed=0
    for n in $(seq 30); do
        check keeps "E-${n}"
        ((status == 0)) && passed=$((passed + 1))
    done
    say "E: ${passed} of 30 passed"
    wait_age shared 310
    passed=0
    for n in $(seq 10); do
        check shared "F-old-${n}"
        ((status == 0)) && passed=$((passed + 1))
    done
    say "F old: ${passed} of 10 passed"
    state shared F-old
}

# The changed test.sh on the published 0.9.0 archive: as it is, then on Fedora alone with a
# compositor that is frozen before each trial, which has to be named and has to fail.
part_script() {
    local asset=shell-0.9.0-linux-x86_64 out="${work}/out" tools=etc/ci/linux-release
    mkdir -p "${out}"
    curl -fsSL -o "${out}/${asset}.tar.gz" "${repo_url}/releases/download/v0.9.0/${asset}.tar.gz"
    curl -fsSL -o "${out}/${asset}.tar.gz.sha256" "${repo_url}/releases/download/v0.9.0/${asset}.tar.gz.sha256"
    bash "${tools}/test.sh" "${out}" "${asset}" 0.9.0 > "${results}/test-as-is.txt" 2>&1
    say "G. test.sh as changed: exit $?"
    grep -E '^(=================== |FAILED|--- wayland[a-z-]*: exit|Every step)' "${results}/test-as-is.txt" | tee -a "${summary}"
    ls "${out}/tests"

    sed -e 's/^for image in .*; do$/for image in fedora:latest; do/' \
        -e 's/^        step "${name}" pass .*$/        docker exec display pkill -STOP -x weston\n&/' \
        "${tools}/test.sh" > "${work}/frozen.sh"
    diff "${tools}/test.sh" "${work}/frozen.sh"
    mv "${out}/tests" "${out}/tests-as-is"
    bash "${work}/frozen.sh" "${out}" "${asset}" 0.9.0 > "${results}/test-frozen.txt" 2>&1
    say "H. the compositor frozen: exit $? (1 is right)"
    grep -E '^(FAILED|--- wayland[a-z-]*: exit)' "${results}/test-frozen.txt" | tee -a "${summary}"
    grep -A 12 -m 1 "^--- the compositor's" "${results}/test-frozen.txt"
}

case "${JOB_PART}" in
    1) part_mechanism ;;
    2) part_archive ;;
    *) part_script ;;
esac
docker rm --force display app > /dev/null 2>&1
exit 0
