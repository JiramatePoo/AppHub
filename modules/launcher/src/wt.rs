//! Windows Terminal command line for opening Claude Code in a folder (rules kept from the old picker, tested there on
//! 2026-11-15 with a folder named `Edge [x] a;b & c's`):
//! - `;` separates wt commands, so a literal one is escaped as `\;`;
//! - a path ending in `\` before the closing quote would escape the quote: `C:\` becomes `C:\.`;
//! - claude.exe is run directly (not through a shell), by full path.

use std::path::Path;

fn wt_quote(p: &str) -> String {
    let mut s = p.replace(';', "\\;");
    if s.ends_with('\\') {
        s.push('.');
    }
    format!("\"{s}\"")
}

/// Arguments for `wt.exe`: `-d "<dir>" "<claude.exe>" [--continue]`.
pub fn wt_args(dir: &Path, claude: &Path, continue_last: bool) -> String {
    let mut s = format!(
        "-d {} {}",
        wt_quote(&dir.to_string_lossy()),
        wt_quote(&claude.to_string_lossy())
    );
    if continue_last {
        s.push_str(" --continue");
    }
    s
}

/// Arguments for the plain-console fallback (claude.exe started directly in the folder).
pub fn console_args(continue_last: bool) -> &'static str {
    if continue_last { "--continue" } else { "" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn claude() -> PathBuf {
        PathBuf::from(r"C:\Users\u\.local\bin\claude.exe")
    }

    #[test]
    fn plain_folder() {
        assert_eq!(
            wt_args(Path::new(r"C:\Works\Smoothie"), &claude(), false),
            r#"-d "C:\Works\Smoothie" "C:\Users\u\.local\bin\claude.exe""#
        );
    }

    #[test]
    fn semicolon_is_escaped_and_brackets_kept() {
        assert_eq!(
            wt_args(Path::new(r"C:\Works\Edge [x] a;b & c's"), &claude(), false),
            r#"-d "C:\Works\Edge [x] a\;b & c's" "C:\Users\u\.local\bin\claude.exe""#
        );
    }

    #[test]
    fn trailing_backslash_never_escapes_the_quote() {
        assert!(wt_args(Path::new(r"C:\"), &claude(), false).starts_with(r#"-d "C:\." "#));
        assert!(wt_args(Path::new(r"D:\a\"), &claude(), false).starts_with(r#"-d "D:\a\." "#));
    }

    #[test]
    fn thai_and_continue() {
        assert_eq!(
            wt_args(Path::new(r"C:\Works\โปรเจกต์"), &claude(), true),
            r#"-d "C:\Works\โปรเจกต์" "C:\Users\u\.local\bin\claude.exe" --continue"#
        );
        assert_eq!(console_args(true), "--continue");
        assert_eq!(console_args(false), "");
    }
}
