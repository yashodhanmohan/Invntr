#!/bin/sh
# The follow demo, for a screen recording: an AI-shaped script drives the Bench over MCP in this
# terminal while `bench-view --follow --present` shows every record as it lands.
#
#   sh tools/demo_follow.sh [LAB_DIR] [--pace S | --step] [--size 1920x1080] [--count 120] ...
#
# LAB_DIR defaults to lab/demo-follow/<date-time> (inside the git-ignored lab/); it must be new.
# The main lab is never touched. Options: python3 tools/demo_follow.py --help.
# Binaries: $BENCH_BIN (else ../target/release/bench, else lab/agents/master/target/release/bench)
# and $BENCH_VIEW (else ../target/release/bench-view, else lab/agents/follow/target/release/bench-view).
set -e
here=$(cd "$(dirname "$0")" && pwd)
exec python3 "$here/demo_follow.py" "$@"
