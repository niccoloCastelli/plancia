#!/bin/sh
# Builds Plancia.app for macOS and packs it into a disk image in
# target/dist: plancia-<version>-macos-universal.dmg, for Apple silicon and
# Intel. Run on a Mac with both Rust targets installed:
#
#   rustup target add aarch64-apple-darwin x86_64-apple-darwin
#
# The app is signed ad hoc (it has no Apple developer identity), so macOS
# asks before the first start: see docs/guide.md, "Installing".
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
# The version of the workspace: the first `version = "..."` of Cargo.toml.
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
dist="$root/target/dist"
app="$dist/Plancia.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked -p plancia --target "$target"
done
lipo -create -output "$app/Contents/MacOS/plancia" \
    target/aarch64-apple-darwin/release/plancia target/x86_64-apple-darwin/release/plancia

sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"

# The icon, in the sizes an .icns holds, drawn from its SVG.
iconset="$dist/Plancia.iconset"
rm -rf "$iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    double=$((size * 2))
    cargo run --release --locked -q -p plancia --example render_icon -- \
        assets/logo/plancia-app-icon-macos.svg "$size" "$iconset/icon_${size}x${size}.png"
    cargo run --release --locked -q -p plancia --example render_icon -- \
        assets/logo/plancia-app-icon-macos.svg "$double" "$iconset/icon_${size}x${size}@2x.png"
done
iconutil -c icns -o "$app/Contents/Resources/Plancia.icns" "$iconset"
rm -rf "$iconset"

cp LICENSE "$app/Contents/Resources/LICENSE"
codesign --force --deep --sign - "$app"

image="$dist/plancia-$version-macos-universal.dmg"
stage="$dist/dmg"
rm -rf "$stage" "$image"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "Plancia $version" -srcfolder "$stage" -ov -format UDZO "$image"
rm -rf "$stage"
(cd "$dist" && shasum -a 256 "$(basename "$image")" > SHA256SUMS-macos.txt)
ls -l "$dist"
