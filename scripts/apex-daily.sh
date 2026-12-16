#!/bin/zsh
# Runs `apex daily` from a scheduler (launchd). Safe to run several times a
# day: once today's scan is done, later runs exit immediately.
#
# Exit codes: 0 done / already done / weekend, 2 done with problems,
# 3 today's data not published yet (the later run will try again).

set -u
PROJECT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
cd "$PROJECT" || exit 1
exec uv run --quiet apex daily
