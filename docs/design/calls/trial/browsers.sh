#!/usr/bin/env bash

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Calls between a library and a real browser (issue #2821), as a job by hand on Linux
# (docs/checks.md, "Jobs by hand"), with two parts: 1 is Chrome, 2 is Firefox. Everything stays on
# the machine: the page, the relay (coturn) and both ends of each call.
# TRIAL_ROUNDS, TRIAL_SECONDS, TRIAL_LIBRARIES, TRIAL_CASES and TRIAL_BAD make a smaller run.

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
sudo ip address add "${second}/32" dev lo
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
    local folder="${results}/calls/${library}-${case}-${offers}-${bad}-${round}" profile command
    profile=$(mktemp -d)
    mkdir -p "${folder}"
    if [[ "${browser}" == chrome ]]; then
        command=(google-chrome --headless=new --no-first-run --no-default-browser-check
            --disable-background-networking --disable-component-update --disable-sync --disable-gpu
            --autoplay-policy=no-user-gesture-required "--user-data-dir=${profile}")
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
    timeout 240 "${program}" "${library}" "${case}" "${offers}" "${bad}" "${seconds}" "${round}" \
        "${first}" "${second}" "${relay}" "${folder}" "${command[@]}" 2> "${folder}/program.log" ||
        echo "${library} | ${case} | ${offers} offers | ${bad} bad | round ${round} | FAILED the program ended: $(grep -m1 -A1 panicked "${folder}/program.log" | tr '\n' ' ')"
    # What is left of this call's browser, by its own folder.
    pkill -f -- "${profile}" || true
    rm -rf "${profile}"
}

for library in "${libraries[@]}"; do
    for case in "${cases[@]}"; do
        # `rtc-prompt` is `rtc` without its waits before it takes a way (with_rtc.rs).
        [[ "${library}" != rtc-prompt || "${case}" =~ ^(whole|change|relay-udp)$ ]] || continue
        for round in $(seq "${rounds}"); do
            for offers in library browser; do
                case "${case}" in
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
