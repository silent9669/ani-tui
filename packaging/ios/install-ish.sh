#!/bin/sh
# Installs ani-tui in iSH, the Alpine Linux shell for iPhone and iPad.
# Usage: apk add curl && curl -fsSL https://github.com/silent9669/ani-tui/releases/latest/download/install-ish.sh | sh
set -eu

URL="https://github.com/silent9669/ani-tui/releases/latest/download/ani-tui-linux-i686.tar.gz"

command -v curl >/dev/null 2>&1 || apk add -q curl
echo "[ani-tui] Downloading"
curl -fsSL "$URL" | tar -xz -C /usr/local/bin ani-tui
chmod +x /usr/local/bin/ani-tui
echo "[ani-tui] Installed $(/usr/local/bin/ani-tui --version)"
cat <<'NOTE'

Episodes play in Safari: ani-tui prints a link, open it.
iOS pauses iSH in the background, which stops the video. Before watching,
run this once per session and allow location access when asked:

    cat /dev/location > /dev/null &

Then start with: ani-tui
NOTE
