//! `eprintln!` for a program that may outlive whoever reads it. Rust's own
//! ends the thread when its line can't be written, and that happens: the
//! terminal HushMic was started in is gone, or the reader of its pipe. This
//! one lets the line go.

/// In the place of Rust's own. A crate takes it with
/// `#[macro_use(eprintln)] extern crate hushmic;`.
#[macro_export]
macro_rules! eprintln {
    ($($line:tt)*) => {
        $crate::print::line(::std::format_args!($($line)*))
    };
}

pub fn line(text: std::fmt::Arguments) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{text}");
}

#[cfg(test)]
mod tests {
    /// A pipe nobody reads any more: the line is lost, and nothing else.
    #[test]
    fn a_line_nobody_can_read_ends_nothing() {
        const CHILD: &str = "HUSHMIC_TEST_LOST_LINE";
        if std::env::var_os(CHILD).is_some() {
            // the reader has gone by now
            std::io::Read::read(&mut std::io::stdin(), &mut [0]).unwrap();
            eprintln!("nobody reads this: {}", 1);
            std::process::exit(7);
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "print::tests::a_line_nobody_can_read_ends_nothing",
            ])
            .env(CHILD, "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stderr.take());
        drop(child.stdin.take());
        assert_eq!(child.wait().unwrap().code(), Some(7));
    }
}
