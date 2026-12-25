#!/bin/sh
#
# Sift: build and install the app, link its OpenCode agents and plugins, and
# register the Atlassian MCP server for Jira reads. This keeps the machine
# current when `dot` runs.

set -e

DOTFILES="${DOTFILES:-$HOME/.dotfiles}"
SIFT="$DOTFILES/sift"
OPENCODE="$HOME/.config/opencode"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}"
STATE="${XDG_STATE_HOME:-$HOME/.local/state}"

link() {
  mkdir -p "$(dirname "$2")"
  if [ "$(readlink "$2")" != "$1" ]; then
    rm -f "$2"
    ln -s "$1" "$2"
    echo "  linked $3"
  fi
}

# Sift was called ghd. Its data moves once, and the old path links to the new
# one because saved findings and running reviews name it.
adopt() {
  if [ ! -e "$1" ] || [ -L "$1" ]; then return; fi
  rmdir "$2" 2>/dev/null || true
  if [ -e "$2" ]; then
    echo "  kept $1: $2 already exists"
    return
  fi
  mkdir -p "$(dirname "$2")"
  mv "$1" "$2"
  ln -s "$2" "$1"
  echo "  moved $1 to $2"
}

build_app() {
  target="$CACHE/sift/target"
  (cd "$SIFT/desktop" && mise install -q && mise exec -- cargo build --release --locked --quiet --target-dir "$target")

  # macOS takes the name and the icon in the Dock from the bundle a program runs in.
  bundle="$HOME/Applications/Sift.app"
  contents="$bundle/Contents"
  mkdir -p "$contents/MacOS" "$contents/Resources"
  cp "$SIFT/desktop/Info.plist" "$contents/"
  # Opened from its icon, the app has no shell to take this from. macOS ignores a PATH here.
  plutil -insert LSEnvironment -json "$(jq -n --arg path "$PATH" '{SIFT_PATH: $path}')" "$contents/Info.plist"
  cp "$SIFT/desktop/sift.icns" "$contents/Resources/"
  # It only shows notifications of a signed bundle. A new file leaves a running window its own.
  cp "$target/release/sift" "$contents/MacOS/Sift.new"
  mv -f "$contents/MacOS/Sift.new" "$contents/MacOS/Sift"
  codesign --force --sign - "$bundle" 2>/dev/null
  echo "  installed $bundle"
  # The server runs the same program. A new window replaces it.
  if pgrep -qf 'Sift\.app/Contents/MacOS/Sift( [^ ]+#[0-9]+)?$'; then echo "  reopen Sift to use this version"; fi
}

link_opencode() {
  for file in "$SIFT"/review/agents/*.md; do
    agent=$(basename "$file" .md)
    link "$file" "$OPENCODE/agents/$agent.md" "opencode agent $agent"
  done
  link "$SIFT/review/plugin.ts" "$OPENCODE/plugins/sift-review.ts" "opencode plugin sift-review"
  link "$SIFT/review/progress.ts" "$OPENCODE/plugins/sift-progress.ts" "opencode plugin sift-progress"
  for old in agents/ghd-chat.md agents/ghd-reviewer.md agents/ghd-verifier.md plugins/ghd-progress.ts plugins/ghd-review.ts; do
    if [ -L "$OPENCODE/$old" ]; then rm "$OPENCODE/$old"; fi
  done

  # The background service loads plugins when it starts, and resumes the
  # sessions a restart interrupts.
  loaded="$CACHE/sift/opencode.sum"
  sum=$(cat "$SIFT"/review/*.ts "$SIFT"/review/agents/*.md | shasum)
  if [ "$(cat "$loaded" 2>/dev/null)" != "$sum" ]; then
    if opencode service restart >/dev/null; then
      echo "$sum" >"$loaded"
      echo "  restarted the opencode service"
    else
      echo "  could not restart the opencode service, so it still runs the old plugins"
    fi
  fi

  if ! opencode mcp list 2>/dev/null | grep -q 'atlassian'; then
    opencode mcp add atlassian --global --url https://mcp.atlassian.com/v2/mcp >/dev/null \
      && echo "  registered OpenCode MCP server atlassian (run 'opencode mcp auth atlassian' once)"
  fi
}

if ! command -v mise >/dev/null || ! command -v opencode >/dev/null; then
  echo "  skipped: Sift needs mise and opencode from the Brewfile"
  exit 0
fi

# A failed build leaves everything as it was.
build_app
adopt "$HOME/.local/share/gh-dash-reviews" "$HOME/.local/share/sift/reviews"
adopt "$STATE/ghd" "$STATE/sift"
adopt "$CACHE/ghd/attachments" "$CACHE/sift/attachments"
rm -rf "$CACHE/ghd/Sift.app"
link_opencode
