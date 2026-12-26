// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Installs and removes the USB microphone's driver, as `hushmic.exe driver`
//! does, for tests of the driver alone. Needs administrator rights.
//!
//! `usb-driver state | install FOLDER | remove`

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use hushmic_usbmic::driver;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let start = std::time::Instant::now();
    let state = match args[..] {
        ["state"] => {
            println!("something of HushMic's is there: {}", driver::is_ours());
            Ok(driver::state())
        }
        ["install", folder] => driver::install(folder.as_ref()),
        ["remove"] => driver::remove(),
        _ => {
            eprintln!("usb-driver state | install FOLDER | remove");
            return 2.into();
        }
    };
    let took = start.elapsed().as_secs_f32();
    match state {
        Ok(state) => println!("{state:?} ({took:.1} s)"),
        Err(e) => {
            println!("{:?}: {e} ({took:.1} s)", e.kind());
            return 1.into();
        }
    }
    0.into()
}

#[cfg(not(windows))]
fn main() {}
