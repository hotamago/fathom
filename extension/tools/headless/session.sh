#!/usr/bin/env bash
# Runs inside the private bus that scripts/headless-test.sh makes.
set -uo pipefail
LOG=$FATHOM_TEST_OUT/gnome-shell.log

gnome-shell --headless --virtual-monitor 1920x1080 --wayland --no-x11 >"$LOG" 2>&1 &
SHELL_PID=$!
export SHELL_PID
stop() {
    kill "$SHELL_PID" 2>/dev/null
    wait "$SHELL_PID" 2>/dev/null
    pkill -KILL -f "^$FATHOM_SANDBOX/fathom run" 2>/dev/null
}
trap stop EXIT

gjs -m "$1"
STATUS=$?
stop
trap - EXIT

# Messages of the shell come as "(gnome-shell:PID): ..." or "Gjs-Message: ..." plus a stack trace: one block each.
awk '
    function flush() {
        if (block != "" && bad && mine && !expected)
            print block
        block = ""; bad = 0; mine = 0; expected = 0
    }
    /^\([a-zA-Z0-9_.-]+:[0-9]+\): / || /^Gjs-Message: / { flush() }
    {
        block = block (block == "" ? "" : "\n") $0
        if ($0 ~ /CRITICAL|JS ERROR|JS WARNING|\[Fathom\] [^:]+: [A-Za-z]*Error/) bad = 1
        if ($0 ~ /Fathom|fathom@/) mine = 1
        # The scenario takes the service away on purpose.
        if ($0 ~ /\[Fathom\] service: ServiceError/) expected = 1
    }
    END { flush() }
' "$LOG" >"$FATHOM_TEST_OUT/errors.txt"
if [[ -s "$FATHOM_TEST_OUT/errors.txt" ]]; then
    echo "FAIL: errors in the shell log:"
    head -${FATHOM_ERROR_LINES:-24} "$FATHOM_TEST_OUT/errors.txt"
    STATUS=1
fi
exit "$STATUS"
