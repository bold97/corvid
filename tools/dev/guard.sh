#!/usr/bin/env bash
# Fast guard for Corvid: no secrets in source, no reference-client names in shipping code.
# Run by the PostToolUse hook and by tools/dev/check.sh. Keep it fast.
set -euo pipefail

cd "$(dirname "$0")/../.."

fail=0

# Files to scan: tracked files when this is a git repo, otherwise the tree minus build output.
list_files() {
  if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    git ls-files
  else
    find . -type f -not -path './target/*' -not -path './.git/*' \
      -not -path './tools/lab/.dovecot/*'
  fi
}

# 1) Secrets in source/config. Skip docs, specs, fixtures, and markdown where examples live.
while IFS= read -r f; do
  case "$f" in
    docs/*|specs/*|*.md|tools/lab/fixtures/*|target/*|.git/*) continue ;;
  esac
  [ -f "$f" ] || continue
  if grep -IqE '(BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{20,}|sk-[A-Za-z0-9]{20,}|xox[baprs]-[A-Za-z0-9-]{10,})' "$f"; then
    echo "guard: possible secret in $f" >&2
    fail=1
  fi
done < <(list_files)

# 2) Reference-client names and assets in shipping code. Docs/specs may name the target; code may
#    not. Add the names you must never ship here.
if [ -d crates ]; then
  if grep -RInE 'foxmail|tencent|腾讯' crates/ 2>/dev/null; then
    echo "guard: reference-client name in shipping code (see above)" >&2
    fail=1
  fi
  if find crates -iname '*foxmail*' -o -iname '*tencent*' | grep -q .; then
    echo "guard: reference-client asset name under crates/" >&2
    fail=1
  fi
fi

exit "$fail"
