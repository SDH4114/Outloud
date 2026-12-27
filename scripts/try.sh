#!/bin/bash
# Drives the app in a trial: throwaway data, its own clipboard. Commands come on stdin, one a line (crates/app/src/trial.rs),
# and "sleep N" waits here:  printf 'sleep 3\npress\nsleep 4\nrelease\nsleep 3\ntext\nquit\n' | scripts/try.sh name speech.wav
# The file is what the microphone hears. $OUTLOUD is another program than the debug build (cargo build -p outloud --features trial).
export OUTLOUD_TRIAL="${1:?a name for the trial}"
[[ -z "${2:-}" ]] || export OUTLOUD_FAKE_MIC="$2"
cd "$(dirname "$0")/.."
while IFS= read -r line; do
    case "$line" in "sleep "*) sleep "${line#sleep }" ;; *) echo "$line" ;; esac
done | "${OUTLOUD:-target/debug/outloud}"
