#!/usr/bin/env bash
# Build ctxfiles in release mode and install it as a COPY (never a symlink into this checkout) in a bin
# directory on PATH (default ~/.local/bin). The tool must keep working while the checkout is mid-edit or on another
# branch, so the installed file is independent of it.
set -euo pipefail
bin="${1:-$HOME/.local/bin}"
case "$bin" in */bin) ;; *) echo "install.sh: bin directory must end in /bin (cargo installs to <root>/bin): $bin" >&2; exit 2;; esac
mkdir -p "$bin"
here="$(cd "$(dirname "$0")" && pwd)"
# Injected so `ctxfiles --version` reports the checkout it was built from, not the one on disk now.
sha=$(git -C "$here" rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ -n "$(git -C "$here" status --porcelain 2>/dev/null)" ]; then sha="$sha-dirty"; fi
# cargo install replaces an existing file; an old symlink is removed first so the link target is never written through.
if [ -L "$bin/ctxfiles" ]; then rm "$bin/ctxfiles"; fi
(cd "$here" && CTXFILES_BUILD_SHA="$sha" CTXFILES_BUILD_DATE="$(date +%Y-%m-%d)" cargo install --path . --root "${bin%/bin}" --locked --force --quiet)
echo "installed $bin/ctxfiles (copy, built from $sha): $("$bin/ctxfiles" --version 2>&1 | head -1)"

