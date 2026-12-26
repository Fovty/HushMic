# usbip-win2 0.9.8.1: the driver of the HushMic microphone

Four files of [usbip-win2](https://github.com/vadimgrn/usbip-win2), release 0.9.8.1 (x64), unchanged. BSD-2-Clause, see `LICENSE.txt`: it goes with every copy of them.

| File | What it is |
|---|---|
| `usbip2_ude.inf`, `usbip2_ude.sys`, `usbip2_ude.cat` | the virtual USB host controller (`ROOT\USBIP_WIN2\UDE`, DriverVer 12.1.30.403) |
| `usbip2_filter.sys` | tells the controller when Windows switches a device's interface, and gives it the bus' time |

They come from the project's own setup program, `USBip-0.9.8.1-x64.exe` (SHA-256 `38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a`): it ran on Windows 11, and the files were copied from the folders Windows keeps drivers in (`C:\Windows\System32\DriverStore\FileRepository\usbip2_ude.inf_amd64_…` and `usbip2_filter.inf_amd64_…`). `SHA256SUMS` has their hashes, and the crate `hushmic-usbmic` (`src/win/setup.rs`) accepts no others.

Checked on Windows 11 with `signtool verify /kp`: the catalogue, and with it the INF and `usbip2_ude.sys`, is signed by "Microsoft Windows Hardware Compatibility Publisher", and `usbip2_filter.sys` carries a signature by the same (its second one, index 1), time stamped 2026-09-26.

Why not the setup program itself: it puts the filter on every USB 3 hub of the computer and restarts them with all that hangs on them, adds a scheduled task that detaches every program's devices when Windows shuts down, and wants a restart. HushMic puts the filter on the virtual hub only.

A new release means: new files here, their hashes in `src/win/setup.rs`, their DriverVer in `src/driver.rs`, and the lengths of its requests in `src/layout.rs`.
