// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Windows: the icon, the version and the manifest inside `hushmic.exe`
//! (`res/`), compiled with the resource compiler of the Windows SDK, which
//! also brings the libraries the program links. Nothing anywhere else.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    resources::build();
}

#[cfg(windows)]
mod resources {
    use std::env::var;
    use std::path::Path;
    use std::process::Command;

    pub fn build() {
        println!("cargo:rerun-if-changed=res");
        let out = var("OUT_DIR").unwrap();
        let number = |part| var(format!("CARGO_PKG_VERSION_{part}")).unwrap();
        std::fs::write(
            Path::new(&out).join("version.h"),
            format!(
                "#define VERSION_NUMBERS {},{},{},0\n#define VERSION_TEXT \"{}\"\n",
                number("MAJOR"),
                number("MINOR"),
                number("PATCH"),
                var("CARGO_PKG_VERSION").unwrap()
            ),
        )
        .unwrap();

        let rc = find_msvc_tools::find_windows_sdk(&var("CARGO_CFG_TARGET_ARCH").unwrap())
            .and_then(|sdk| sdk.path().map(|d| d.join("rc.exe")).find(|p| p.is_file()))
            .expect("no Windows SDK with rc.exe found (it comes with Visual Studio's build tools)");
        let compiled = Path::new(&out).join("hushmic.res");
        let run = Command::new(&rc)
            .args(["/nologo", "/i", &out, "/fo"])
            .arg(&compiled)
            .arg("hushmic.rc")
            .current_dir("res")
            .output()
            .unwrap_or_else(|e| panic!("{}: {e}", rc.display()));
        assert!(
            run.status.success(),
            "{}: {}\n{}{}",
            rc.display(),
            run.status,
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        println!("cargo:rustc-link-arg-bins={}", compiled.display());
    }
}
