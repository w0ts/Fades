#!/usr/bin/env bash
# Usage: scripts/wait-for-checks.sh OWNER/REPO COMMIT
# Waits until the checks (.github/workflows/check.yml) of COMMIT have passed:
# the release workflow publishes nothing before. Fails when they failed, or
# when none started. Needs `gh`, signed in.
set -euo pipefail

repo="$1"
commit="$2"
every="${EVERY_S:-30}"
start_within="${START_WITHIN_S:-300}"
runs="repos/$repo/actions/workflows/check.yml/runs?head_sha=$commit"

unread=0
SECONDS=0
while :; do
    # One passed run is enough, a later manual one included.
    if ! states=$(gh api "$runs" --jq '.workflow_runs[] | if .status == "completed" then .conclusion else "running" end'); then
        unread=$((unread + 1))
        if ((unread >= 20)); then
            echo "::error::The checks of $commit cannot be read. Nothing is published."
            exit 1
        fi
        echo "The checks could not be read; trying again."
        states="unread"
    else
        unread=0
    fi
    if grep -qx success <<<"$states"; then
        echo "The checks of $commit passed."
        exit 0
    fi
    if [[ -z "$states" ]] && ((SECONDS >= start_within)); then
        echo "::error::No checks ran for $commit. Run the check workflow on it, then this job again."
        exit 1
    fi
    if [[ -n "$states" ]] && ! grep -qxE 'running|unread' <<<"$states"; then
        echo "::error::The checks of $commit did not pass ($(tr '\n' ' ' <<<"$states")). Nothing is published."
        exit 1
    fi
    sleep "$every"
done
