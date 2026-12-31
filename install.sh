#!/bin/sh
# Installs Foleybench and Speaker EQ for the current user, or for everyone
# with PREFIX=/usr/local. For just one of them: ./install.sh speaker-eq
# Build first with: cargo build --release
set -eu
cd "$(dirname "$0")"
prefix=${PREFIX:-$HOME/.local}
built=${BUILT:-target/release}
remove=
if [ "${1:-}" = "--uninstall" ]; then
    remove=yes
    shift
fi
apps=${*:-foleybench speaker-eq}
meta=io.github.shuvam_banerji_seal.foleybench.metainfo.xml

if [ -n "$remove" ]; then
    for app in $apps; do
        if [ "$app" = speaker-eq ]; then
            systemctl --user disable --now speaker-eq.service 2>/dev/null || true
            "$prefix/bin/speaker-eq" stop 2>/dev/null || true
            rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/speaker-eq.service"
        else
            rm -f "$prefix/share/mime/packages/foleybench.xml" "$prefix/share/metainfo/$meta"
        fi
        rm -f "$prefix/bin/$app" "$prefix/share/applications/$app.desktop" \
            "$prefix/share/icons/hicolor/scalable/apps/$app.svg" "$prefix/share/icons/hicolor/256x256/apps/$app.png"
        echo "Removed $app. Your settings are still there."
    done
    exit 0
fi

for app in $apps; do
    if [ ! -x "$built/$app" ]; then
        # Archives hold one of the two.
        [ $# -eq 0 ] && [ "$app" = speaker-eq ] && [ -x "$built/foleybench" ] && continue
        [ $# -eq 0 ] && [ "$app" = foleybench ] && [ -x "$built/speaker-eq" ] && continue
        echo "Build it first: cargo build --release" >&2
        exit 1
    fi
    icon=$app
    [ "$app" = foleybench ] && icon=icon
    install -Dm755 "$built/$app" "$prefix/bin/$app"
    install -Dm644 "data/$app.desktop" "$prefix/share/applications/$app.desktop"
    install -Dm644 "assets/$icon.svg" "$prefix/share/icons/hicolor/scalable/apps/$app.svg"
    install -Dm644 "assets/$icon-256.png" "$prefix/share/icons/hicolor/256x256/apps/$app.png"
    if [ "$app" = foleybench ]; then
        install -Dm644 data/foleybench.xml "$prefix/share/mime/packages/foleybench.xml"
        install -Dm644 "data/$meta" "$prefix/share/metainfo/$meta"
        command -v ffmpeg >/dev/null || echo "Note: install ffmpeg to use video and formats such as MP3."
    fi
    echo "Installed $prefix/bin/$app"
done
if [ -z "${DESTDIR:-}" ]; then
    command -v update-mime-database >/dev/null && update-mime-database "$prefix/share/mime" 2>/dev/null || true
    command -v update-desktop-database >/dev/null && update-desktop-database "$prefix/share/applications" 2>/dev/null || true
fi
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "Note: $prefix/bin is not in your PATH." ;; esac
