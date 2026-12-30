#!/bin/sh
set -eu
cd "$(dirname "$0")"
export PATH="$HOME/.blood/bin:$PATH"
if [ "${1:-}" != --build-only ] && ! command -v blood >/dev/null; then
  installer=$(mktemp)
  trap 'rm -f "$installer"' EXIT
  curl -fsSL https://blood-lang.org/install.sh -o "$installer"
  sh "$installer"
fi
blood build -o "papercut.$$"
mv -f "papercut.$$" papercut
