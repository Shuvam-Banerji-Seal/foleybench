#!/bin/sh
# Makes a tar archive and a Debian package in dist/ from the release build.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf dist
mkdir -p dist
name=foleybench-$version-x86_64-linux
mkdir -p "dist/$name/target/release"
cp target/release/foleybench "dist/$name/target/release/"
cp -r data install.sh LICENSE README.md "dist/$name/"
mkdir "dist/$name/assets"
cp assets/icon.svg assets/icon-256.png "dist/$name/assets/"
tar -C dist -czf "dist/$name.tar.gz" "$name"
rm -rf "dist/$name"

deb=dist/deb
PREFIX=$deb/usr DESTDIR=yes ./install.sh >/dev/null
mkdir -p $deb/DEBIAN $deb/usr/share/doc/foleybench
cp LICENSE $deb/usr/share/doc/foleybench/copyright
cat > $deb/DEBIAN/control <<END
Package: foleybench
Version: $version
Architecture: amd64
Maintainer: Shuvam Banerji Seal <shuvam-banerji-seal@users.noreply.github.com>
Section: sound
Priority: optional
Depends: libc6 (>= 2.39), libstdc++6, libdbus-1-3, libasound2t64 | libasound2, libpipewire-0.3-0t64 | libpipewire-0.3-0, libxkbcommon0, libwayland-client0
Recommends: ffmpeg, mesa-vulkan-drivers
Homepage: https://github.com/Shuvam-Banerji-Seal/foleybench
Description: Put sound to motion graphics
 A multitrack audio editor for motion designers, with a video preview,
 built-in effects and a maker for whooshes, hits and clicks.
END
dpkg-deb --root-owner-group --build $deb "dist/foleybench_${version}_amd64.deb" >/dev/null
rm -rf $deb
ls -la dist
