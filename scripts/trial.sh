#!/bin/bash
# Tries the debug build on throwaway data, in the background and without touching the clipboard.
#   scripts/trial.sh start [speech.wav]     launch; the file is what the "microphone" hears
#   scripts/trial.sh <command> [argument]   press, release, file, place, open, look, shot, quit… (App/Trial.swift)
set -euo pipefail
cd "$(dirname "$0")/.."
name="${TALKY_TRIAL:-talky-trial}"
if [[ "${1:-}" == start ]]; then
    open -g -n --stdout "${TALKY_TRIAL_LOG:-/dev/null}" --env TALKY_TRIAL="$name" ${2:+--env TALKY_FAKE_MIC="$2"} dist/Talky.app
else
    osascript -l JavaScript -e 'function run(a) { ObjC.import("Foundation");
        $.NSDistributedNotificationCenter.defaultCenter.postNotificationNameObjectUserInfoDeliverImmediately(a[0], a[1], $(), true) }' \
        "talky.$name" "$*" >/dev/null
fi
