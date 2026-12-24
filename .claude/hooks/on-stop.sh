#!/usr/bin/env bash
# Claude Code Stop hook: Claude cannot end a turn while tools/check.sh fails.
# Exit 0 lets it stop, exit 2 sends it back with stderr. Any other code counts as a broken hook
# and lets it stop, so every failure here has to become a 2.
set -uo pipefail

INPUT="$(cat)"
field() { python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get(sys.argv[2], ""))' "$INPUT" "$1" 2>/dev/null; }

# CLAUDE_PROJECT_DIR stays put when a session moves into a worktree; `cwd` follows it.
ROOT="$(git -C "$(field cwd)" rev-parse --show-toplevel 2>/dev/null)"
[[ -x "$ROOT/tools/check.sh" ]] || ROOT="${CLAUDE_PROJECT_DIR:-}"
cd "$ROOT" || { echo "on-stop.sh: no project directory" >&2; exit 2; }
STATE="$(git rev-parse --absolute-git-dir)" || exit 2 # one per worktree, never committed
PASSED="$STATE/sz-check-passed"
TRIES="$STATE/sz-check-tries"
LOG="$STATE/sz-check.log"

# Hash of every tracked and untracked file, so a turn that changed nothing skips the checks.
tree_hash() {
    local index
    index="$(mktemp)" || return 1
    cp "$STATE/index" "$index" && GIT_INDEX_FILE="$index" git add -A && GIT_INDEX_FILE="$index" git write-tree
    local status=$?
    rm -f "$index"
    return $status
}
TREE="$(tree_hash 2>/dev/null)"
[[ -n "$TREE" && "$TREE" == "$(cat "$PASSED" 2>/dev/null)" ]] && exit 0

[[ "$(field stop_hook_active)" == "True" ]] || rm -f "$TRIES" # a new turn starts counting again

if ./tools/check.sh >"$LOG" 2>&1 </dev/null; then
    rm -f "$TRIES"
    echo "$TREE" >"$PASSED"
    exit 0
fi

# A check that cannot pass must not hold the session forever.
echo try >>"$TRIES"
if [[ "$(wc -l <"$TRIES")" -gt 3 ]]; then
    rm -f "$TRIES"
    echo '{"systemMessage": "tools/check.sh still fails after three tries, so Claude stopped with red checks."}'
    exit 0
fi

{
    echo "tools/check.sh failed (full log: $LOG):"
    tail -n 80 "$LOG" | tail -c 8000
    echo "Fix the cause. If a check is wrong or you cannot reach something it needs, say what is blocking you instead of working around it."
} >&2
exit 2
