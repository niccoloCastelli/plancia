#!/bin/sh
# Installs Plancia from the unpacked archive: the program, its entry in
# the applications menu and its icon. Without an argument it installs for
# you alone, under ~/.local; with a prefix (for example /usr/local, as
# root) for every user.
#
#   ./install.sh [PREFIX]
#   ./install.sh --uninstall [PREFIX]
set -eu

here=$(cd "$(dirname "$0")" && pwd)
uninstall=false
if [ "${1:-}" = "--uninstall" ]; then
    uninstall=true
    shift
fi
prefix=${1:-"$HOME/.local"}

bin="$prefix/bin/plancia"
desktop="$prefix/share/applications/plancia.desktop"
icon="$prefix/share/icons/hicolor/scalable/apps/plancia.svg"

if $uninstall; then
    rm -f "$bin" "$desktop" "$icon"
    echo "Removed Plancia from $prefix. Your settings in ~/.config/plancia were left alone."
    exit 0
fi

install -Dm755 "$here/bin/plancia" "$bin"
install -Dm644 "$here/share/applications/plancia.desktop" "$desktop"
install -Dm644 "$here/share/icons/hicolor/scalable/apps/plancia.svg" "$icon"
# The menu starts the program by its full path, so it is found even when
# the prefix's bin folder is not on the PATH.
sed -i "s|^Exec=plancia\$|Exec=$bin|" "$desktop"
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true
fi
echo "Installed Plancia in $prefix. Start it from the applications menu, or run $bin"
