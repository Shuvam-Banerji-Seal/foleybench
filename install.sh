#!/bin/sh
# Installs Foleybench for the current user, or for everyone with PREFIX=/usr/local.
# Build first with: cargo build --release
set -eu
cd "$(dirname "$0")"
prefix=${PREFIX:-$HOME/.local}
binary=${BINARY:-target/release/foleybench}
if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$prefix/bin/foleybench" "$prefix/share/applications/foleybench.desktop" "$prefix/share/mime/packages/foleybench.xml" \
        "$prefix/share/icons/hicolor/scalable/apps/foleybench.svg" "$prefix/share/icons/hicolor/256x256/apps/foleybench.png" \
        "$prefix/share/metainfo/io.github.shuvam_banerji_seal.foleybench.metainfo.xml"
    echo "Removed. Your projects and settings are still there."
    exit 0
fi
[ -x "$binary" ] || { echo "Build it first: cargo build --release" >&2; exit 1; }
install -Dm755 "$binary" "$prefix/bin/foleybench"
install -Dm644 data/foleybench.desktop "$prefix/share/applications/foleybench.desktop"
install -Dm644 data/foleybench.xml "$prefix/share/mime/packages/foleybench.xml"
install -Dm644 data/io.github.shuvam_banerji_seal.foleybench.metainfo.xml "$prefix/share/metainfo/io.github.shuvam_banerji_seal.foleybench.metainfo.xml"
install -Dm644 assets/icon.svg "$prefix/share/icons/hicolor/scalable/apps/foleybench.svg"
install -Dm644 assets/icon-256.png "$prefix/share/icons/hicolor/256x256/apps/foleybench.png"
if [ -z "${DESTDIR:-}" ]; then
    command -v update-mime-database >/dev/null && update-mime-database "$prefix/share/mime" 2>/dev/null || true
    command -v update-desktop-database >/dev/null && update-desktop-database "$prefix/share/applications" 2>/dev/null || true
fi
echo "Installed to $prefix/bin/foleybench"
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "Note: $prefix/bin is not in your PATH." ;; esac
command -v ffmpeg >/dev/null || echo "Note: install ffmpeg to use video and formats such as MP3."
