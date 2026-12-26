#!/bin/sh
# Measure peak RSS (KiB) for a benchmark binary over a few runs.
# Prefers zsh's time builtin (%M), falling back to Perl wait4.
set -u

bin=${1:?usage: measure.sh <binary> <rss-file> [timeout-seconds]}
rssfile=${2:?usage: measure.sh <binary> <rss-file> [timeout-seconds]}
timeout_s=${3:-30}

if command -v zsh >/dev/null 2>&1 && command -v timeout >/dev/null 2>&1; then
  raw="${rssfile}.raw"
  rm -f "$raw"
  timeout "$timeout_s" zsh -c '
    TIMEFMT="%M"
    for _ in 1 2 3 4 5; do
      time "$1" > /dev/null 2>&1 || exit $?
    done
  ' _ "$bin" 2>"$raw"
  rc=$?
  if [ "$rc" -ne 0 ]; then
    rm -f "$raw"
    exit "$rc"
  fi
  best=$(sort -n "$raw" | head -n 1)
  rm -f "$raw"
  case "$best" in
    ''|*[!0-9]*) exit 125 ;;
  esac
  printf '%s\n' "$best" > "$rssfile"
  exit 0
fi

perl benchmarks/measure.pl "$bin" "$rssfile" "$timeout_s"
