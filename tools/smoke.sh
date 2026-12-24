#!/usr/bin/env bash
# Starts the built editor through its own smoke hooks (FSED_SMOKE*, see docs/TESTING.md) and fails when
# a window or a dialog does not come up: the checks a build gets that no unit test gives.
#
#   tools/smoke.sh <path to fsed> [output folder]
#
# The runs use the smoke test's own settings, never the user's, and ask nothing of the network.
# On Linux without a display: xvfb-run -a tools/smoke.sh ...
set -u

exe=${1:?usage: tools/smoke.sh <path to fsed> [output folder]}
root=$(cd "$(dirname "$0")/.." && pwd)
out=${2:-$(mktemp -d)}
mkdir -p "$out"
# the program takes its paths with forward slashes, also on Windows
if command -v cygpath >/dev/null 2>&1; then
    out=$(cygpath -m "$out")
    root=$(cygpath -m "$root")
fi
subs="$root/tests/corpus/aegisub/ass-format-tests.ass"
failed=0

fail() {
    echo "FAIL: $*"
    failed=1
}

# run <name> [VAR=value ...] [-- file ...]: one start of the program, its screenshot in
# $out/<name>.png; a crash, a hang or a missing screenshot fails the run
run() {
    local name=$1
    shift
    local vars=() files=()
    while [ $# -gt 0 ] && [ "$1" != "--" ]; do
        vars+=("$1")
        shift
    done
    [ $# -gt 0 ] && shift
    files=("$@")
    rm -f "$out/$name.png"
    env FSED_SMOKE="$out/$name.png" FSED_SMOKE_MS=2500 "${vars[@]}" \
        timeout 120 "$exe" "${files[@]}" >"$out/$name.log" 2>&1
    local rc=$?
    if [ $rc -ne 0 ]; then
        fail "$name: exit code $rc"
        tail -n 20 "$out/$name.log"
        return 1
    fi
    if [ ! -s "$out/$name.png" ]; then
        fail "$name: no screenshot"
        return 1
    fi
    echo "ok: $name"
}

# the window with a file: its menus as a tree, the timings of the grid, the stalls of its thread
if run window FSED_SMOKE_MENUS="$out/menus.txt" FSED_SMOKE_BENCH="$out/bench.txt" \
    FSED_SMOKE_STALLS="$out/stalls.txt" FSED_SMOKE_MS=6000 -- "$subs"; then
    for id in openSubs save undo findReplace openVideo openAudio styleManager checkUpdates; do
        grep -q "<$id>" "$out/menus.txt" 2>/dev/null || fail "window: the menus lack <$id>"
    done
    grep -q "^rows: [1-9]" "$out/bench.txt" 2>/dev/null || fail "window: no lines in the grid"
    cat "$out/bench.txt" 2>/dev/null
fi

# a video and an audio that are no one's files, with a line picked: the video and audio panels draw
run media FSED_SMOKE_ACTION="openDummy;blankAudio" FSED_SMOKE_CLICK="OK" FSED_SMOKE_ROW=1 FSED_SMOKE_MS=5000 -- "$subs"

# a time typed into the edit box is the time the line gets, its zeros too
if run time FSED_SMOKE_ROW=1 FSED_SMOKE_TIME=0:00:10.05 -- "$subs"; then
    grep -q "^start: 0:00:10.05, shown: 0:00:10.05" "$out/time.log" || fail "time: $(grep '^start:' "$out/time.log")"
fi

# one key, a command of its own in each panel, before the one it has everywhere; a letter typed in
# the line's text or in a field stays a letter, whatever it is bound to elsewhere
if run keys FSED_SMOKE_ROW=3 FSED_SMOKE_SET="hotkeys/nextLine=Ctrl+Down|Video:K|Video:!;hotkeys/duplicate=Ctrl+D|Audio:K;hotkeys/prevLine=Ctrl+Up|K;hotkeys/deleteLines=Shift+Del|Subtitle Edit Box:Ctrl+K" \
    FSED_SMOKE_KEYS="video:K;audio:K;grid:K;edit:K;field:K;edit:Ctrl+K;field:Ctrl+K;video:Shift+1" -- "$subs"; then
    expect() { # <entry> <what its line says>
        grep "^key $1:" "$out/keys.log" | grep -q -- "$2" || fail "keys: $1: $(grep "^key $1:" "$out/keys.log")"
    }
    lines=$(sed -n 's/^key video:K: line [0-9]* of \([0-9]*\),.*/\1/p' "$out/keys.log" | tr -d '\r')
    lines=${lines:-0}
    expect video:K "line 5 of $lines,"           # the next line
    expect audio:K "line 6 of $((lines + 1)),"   # a copy of the line, which is the active one then
    expect grid:K "line 5 of $((lines + 1)),"    # no key of the grid's: the one everywhere, a line back
    expect edit:K "line 5 of $((lines + 1)), text .*k,"
    expect field:K "line 5 of $((lines + 1)),.* field .*k"
    expect edit:Ctrl+K "of $lines,"              # deletes the line, also from a field of the edit box
    expect field:Ctrl+K "of $((lines - 1)),"
    at=$(sed -n 's/^key field:Ctrl+K: line \([0-9]*\) .*/\1/p' "$out/keys.log" | tr -d '\r')
    expect video:Shift+1 "line $((${at:-0} + 1)) of" # Shift and 1, bound as the "!" it types
fi

# Aegisub's hotkey file: its keys do here what they do there, a panel's in that panel only, those of
# the keypad and with Shift too; the ones it does not name stay
cat >"$out/hotkey.json" <<'EOF'
{"Default": {"grid/line/next": ["Ctrl-KP_2"], "edit/line/delete": ["Ctrl-Delete"], "app/minimize": ["Ctrl-J"]},
 "Audio": {"time/next": ["X"], "edit/line/duplicate": ["Shift-1"]},
 "Subtitle Grid": {"grid/line/prev": [{"modifiers": ["Ctrl"], "key": "K"}]}}
EOF
if run import FSED_SMOKE_ROW=3 FSED_SMOKE_MS=6000 FSED_SMOKE_HOTKEYS="$out/hotkey.json" FSED_SMOKE_SET="main/language=en" \
    FSED_SMOKE_CLICK=Import FSED_SMOKE_CLICK_MS=4000 \
    FSED_SMOKE_KEYS="edit:Ctrl+Num+2;grid:Ctrl+K;edit:Ctrl+K;grid:Ctrl+Down;audio:Shift+1;audio:Ctrl+Del" -- "$subs"; then
    expect() { # <entry> <what its line says>
        grep -F "key $1:" "$out/import.log" | grep -q -- "$2" || fail "import: $1: $(grep -F "key $1:" "$out/import.log")"
    }
    lines=$(sed -n 's/^key edit:Ctrl+Num+2: line [0-9]* of \([0-9]*\),.*/\1/p' "$out/import.log" | tr -d '\r')
    lines=${lines:-0}
    expect edit:Ctrl+Num+2 "line 5 of $lines,"
    expect grid:Ctrl+K "line 4 of $lines,"
    expect edit:Ctrl+K "line 4 of $lines,"        # the grid's only
    expect grid:Ctrl+Down "line 5 of $lines,"     # a key from before the import
    expect audio:Shift+1 "line 6 of $((lines + 1)),"
    expect audio:Ctrl+Del "of $lines,"
fi

# each window a menu command opens
for id in styleManager properties fontCollector findReplace selectLines settings hotkeys resample attachments \
    spellChecker shiftTimes history automationManager kanjiTimer stylingAssistant translationAssistant; do
    run "dialog-$id" FSED_SMOKE_ACTION="$id" -- "$subs"
done

# the update check against an answer in a file: a newer version is offered, in a window of its own
printf '{"tag_name": "v999.0.0", "html_url": "https://example.invalid/", "body": "notes"}' >"$out/latest.json"
run update FSED_UPDATE_URL="file:///${out#/}/latest.json" FSED_SMOKE_ACTION="checkUpdates" -- "$subs"

if [ $failed -ne 0 ]; then
    echo "smoke test failed; screenshots and logs in $out"
    exit 1
fi
echo "smoke test passed; screenshots in $out"
