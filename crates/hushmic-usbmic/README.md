# hushmic-usbmic

The microphone [HushMic](https://github.com/Fovty/HushMic) gives other apps on
Windows: a USB Audio 1.0 device (one channel, 48 kHz, 16 bits) that exists
only in software. HushMic plays the device itself and speaks USB/IP to the
signed driver of [usbip-win2](https://github.com/vadimgrn/usbip-win2) on the
same computer.

| | |
| --- | --- |
| [src/device.rs](src/device.rs) | USB ids, descriptors, answers to control requests |
| [src/session.rs](src/session.rs), [src/clock.rs](src/clock.rs) | the device's answers, at the time a real microphone gives them |
| [src/wire.rs](src/wire.rs), [src/layout.rs](src/layout.rs) | USB/IP, and what the driver is asked |
| [src/win](src/win) | on Windows: the driver, plugging in and out, the sound |

With the driver installed, `cargo run --example wav-mic -- --help` says how to
plug in a microphone that plays a WAV file.

## License

MIT ([LICENSE-MIT](../../LICENSE-MIT)) or Apache-2.0
([LICENSE-APACHE](../../LICENSE-APACHE)), at your option.

Some files follow other projects, both under the MIT License, and say so at
their top:

- [airhand-dock](https://github.com/sqlpxc/airhand-dock) ([license](../hushmic/licenses/airhand-dock.txt)):
  `src/layout.rs`, `src/win/host.rs`, `src/win/peer.rs`
- [HIDMaestro](https://github.com/hifihedgehog/HIDMaestro) ([license](../hushmic/licenses/hidmaestro.txt)):
  `src/win/setup.rs`

The driver is not part of this crate. HushMic's setup brings it unchanged:
[packaging/windows/usbip-win2](../../packaging/windows/usbip-win2)
(BSD 2-Clause).
