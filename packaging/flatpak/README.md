# HushMic as a Flatpak

For everyone who gets their apps as Flatpaks, and for systems with a read-only
`/usr` (Silverblue, Kinoite, Bazzite, SteamOS).

- `io.github.fovty.HushMic.yml`: the manifest, pinned to the latest release
- `cargo-sources.json`: the crates, for a build without a network
- `install.sh`: puts what was built, the icons and the licences into the Flatpak
  (called by the manifest)
- `50-hushmic-manager.conf`: lets the sandbox set the default microphone
- `io.github.fovty.HushMic.metainfo.xml`: the entry in app stores
- `flathub.json`: for Flathub, x86-64 only

## Build

```bash
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user flathub org.flatpak.Builder
flatpak run --command=flathub-build org.flatpak.Builder --install \
    packaging/flatpak/io.github.fovty.HushMic.yml
flatpak run io.github.fovty.HushMic
```

This builds the release the manifest names. Take the manifest from the `main`
branch: the one inside a release still names the release before it. For the
working tree, commit and replace the last module's source with `type: git`,
`url: file:///…` and `branch: …`.

Bundle for another machine:
`flatpak build-bundle repo hushmic.flatpak io.github.fovty.HushMic`.

After a `Cargo.lock` change, regenerate the crate list with
`python3 scripts/cargo-sources.py Cargo.lock packaging/flatpak/cargo-sources.json`
(the same output as
[flatpak-cargo-generator](https://github.com/flatpak/flatpak-builder-tools/tree/master/cargo)
while every crate comes from crates.io). After a change to the manifest or the
metainfo, run the linter:
`flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest|appstream <file>`.

## How the sandboxed app works

As a native install does: HushMic starts two `pipewire -c` programs, one that
hosts the noise suppression (`module-filter-chain`) and one that carries
`hushmic_source` through its restarts. They talk to the host's PipeWire over
its socket. The runtime has neither the `pipewire` program nor that module, so
the manifest builds PipeWire, and removes what HushMic does not use of it
(`cleanup`). `50-hushmic-manager.conf` gives the clients the `Manager`
category; without it WirePlumber silently drops what a Flatpak writes, and
HushMic could not become the default microphone.

There is no ONNX Runtime in the Flatpak, only HushMic's native engine. It needs
AVX2 and FMA; on an older processor HushMic says so.

What the sandbox changes is documented where the code deals with it: the tray
and its icons (`traylink.rs`, `tray.rs`), autostart through the Background
portal (`portal.rs`), notifications through their portal (`notify/portal.rs`)
and the clicks on them (`application.rs`), the version of the host's PipeWire
(`pipewire.rs`), and the lock and sockets in
`$XDG_RUNTIME_DIR/app/$FLATPAK_ID` (`lock.rs`).

Files needs nothing beyond the runtime: Opus decodes through its libopus, Save
writes through its `ffmpeg`. The files come and go through the file chooser
portal. A sandbox sees only the files it was given, so cleaned files go into a
folder the user chooses once (`files_folder` in the config) rather than next to
the original.

## Host compatibility

- The host needs PipeWire 0.3.72 or newer. Older servers (Debian 12, Ubuntu
  22.04) announce a port's mix later than today's clients expect and never
  fill `clock.target_rate`: no sound would flow. HushMic says so there and
  does not start its microphone; the native packages work on them.
- `pw-dump` of hosts older than about 0.3.80 prints invalid JSON while a newer
  client is connected; HushMic repairs it.

## Limitations

- GNOME needs the AppIndicator extension for the tray icon. Without it HushMic
  runs on without one and says so.
- Don't run a native install and the Flatpak at the same time: each has a lock
  of its own, and both would fight over `hushmic_source`.
- Global shortcuts need Plasma 6 or another desktop with the portal for them.
- Notifications and the file chooser need a desktop portal that has them
  (GNOME's, KDE's or GTK's). On sway, Hyprland and the like install
  `xdg-desktop-portal-gtk`.
