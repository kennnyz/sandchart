#!/bin/sh
# Installs the latest Sandchart release on macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/kennnyz/sandchart/main/install.sh | sh
#
# The builds are not signed with an Apple certificate. macOS checks an app with
# Gatekeeper only when the file carries the quarantine flag, which browsers set
# and curl does not, so an app installed this way opens without a warning.
# The archive is checked against the release's SHA256SUMS before it is installed.
# It goes to /Applications, or ~/Applications when that is not writable;
# set SANDCHART_INSTALL_DIR to choose another folder.
set -eu

REPO="kennnyz/sandchart"
BASE="https://github.com/$REPO/releases/latest/download"

fail() {
	echo "sandchart: $*" >&2
	exit 1
}

[ "$(uname -s)" = "Darwin" ] || fail "this script is for macOS. Other systems: https://github.com/$REPO/releases/latest"

# uname -m says x86_64 inside Rosetta, so ask the hardware.
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = "1" ]; then
	target="aarch64-apple-darwin"
else
	target="x86_64-apple-darwin"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Finding the latest release..."
curl -fsSL "$BASE/SHA256SUMS" -o "$tmp/SHA256SUMS" || fail "cannot download SHA256SUMS"
line=$(grep "  Sandchart_[^ ]*_$target\.app\.tar\.gz\$" "$tmp/SHA256SUMS" || true)
[ -n "$line" ] || fail "the latest release has no build for $target"
file=${line#*  }
version=${file#Sandchart_}
version=${version%%_*}

echo "Downloading Sandchart $version ($target)..."
curl -fL --progress-bar "$BASE/$file" -o "$tmp/$file" || fail "cannot download $file"
(cd "$tmp" && echo "$line" | shasum -a 256 -c - >/dev/null) || fail "checksum mismatch for $file, nothing was installed"

mkdir "$tmp/app"
tar -xzf "$tmp/$file" -C "$tmp/app"
[ -d "$tmp/app/Sandchart.app" ] || fail "the archive has no Sandchart.app"

if [ -n "${SANDCHART_INSTALL_DIR:-}" ]; then
	dest="$SANDCHART_INSTALL_DIR"
	mkdir -p "$dest"
elif [ -w /Applications ]; then
	dest="/Applications"
else
	dest="$HOME/Applications"
	mkdir -p "$dest"
fi

if pgrep -fq "$dest/Sandchart.app/Contents/MacOS/"; then
	fail "Sandchart is running. Quit it and run this command again."
fi

rm -rf "$dest/Sandchart.app"
mv "$tmp/app/Sandchart.app" "$dest/Sandchart.app"

echo "Installed Sandchart $version to $dest/Sandchart.app"
echo "Open it from Launchpad or run: open \"$dest/Sandchart.app\""
