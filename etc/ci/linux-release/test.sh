#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Tries the Linux archive in a container of each system that its README.txt names (issue #2498).
# The displays (a virtual X server, and a Wayland compositor without a screen) are in a container
# of their own, so that the container of a system holds only what the README says to install.
# Each Wayland trial has a compositor of its own, which never goes idle: Weston goes to sleep after
# 300 s without input, then shows no more pictures, and the window waits for it (issue #2859). Its
# log is kept in OUT/tests; a compositor that does not answer is named and fails the trial.
#
#   test.sh OUT ASSET VERSION

set -o errexit
set -o nounset
set -o pipefail

out_dir="${1}"
asset="${2}"
version="${3}"
results="${out_dir}/tests"
mkdir -p "${results}"

(cd "${out_dir}" && sha256sum -c "${asset}.tar.gz.sha256")

docker rm --force display app > /dev/null 2>&1 || true
docker run --detach --name display --ipc shareable --volume x11:/tmp/.X11-unix --volume wayland:/run/wayland \
    ubuntu:24.04 sleep infinity > /dev/null
docker exec display bash -c 'apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq xvfb weston wayland-utils procps > /dev/null'
docker exec --detach display Xvfb :99 -screen 0 1280x960x24 -ac -nolisten tcp
docker exec display chmod 700 /run/wayland
sleep 5
docker exec display test -S /tmp/.X11-unix/X99

failed=0
x11=(--env DISPLAY=:99)

# Whether the compositor of "socket" answers a question.
compositor_answers() {
    docker exec --env XDG_RUNTIME_DIR=/run/wayland --env WAYLAND_DISPLAY="${socket}" display \
        timeout 10 wayland-info > /dev/null 2>&1
}

# compositor NAME: ends the one before and starts a new one; sets "socket" and "wayland".
compositor() {
    docker exec display pkill -KILL -x weston || true
    socket="wayland-${1}"
    wayland=(--env XDG_RUNTIME_DIR=/run/wayland --env "WAYLAND_DISPLAY=${socket}")
    # --debug lets "weston-debug" ask for the state of a compositor after a failed trial.
    docker exec --detach --env XDG_RUNTIME_DIR=/run/wayland display bash -c \
        "weston --backend=headless --socket=${socket} --width=1280 --height=960 --idle-time=0 --debug > /run/wayland/${socket}.log 2>&1"
    local _
    for _ in $(seq 50); do
        compositor_answers && return 0
        sleep 0.2
    done
    return 1
}

# step NAME EXPECTED(pass|any) [docker exec options] -- COMMAND
step() {
    local name="${1}" expected="${2}" status=0
    shift 2
    local options=()
    while [[ "${1}" != "--" ]]; do
        options+=("${1}")
        shift
    done
    shift
    echo "--- ${name}: ${*}"
    docker exec "${options[@]}" --workdir "/opt/${asset}" app timeout 240 "${@}" > /tmp/step.txt 2>&1 || status=$?
    tail -n 30 /tmp/step.txt
    echo "--- ${name}: exit ${status}"
    if [[ "${expected}" == "pass" && "${status}" != 0 ]]; then
        failed=1
        echo "FAILED: ${system}: ${name} (exit ${status})" | tee -a "${results}/failures.txt"
    fi
}

# wayland_step NAME -- COMMAND: a step that has to pass, with a compositor of its own.
wayland_step() {
    local name="${1}" answered=yes before="${failed}"
    local log
    shift 2
    failed=0
    if compositor "${system//[:\/]/-}-${name}"; then
        step "${name}" pass "${wayland[@]}" -- "${@}"
        compositor_answers || answered=no
    else
        answered=no
    fi
    if [[ "${answered}" == no ]]; then
        failed=1
        echo "FAILED: ${system}: ${name}: the Wayland compositor does not answer" | tee -a "${results}/failures.txt"
    fi
    log="${results}/weston-${socket#wayland-}.log"
    docker exec display cat "/run/wayland/${socket}.log" > "${log}" || true
    if [[ "${failed}" != 0 ]]; then
        echo "--- the compositor's log"
        tail -n 30 "${log}"
        echo "--- the compositor's state"
        docker exec display ps -o pid,stat,time,wchan:30,args -C weston || true
        docker exec --env XDG_RUNTIME_DIR=/run/wayland --env WAYLAND_DISPLAY="${socket}" display \
            timeout 10 weston-debug scene-graph | tee "${results}/weston-${socket#wayland-}.scene.txt" || true
        # A sleeping compositor still answers; what covers its screen then gives it away.
        if grep -q 'desktop shell fade surface' "${results}/weston-${socket#wayland-}.scene.txt"; then
            echo "FAILED: ${system}: ${name}: the Wayland compositor has gone to sleep" |
                tee -a "${results}/failures.txt"
        fi
    else
        failed="${before}"
    fi
}

try_system() {
    system="${1}"
    local name="${system//[:\/]/-}"
    echo "=================== ${system}"
    docker rm --force app > /dev/null 2>&1 || true
    docker run --detach --name app --ipc container:display --volume x11:/tmp/.X11-unix \
        --volume wayland:/run/wayland --volume "${out_dir}:/out:ro" --volume "${results}:/results" \
        "${system}" sleep infinity > /dev/null
    docker exec app sh -c "tar -xzf /out/${asset}.tar.gz -C /opt && cat /etc/os-release | head -n 2 && ldd --version | head -n 1"

    echo "--- before anything is installed"
    step "bare-version" any -- ./preck-shell --version
    step "bare-start" any "${x11[@]}" -- ./preck-shell --check

    # What README.txt says to install, taken from it: the words of the command for this system.
    local command=apt
    [[ "${system}" == fedora* ]] && command=dnf
    local packages
    packages="$(docker exec app cat "/opt/${asset}/README.txt" | awk -v RS= "/sudo ${command} install/" |
        tr -d '\\' | sed "s/sudo ${command} install//" | tr '\n' ' ')"
    echo "Installing: ${packages}"
    if [[ "${command}" == apt ]]; then
        docker exec app bash -c "apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends ${packages} > /dev/null"
    else
        docker exec app bash -c "dnf install -y -q --setopt=install_weak_deps=False ${packages}"
    fi

    step "ldd" any -- sh -c 'ldd preck-shell.bin; ! ldd preck-shell.bin | grep -q "not found"'
    step "version" pass -- sh -c "test \"\$(./preck-shell --version)\" = 'preck-shell ${version}' && ./preck-shell --version"
    step "x11-check" pass "${x11[@]}" -- ./preck-shell --check
    step "x11-check-software" pass "${x11[@]}" -- ./preck-shell --check --software
    step "x11-check-wgpu" any "${x11[@]}" --env ICED_BACKEND=wgpu -- ./preck-shell --check
    # What drew the window is said at the start, above the end that "step" prints.
    grep -E 'iced_wgpu|the window is drawn' /tmp/step.txt || echo "Nothing says what drew the window."
    step "x11-https" pass "${x11[@]}" -- ./preck-shell --no-profile --screenshot "/results/${name}-x11.png" https://example.org/
    wayland_step "wayland-check" -- ./preck-shell --check
    wayland_step "wayland-check-software" -- ./preck-shell --check --software
    wayland_step "wayland-https" -- ./preck-shell --no-profile --screenshot "/results/${name}-wayland.png" https://example.org/

    # A library that is taken away: what the script says, and what the program itself says.
    local display library path
    for display in x11 wayland; do
        local options=("${x11[@]}")
        local libraries=(libfontconfig.so.1 libEGL.so.1 libxkbcommon.so.0 libX11.so.6 libX11-xcb.so.1
            libXcursor.so.1 libXi.so.6 libxkbcommon-x11.so.0)
        if [[ "${display}" == wayland ]]; then
            options=("${wayland[@]}")
            libraries=(libwayland-client.so.0)
        fi
        for library in "${libraries[@]}"; do
            path="$(docker exec app sh -c "PATH=\${PATH}:/sbin:/usr/sbin ldconfig -p | grep 'x86-64' | grep -F '${library} (' | head -n 1 | sed 's/.* => //'")"
            # The link and the file it names, and the loader's list made again, as after an uninstall.
            local real
            real="$(docker exec app readlink -f "${path}")"
            docker exec app sh -c "mv '${real}' /tmp/taken && rm -f '${path}' && PATH=\${PATH}:/sbin:/usr/sbin ldconfig"
            step "without-${library}" any "${options[@]}" -- ./preck-shell --no-profile --check
            grep -q "does not have the library.*${library}" /tmp/step.txt || {
                failed=1
                echo "FAILED: ${system}: no sentence without ${library}" | tee -a "${results}/failures.txt"
            }
            step "bin-without-${library}" any "${options[@]}" -- ./preck-shell.bin --no-profile --check
            docker exec app sh -c "mv /tmp/taken '${real}' && PATH=\${PATH}:/sbin:/usr/sbin ldconfig"
        done
    done
}

for image in ubuntu:22.04 ubuntu:24.04 ubuntu:26.04 debian:12 debian:13 fedora:latest; do
    try_system "${image}" 2>&1 | tee "${results}/${image//[:\/]/-}.txt"
    grep -q "^FAILED" "${results}/${image//[:\/]/-}.txt" && failed=1
done
docker rm --force display app > /dev/null

[[ -f "${results}/failures.txt" ]] && failed=1
cat "${results}/failures.txt" 2> /dev/null || echo "Every step that had to pass passed."
exit "${failed}"
