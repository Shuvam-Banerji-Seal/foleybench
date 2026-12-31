#!/bin/sh
# Makes a tar archive and a Debian package of each app in dist/, from the
# release build.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf dist
mkdir -p dist
common="libc6 (>= 2.39), libstdc++6, libasound2t64 | libasound2, libpipewire-0.3-0t64 | libpipewire-0.3-0, libxkbcommon0, libwayland-client0, libdbus-1-3"

for app in foleybench speaker-eq; do
    if [ $app = foleybench ]; then
        icon=icon
        needs=$common
        likes="ffmpeg, mesa-vulkan-drivers"
        about="Put sound to motion graphics
 A multitrack audio editor for motion designers, with a video preview,
 built-in effects and a maker for whooshes, hits and clicks."
    else
        icon=speaker-eq
        # Older versions of WirePlumber cannot put it in front of a speaker.
        needs="$common, pipewire, wireplumber (>= 0.5)"
        likes="mesa-vulkan-drivers"
        about="Equaliser for everything your speakers play
 Sits in front of a speaker or headphones, with settings for each of them,
 presets, a limiter, and a window that shows the sound."
    fi
    name=$app-$version-x86_64-linux
    mkdir -p "dist/$name/target/release" "dist/$name/assets" "dist/$name/data"
    cp target/release/$app "dist/$name/target/release/"
    cp install.sh LICENSE README.md "dist/$name/"
    cp data/$app.* "dist/$name/data/"
    [ $app = foleybench ] && cp data/*.metainfo.xml "dist/$name/data/"
    cp assets/$icon.svg assets/$icon-256.png "dist/$name/assets/"
    tar -C dist -czf "dist/$name.tar.gz" "$name"
    rm -rf "dist/$name"

    deb=dist/deb
    PREFIX=$deb/usr DESTDIR=yes ./install.sh $app >/dev/null
    mkdir -p $deb/DEBIAN $deb/usr/share/doc/$app
    cp LICENSE $deb/usr/share/doc/$app/copyright
    cat > $deb/DEBIAN/control <<END
Package: $app
Version: $version
Architecture: amd64
Maintainer: Shuvam Banerji Seal <shuvam-banerji-seal@users.noreply.github.com>
Section: sound
Priority: optional
Depends: $needs
Recommends: $likes
Homepage: https://github.com/Shuvam-Banerji-Seal/foleybench
Description: $about
END
    dpkg-deb --root-owner-group --build $deb "dist/${app}_${version}_amd64.deb" >/dev/null
    rm -rf $deb
done
ls -la dist
