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

# The licences of what HushMic brings along: the noise engine, the clipboard
# library, the font and the icons. Its own two are taken by flatpak-builder.
licenses=$share/licenses/$id/hushmic
install -Dm644 crates/hushmic-denoiser/native/LICENSE "$licenses/LICENSE-DPDFNet"
install -Dm644 vendor/smithay-clipboard/LICENSE "$licenses/LICENSE-smithay-clipboard"
install -Dm644 crates/hushmic/licenses/OFL-Geist.txt "$licenses/LICENSE-Geist"
install -Dm644 crates/hushmic/licenses/ISC-Lucide.txt "$licenses/LICENSE-Lucide"

entry() {
  install -Dm644 "packaging/$1" "$share/applications/$2"
  desktop-file-edit --set-icon="$id" "$share/applications/$2"
}
entry hushmic.desktop "$id.desktop"
entry hushmic-clean.desktop "$id.Clean.desktop"

# The app's icon, then the tray's five states: in colour, and symbolic for the
# desktops that colour them. The tray has none in 128x128: 256x256 serves it.
icon() {
  install -Dm644 "packaging/tray/hicolor/$1/hushmic$2" "$share/icons/hicolor/$1/$id$2"
}
for size in 16 22 24 32 48 64 128 256 512; do
  icon "${size}x$size/apps" .png
done
icon scalable/apps .svg
for state in '' -off -bypass -mute -error; do
  for size in 16 22 24 32 48 64 256; do
    icon "${size}x$size/status" "-tray$state.png"
  done
  for dir in 16x16 16x16@2 22x22 22x22@2 24x24 24x24@2 scalable; do
    icon "$dir/status" "-mono$state-symbolic.svg"
  done
done
