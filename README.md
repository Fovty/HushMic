<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/hushmic-header-dark.svg">
    <img src="docs/img/hushmic-header-light.svg" alt="HushMic: noise suppression for Linux and Windows" width="420">
  </picture>
</h1>

<p align="center">
  Removes keyboard, fan and background noise from your microphone in real time.<br>
  Open source, runs on your CPU, and your audio never leaves the machine.
</p>

<p align="center">
  <a href="https://hushmic.org"><b>hushmic.org</b></a> · <a href="#install">install</a> · <a href="https://hushmic.org/clean">clean a file in your browser</a> · <a href="docs/usage.md">docs</a>
</p>

<p align="center">
  <a href="https://github.com/Fovty/hushmic/releases"><img src="https://img.shields.io/github/v/release/Fovty/hushmic?sort=semver" alt="Release"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="License"></a>
  <a href="https://github.com/Fovty/hushmic/actions/workflows/release.yml"><img src="https://github.com/Fovty/hushmic/actions/workflows/release.yml/badge.svg" alt="Build"></a>
  <a href="https://ko-fi.com/fovty"><img src="https://img.shields.io/badge/Ko--fi-support-ff5e5b?logo=ko-fi&logoColor=white" alt="Support on Ko-fi"></a>
</p>

Pick **HushMic** as the microphone in Zoom, Google Meet, Microsoft Teams, Discord, OBS or your browser, and they hear your voice without the keyboard, the fan or the people behind you. It also cleans recordings you already have, audio or video.

## Demo

Each clip plays the noisy input, then the same audio cleaned by HushMic.

<table>
<tr>
<td align="center"><b>Keyboard</b></td>
<td align="center"><b>Fan / AC hum</b></td>
<td align="center"><b>Café chatter</b></td>
</tr>
<tr>
<td><video src="https://github.com/user-attachments/assets/9cc7abe4-26fc-440f-88da-b86ef33df142" controls width="280"></video></td>
<td><video src="https://github.com/user-attachments/assets/d4b396a7-d980-4e0d-bac2-2a119debd768" controls width="280"></video></td>
<td><video src="https://github.com/user-attachments/assets/f4cd4504-d49a-4a46-95c2-01e56cd2d268" controls width="280"></video></td>
</tr>
</table>

Audio sources and licenses: [docs/demo/ASSETS.md](docs/demo/ASSETS.md).

## Install

### Linux

```bash
curl -fsSL https://raw.githubusercontent.com/Fovty/hushmic/main/scripts/install.sh | sudo sh
```

Works on any x86-64 distro with PipeWire and WirePlumber.

<details>
<summary>Other ways: Debian, Ubuntu, Arch, Fedora, NixOS, AppImage, from source</summary>

**Debian, Ubuntu**

```bash
curl -fsSLO https://github.com/Fovty/hushmic/releases/latest/download/hushmic_amd64.deb
sudo apt install ./hushmic_amd64.deb
```

**Arch** (AUR)

```bash
yay -S hushmic-bin
```

**Fedora** (COPR)

```bash
sudo dnf copr enable fovty/hushmic && sudo dnf install hushmic
```

**NixOS** (flake, builds from source)

```bash
nix run github:Fovty/hushmic-nix -- --tray
```

**AppImage**

```bash
curl -fsSLO https://github.com/Fovty/hushmic/releases/latest/download/hushmic-x86_64.AppImage
chmod +x hushmic-x86_64.AppImage && ./hushmic-x86_64.AppImage --tray
```

**From source**

```bash
git clone https://github.com/Fovty/hushmic && cd hushmic
./scripts/setup-assets.sh && cargo build --release
```

Ubuntu 22.04, Flatpak, custom prefixes, upgrading and uninstalling: [docs/install.md](docs/install.md).

</details>

### Windows 11 (beta)

**[Download the setup](https://github.com/Fovty/hushmic/releases/latest/download/hushmic-windows-x64-setup.exe)** and run it. You need Windows 11 24H2 or newer and an Intel or AMD processor. The setup isn't signed yet, so [Windows may warn you](docs/install.md#what-windows-says-before-it-starts).

## Why DPDFNet

I wanted noise suppression on Linux that matches Krisp and installs like an app. I ran the three demo clips through the candidates and scored the output with DNSMOS P.835 (1 to 5, higher is better):

| Model                             | Overall | Background | Speech |
| --------------------------------- | :-----: | :--------: | :----: |
| **DPDFNet** (HushMic)             | **3.20** | **4.15**  | **3.43** |
| DeepFilterNet 3                   |  2.97   |    3.98    |  3.26  |
| Krisp v9.9.3                      |  2.57   |    3.96    |  2.81  |
| khip (older Krisp model port)     |  2.43   |    3.78    |  2.71  |
| GTCRN                             |  2.42   |    3.71    |  2.76  |
| RNNoise (EasyEffects default)     |  2.01   |    3.93    |  2.60  |
| Unprocessed input                 |  1.49   |    1.48    |  2.01  |

Three clips are not a formal benchmark, but the source audio is public. Method, per-clip numbers and CPU cost: [docs/comparison.md](docs/comparison.md). DPDFNet is a DeepFilterNet-lineage model by Ceva ([paper](https://arxiv.org/abs/2512.16420)).

## FAQ

**Does my audio go anywhere?** No. Everything runs on your own computer and nothing is uploaded.

**What about other voices in the room?** HushMic keeps speech, so a voice from across the room can come through. **Stay on my voice** in Settings keeps voices farther from the microphone out; people right beside you can sound quieter with it.

**Does muting or turning it off drop my call?** No, the call stays connected. On Windows, turning HushMic off unplugs its microphone, and your app may go on with another one. Muting leaves it there.

**How much latency and CPU?** On Linux 80 ms and about a tenth of one CPU core on most Intel and AMD processors since 2015. On Windows the latency is about 90 ms. When the computer gets busy, HushMic switches to a lighter model on its own.

**Can I script it?** Yes, with commands like `hushmic toggle mute`, `hushmic mode off` or `hushmic clean talk.m4a`. On Linux it also runs [as a service](docs/headless.md) without a tray icon. All commands: [docs/usage.md](docs/usage.md).

**Can I use it in EasyEffects?** Yes, on Linux, as the DPDFNet model of its Deep Noise Remover: [how](docs/usage.md#using-the-plugin-in-easyeffects).

**Something doesn't work?** See [docs/troubleshooting.md](docs/troubleshooting.md).

## How it works

HushMic adds a microphone to your system and cleans your real one on the way there. On Linux that is a PipeWire filter chain with the DPDFNet model in a LADSPA plugin; a watchdog brings the microphone back after a PipeWire restart or suspend, and quitting restores your previous default input. On Windows a process of its own cleans the sound and passes it on to a virtual USB microphone. The model code is a plain Rust library, [`hushmic-denoiser`](crates/hushmic-denoiser), that you can embed in your own app.

## Contributing

Bug reports and ideas are welcome in the [issues](https://github.com/Fovty/hushmic/issues). **Copy diagnostics** in Settings › About, or `hushmic --doctor`, gives you a report to attach. Pull requests are welcome too; for anything bigger, open an issue first. Translations happen on [Weblate](https://hosted.weblate.org/projects/hushmic/) ([TRANSLATING.md](TRANSLATING.md)). If HushMic is useful to you, a coffee on [Ko-fi](https://ko-fi.com/fovty) helps keep it maintained.

## License

MIT ([LICENSE-MIT](LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.

What else comes with HushMic, and under which license: in the app under **Settings › About › Licenses**, in the code in [licenses.rs](crates/hushmic/src/ui/licenses.rs).

The model is [DPDFNet](https://github.com/ceva-ip/DPDFNet) by Ceva (Apache-2.0); the native engine is its authors' C runtime, included unmodified. The plugin follows the architecture of [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet). The HushMic microphone on Windows uses the driver of [usbip-win2](https://github.com/vadimgrn/usbip-win2) (BSD 2-Clause). HushMic also works with VB-CABLE: VB-CABLE is a donationware, all participations are welcome. The origin of VB-CABLE : [www.vb-cable.com](https://www.vb-cable.com). Built with [PipeWire](https://pipewire.org), [egui](https://github.com/emilk/egui), [ort](https://github.com/pykeio/ort), [rustfft](https://github.com/ejmahler/RustFFT) and [ksni](https://github.com/iovxw/ksni).
