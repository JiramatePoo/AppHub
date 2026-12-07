//! Output clean-up and display width.

/// Lines of winget output without ANSI escapes, spinner redraws (`\r`), spinner-only lines and progress bars.
pub fn clean_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split('\n') {
        let mut l = strip_ansi(raw.trim_end_matches('\r'));
        if let Some(i) = l.rfind('\r') {
            l = l[i + 1..].to_string();
        }
        let t = l.trim();
        let spinner = matches!(t, "-" | "\\" | "|" | "/");
        let progress = l.contains('\u{2588}') || l.contains('\u{2592}');
        if !spinner && !progress {
            out.push(l);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out
}

fn strip_ansi(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' && it.peek() == Some(&'[') {
            it.next();
            for d in it.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            o.push(c);
        }
    }
    o
}

/// Terminal display width of a character as winget pads columns: combining marks 0, East Asian wide/fullwidth and
/// emoji 2, everything else 1.
pub fn char_width(c: char) -> usize {
    let u = c as u32;
    let combining = matches!(u,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A | 0x064B..=0x065F
        | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E | 0x0EB1 | 0x0EB4..=0x0EBC | 0x0EC8..=0x0ECD
        | 0x200B..=0x200F | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F);
    if combining || u < 0x20 {
        return 0;
    }
    let wide = matches!(u,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide { 2 } else { 1 }
}

/// Display width of a string.
pub fn width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_spinners_and_progress() {
        let raw = "\u{1b}[2K   - \r   \\ \r\nFound 7-Zip [7zip.7zip]\r\n  \u{2588}\u{2588}\u{2588}\u{2592}\u{2592}  1 MB / 2 MB\r\n-\r\nDone\r\n\r\n";
        assert_eq!(
            clean_lines(raw),
            vec!["Found 7-Zip [7zip.7zip]".to_string(), "Done".to_string()]
        );
    }

    #[test]
    fn widths() {
        assert_eq!(width("Git"), 3);
        assert_eq!(width("เกมส์"), 4, "thanthakhat U+0E4C is zero width");
        assert_eq!(width("กิ๊ก"), 2);
        assert_eq!(width("日本"), 4);
        assert_eq!(width("…"), 1);
    }
}
