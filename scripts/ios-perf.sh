#!/usr/bin/env bash
# Runs the Performance test on an iPhone or iPad from the Mac, waits for it
# and copies its log and spike files back.
#
#   scripts/ios-perf.sh "My iPad"              into target/ios-perf/<date-time>
#   scripts/ios-perf.sh "My iPad" <out dir>
#   scripts/ios-perf.sh --long "My iPad"       the long row instead of the grid
#   scripts/ios-perf.sh --long=600 "My iPad"   the long row, played 600 s
#
# --long runs, instead of the usual grid, the bench, a 60 s rest (nothing
# plays, nothing is separated) and then one row: 4 decks, live stems, Light
# keylock for 300 s (or the seconds given), with a "long row" line every
# 30 s. Its result is only logged, never saved.
#
# The app must already be on the device (scripts/ios-device.sh installs it):
# this neither builds nor installs. It launches the installed app with
# FADES_RUN_PERFORMANCE=1 (any running copy is closed first), which takes the
# device's screen: unlock it first and do not use it until the run ends. The
# app records spike files (Diagnose) for that launch without changing the
# saved switch, starts the test once it is ready and logs how it ended.
# Apart from the launch, the device is only read.
#
# Every FADES_PERF_POLL seconds (30) the app's log is copied until the run's
# end or refusal shows, or FADES_PERF_TIMEOUT seconds (1200; with --long 1260
# and the row's play time) passed. Then the log and the spike files of this
# launch go into the out dir, the run's "performance test:" lines are printed
# and the spikes are summarised into <out>/summary.txt.
#
# Exit status: 0 the test finished, 2 the app refused to run it, 3 timed out,
# 4 the test stopped before its end; any other a setup error (no device, a
# devicectl failure).
set -euo pipefail

bundle_id=io.github.w0ts.fades
logs="Library/Application Support/Fades/Logs"
# The device's clock may differ a little from the Mac's.
clock_slack_s=120

# The last session of a Fades log: from its last "LOG OPEN" line on.
session() {
    awk '/ - >>> LOG OPEN, /{n=NR} {line[NR]=$0} END{if(n) for(i=n;i<=NR;i++) print line[i]}' "$1"
}

# The "YYYY-MM-DD HH:MM:SS" a session's text (on stdin) opened at.
session_start() {
    # Reads all its input: stopping after the first line would kill the
    # writer with SIGPIPE, and pipefail would end the script.
    awk 'NR == 1 { print substr($0, 1, 19) }'
}

# The run's "performance test:" lines of a session's text (on stdin).
run_lines() {
    grep -F 'performance test: ' || true
}

# How the run ended, from its lines (on stdin): finished, stopped, refused,
# or nothing while it runs.
run_state() {
    awk '
        /performance test: run finished \(automatic\): finished/ {s="finished"}
        /performance test: run finished \(automatic\): stopped/ {s="stopped"}
        /performance test: automatic run refused: / {s="refused"}
        END{print s}'
}

# The spike files named in a device listing (on stdin) that were written at
# or after "YYYY-MM-DD HH:MM:SS" ($1), by the device's own clock.
spikes_since() {
    local since
    since="$(echo "$1" | tr -d ':-' | tr ' ' '-')"
    grep -oE 'spike-[0-9]{8}-[0-9]{6}(-[0-9]+)?\.json' |
        sort -u |
        awk -v since="$since" 'substr($0, 7, 15) >= since'
}

# Whether "YYYY-MM-DD HH:MM:SS" $1 is not older than $2 by more than the
# clocks' slack.
not_before() {
    local a b
    a="$(date -j -f '%Y-%m-%d %H:%M:%S' "$1" +%s)"
    b="$(date -j -f '%Y-%m-%d %H:%M:%S' "$2" +%s)"
    ((a >= b - clock_slack_s))
}

device_id() {
    local json="$1/devices.json"
    xcrun devicectl list devices --json-output "$json" >/dev/null 2>&1
    python3 - "$json" "$2" <<'PY'
import json, sys
devices = json.load(open(sys.argv[1]))["result"]["devices"]
found = [d for d in devices if d["deviceProperties"]["name"] == sys.argv[2]
         and d["hardwareProperties"].get("reality") != "simulated"]
if not found:
    sys.exit(f"no paired device named {sys.argv[2]!r}")
print(found[0]["hardwareProperties"]["udid"])
PY
}

# The value FADES_RUN_PERFORMANCE gets for option $1 (empty: none given),
# or nothing and status 1 when it is not one.
run_value() {
    case "$1" in
        "") echo 1 ;;
        --long) echo long ;;
        --long=*)
            local secs="${1#--long=}"
            [[ "$secs" =~ ^[0-9]+$ ]] && ((10#$secs > 0)) || return 1
            echo "long:$((10#$secs))"
            ;;
        *) return 1 ;;
    esac
}

# The seconds of play of a FADES_RUN_PERFORMANCE value (0: the grid).
play_secs() {
    case "$1" in
        long) echo 300 ;;
        long:*) echo "${1#long:}" ;;
        *) echo 0 ;;
    esac
}

# The default timeout for a value: the grid's 1200 s, and for the long row
# its rest (60 s) and its play time on top.
default_timeout() {
    local play
    play="$(play_secs "$1")"
    if ((play > 0)); then
        echo $((1200 + 60 + play))
    else
        echo 1200
    fi
}

# Copies "$logs/$2" off the device into $3.
copy_from() {
    xcrun devicectl device copy from --device "$1" \
        --domain-type appDataContainer --domain-identifier "$bundle_id" \
        --source "$logs/$2" --destination "$3" >/dev/null
}

main() {
    cd "$(dirname "$0")/.."
    local usage='usage: scripts/ios-perf.sh [--long[=<seconds>]] "<device name>" [out dir]'
    local option="" value
    if [[ "${1:-}" == --* ]]; then
        option="$1"
        shift
    fi
    if ! value="$(run_value "$option")"; then
        echo "$usage" >&2
        return 64
    fi
    local name="${1:?$usage}"
    local out="${2:-target/ios-perf/$(date +%Y%m%d-%H%M%S)}"
    local timeout_s="${FADES_PERF_TIMEOUT:-$(default_timeout "$value")}"
    local poll_s="${FADES_PERF_POLL:-30}"
    mkdir -p "$out/spikes"
    # Global: the trap runs after main has returned.
    work="$(mktemp -d "$out/.work.XXXXXX")"
    trap 'rm -rf "$work"' EXIT

    local udid
    udid="$(device_id "$work" "$name")"
    local launched
    launched="$(date '+%Y-%m-%d %H:%M:%S')"
    echo "launching Fades on $name at $launched with FADES_RUN_PERFORMANCE=$value, up to ${timeout_s} s (the device's screen is taken)"
    xcrun devicectl device process launch --device "$udid" --terminate-existing \
        -e "{\"FADES_RUN_PERFORMANCE\":\"$value\"}" "$bundle_id" >/dev/null

    local started=$SECONDS state="" opened="" log="$out/Fades.log"
    while :; do
        sleep "$poll_s"
        if copy_from "$udid" Fades.log "$log" 2>"$work/copy.err"; then
            opened="$(session "$log" | session_start)"
            if [[ -n "$opened" ]] && not_before "$opened" "$launched"; then
                state="$(session "$log" | run_lines | run_state)"
            fi
        else
            echo "log not copied yet: $(tail -n 1 "$work/copy.err")"
        fi
        [[ -n "$state" ]] && break
        if ((SECONDS - started >= timeout_s)); then
            echo "timed out after ${timeout_s} s without the run's end in the log"
            break
        fi
        echo "running ($((SECONDS - started)) s)"
    done

    if [[ -n "$opened" ]] && not_before "$opened" "$launched"; then
        xcrun devicectl device info files --device "$udid" \
            --domain-type appDataContainer --domain-identifier "$bundle_id" \
            --subdirectory "$logs/spikes" >"$work/spikes.txt" 2>&1 || true
        local spike
        while read -r spike; do
            [[ -z "$spike" ]] || copy_from "$udid" "spikes/$spike" "$out/spikes/$spike" ||
                echo "not copied: $spike"
        done < <(spikes_since "$opened" <"$work/spikes.txt")
        echo "--- this launch's performance test lines"
        session "$log" | run_lines
        echo "--- $(find "$out/spikes" -name 'spike-*.json' | wc -l | tr -d ' ') spike files in $out/spikes"
        nice -n 19 cargo run -q -j 3 -p fades-app --example spikes -- "$out/spikes" >"$out/summary.txt" ||
            echo "the spike summary failed (see above)"
        echo "summary: $out/summary.txt"
    else
        echo "the log has no session of this launch (opened ${opened:-never})"
    fi

    case "$state" in
        finished) return 0 ;;
        refused) return 2 ;;
        stopped) return 4 ;;
        *) return 3 ;;
    esac
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    main "$@"
fi
