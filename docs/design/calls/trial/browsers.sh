#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Calls between a library and a real browser (issue #2821), as a job by hand on Linux
# (docs/checks.md, "Jobs by hand"), with two parts: 1 is Chrome, 2 is Firefox. Everything stays on
# the machine: the page, the relay (coturn) and both ends of each call.
# TRIAL_ROUNDS, TRIAL_SECONDS, TRIAL_LIBRARIES, TRIAL_CASES, TRIAL_BAD and TRIAL_OFFERS make a smaller
# run. For many calls that only look at the first picture (issue #2896), TRIAL_CASES=begin:
# - TRIAL_FIRST: the number of the first round, and so of its dice.
# - TRIAL_DICE: the same dice for all rounds.
# - TRIAL_BLIND: so many ms of our first RTP and RTCP are lost.
# - TRIAL_KEEP: the files of so many good calls are kept, and those of all failed ones.
# - TRIAL_VERBOSE=1: Chrome writes down what its WebRTC does.

set -o errexit
set -o nounset
set -o pipefail

cd "$(dirname "$0")"
results=${JOB_RESULTS}
rounds=${TRIAL_ROUNDS:-3}
seconds=${TRIAL_SECONDS:-20}
read -r -a libraries <<< "${TRIAL_LIBRARIES:-rtc str0m rtc-prompt}"
read -r -a cases <<< "${TRIAL_CASES:-whole bad tracks sizes-in sizes-out rebind change relay-udp relay-tcp}"
read -r -a lines <<< "${TRIAL_BAD:-10 50 100}"
read -r -a sides <<< "${TRIAL_OFFERS:-library browser}"
first_round=${TRIAL_FIRST:-1}
keep=${TRIAL_KEEP:-100000}
grep -m1 'model name' /proc/cpuinfo || true

[[ -f Cargo.lock ]] || cargo generate-lockfile
cp Cargo.lock "${results}/"
cargo test --release --locked -p trial-browser
cargo build --release --locked -p trial-browser
program=${CARGO_TARGET_DIR:-target}/release/trial-browser

sudo apt-get install -y -q coturn pulseaudio > apt.log 2>&1 || { tail -5 apt.log; exit 1; }
# A loudspeaker that nobody hears, so that the browsers have a clock for their sound.
pulseaudio --start --exit-idle-time=-1
pactl load-module module-null-sink sink_name=nobody > /dev/null

# The address that the machine uses towards others, and a second one for the change of address.
first=$(ip -4 route get 192.0.2.1 | grep -oP 'src \K[0-9.]+')
second=198.51.100.7
sudo ip address replace "${second}/32" dev lo
sudo systemctl stop coturn 2> /dev/null || true
name=trial
turnserver --no-cli --no-tls --no-dtls --log-file stdout --listening-ip "${first}" \
    --relay-ip "${first}" --lt-cred-mech --realm trial.test --user "${name}:${name}" \
    > "${results}/relay.log" 2>&1 &
relay=$!
trap 'kill "${relay}" 2> /dev/null || true' EXIT
sleep 2
kill -0 "${relay}"

if [[ "${JOB_PART}" == 1 ]]; then
    browser=chrome
    google-chrome --version
else
    browser=firefox
    firefox --version
fi | tee "${results}/version.txt"
[[ "${JOB_PART}" == 1 ]] && browser=chrome || browser=firefox

# call <library> <case> <who offers> <bad of 1,000> <round> [relay]
call() {
    local library=$1 case=$2 offers=$3 bad=$4 round=$5 relay=${6:--}
    local dice=${TRIAL_DICE:-${round}} line
    local folder="${results}/calls/${library}-${case}-${offers}-${bad}-${round}" profile command
    profile=$(mktemp -d)
    mkdir -p "${folder}"
    if [[ "${browser}" == chrome ]]; then
        command=(google-chrome --headless=new --no-first-run --no-default-browser-check
            --disable-background-networking --disable-component-update --disable-sync --disable-gpu
            --autoplay-policy=no-user-gesture-required "--user-data-dir=${profile}")
        [[ "${TRIAL_VERBOSE:-}" != 1 ]] || command+=(--enable-logging=stderr "--vmodule=*/webrtc/*=1")
        # A relay has to be told the address of the other side; other calls keep it hidden.
        [[ "${relay}" == - ]] || command+=(--disable-features=WebRtcHideLocalIpsWithMdns)
    else
        cat > "${profile}/user.js" << 'END'
user_pref("app.normandy.enabled", false);
user_pref("app.update.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("media.autoplay.blocking_policy", 0);
user_pref("media.autoplay.default", 0);
user_pref("media.gmp-manager.updateEnabled", false);
user_pref("network.captive-portal-service.enabled", false);
user_pref("network.connectivity-service.enabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
END
        [[ "${relay}" == - ]] || echo 'user_pref("media.peerconnection.ice.obfuscate_host_addresses", false);' >> "${profile}/user.js"
        command=(firefox --headless --no-remote --profile "${profile}")
    fi
    line=$(timeout 240 "${program}" "${library}" "${case}" "${offers}" "${bad}" "${TRIAL_BLIND:-0}" \
        "${seconds}" "${round}" "${dice}" "${first}" "${second}" "${relay}" "${folder}" \
        "${command[@]}" 2> "${folder}/program.log") ||
        line="${library} | ${case} | ${offers} offers | ${bad} bad | round ${round} | FAILED the program ended: $(grep -m1 -A1 panicked "${folder}/program.log" | tr '\n' ' ')"
    echo "${line}"
    if [[ "${line}" != *"| FAILED"* ]]; then
        if ((keep > 0)); then keep=$((keep - 1)); else rm -rf "${folder}"; fi
    fi
    # What is left of this call's browser, by its own folder.
    pkill -f -- "${profile}" || true
    rm -rf "${profile}"
}

for library in "${libraries[@]}"; do
    for case in "${cases[@]}"; do
        # rtc-prompt is rtc without its waits before it takes a way (with_rtc.rs).
        [[ "${library}" != rtc-prompt || " whole change relay-udp " == *" ${case} "* ]] || continue
        for round in $(seq "${first_round}" "$((first_round + rounds - 1))"); do
            for offers in "${sides[@]}"; do
                case "${case}" in
                    begin)
                        for bad in "${lines[@]}"; do
                            call "${library}" begin "${offers}" "${bad}" "${round}"
                        done
                        ;;
                    bad)
                        for bad in "${lines[@]}"; do
                            call "${library}" whole "${offers}" "${bad}" "${round}"
                        done
                        ;;
                    relay-*) call "${library}" "${case}" "${offers}" 0 "${round}" "${case#relay-}" ;;
                    sizes-in) [[ "${offers}" == library ]] || call "${library}" "${case}" "${offers}" 0 "${round}" ;;
                    sizes-out) [[ "${offers}" == browser ]] || call "${library}" "${case}" "${offers}" 0 "${round}" ;;
                    *) call "${library}" "${case}" "${offers}" 0 "${round}" ;;
                esac
            done
        done
    done
done | tee "${results}/${browser}.txt"
cat /proc/loadavg
