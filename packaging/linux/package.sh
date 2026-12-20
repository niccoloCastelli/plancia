#!/bin/sh
# Builds the Linux packages of Plancia into target/dist:
#
#   plancia-<version>-<arch>-linux.tar.gz   the program with install.sh
#   plancia_<version>_<arch>.deb            Debian, Ubuntu (needs cargo-deb)
#   plancia-<version>-1.<arch>.rpm          Fedora, openSUSE (needs cargo-generate-rpm)
#
# A package whose tool is not installed is skipped, and said so. Run from
# anywhere inside the repository.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
# The version of the workspace: the first `version = "..."` of Cargo.toml.
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
arch=$(uname -m)
dist="$root/target/dist"
mkdir -p "$dist"

cargo build --release --locked -p plancia

# The archive.
name="plancia-$version-$arch-linux"
stage="$dist/$name"
rm -rf "$stage"
install -Dm755 target/release/plancia "$stage/bin/plancia"
install -Dm644 packaging/linux/plancia.desktop "$stage/share/applications/plancia.desktop"
install -Dm644 assets/logo/plancia-app-icon-linux.svg "$stage/share/icons/hicolor/scalable/apps/plancia.svg"
install -Dm755 packaging/linux/install.sh "$stage/install.sh"
install -Dm644 LICENSE "$stage/LICENSE"
install -Dm644 README.md "$stage/README.md"
install -Dm644 docs/guide.md "$stage/docs/guide.md"
install -Dm644 docs/automations.md "$stage/docs/automations.md"
install -Dm644 assets/README.md "$stage/THIRD-PARTY.md"
for licence in assets/fonts/hanken-grotesk/OFL.txt assets/fonts/jetbrains-mono/OFL.txt assets/icons/LICENSE; do
    install -Dm644 "$licence" "$stage/licenses/$(echo "$licence" | tr / -)"
done
tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"
rm -rf "$stage"
echo "built $dist/$name.tar.gz"

if cargo deb --version >/dev/null 2>&1; then
    cargo deb --no-build --locked -p plancia --output "$dist"
else
    echo "skipped the .deb: cargo-deb is not installed (cargo install cargo-deb)"
fi

if cargo generate-rpm --version >/dev/null 2>&1; then
    cargo generate-rpm -p crates/plancia --output "$dist"
else
    echo "skipped the .rpm: cargo-generate-rpm is not installed (cargo install cargo-generate-rpm)"
fi

(cd "$dist" && sha256sum plancia* > SHA256SUMS-linux-"$arch".txt)
ls -l "$dist"
