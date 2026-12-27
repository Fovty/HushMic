#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

# Puts a built HushMic into its Flatpak (called by the manifest). A Flatpak
# exports only names that start with its app id, so the entries for the menu
# and the icons get it here.
set -eu
cd "$(dirname "$0")/../.."
id=$FLATPAK_ID
share=$FLATPAK_DEST/share

install -Dm755 target/release/hushmic -t "$FLATPAK_DEST/bin"
install -Dm644 target/release/libdpdfnet_ladspa.so -t "$FLATPAK_DEST/lib/ladspa"
install -Dm644 packaging/flatpak/50-hushmic-manager.conf -t "$share/pipewire/client.conf.d"
install -Dm644 "packaging/flatpak/$id.metainfo.xml" -t "$share/metainfo"

entry() {
  install -Dm644 "packaging/$1" "$share/applications/$2"
  sed -i "s/^Icon=hushmic$/Icon=$id/" "$share/applications/$2"
}
entry hushmic.desktop "$id.desktop"
entry hushmic-clean.desktop "$id.Clean.desktop"

icons=packaging/tray/hicolor
find "$icons" -type f -name 'hushmic*' | while read -r icon; do
  name=${icon##*/}
  dir=${icon%/*}
  install -Dm644 "$icon" "$share/icons/hicolor/${dir#"$icons"/}/$id${name#hushmic}"
done
