//! The letter shown on a tile without an icon: first grapheme of the name, uppercased. Thai leading vowels
//! (U+0E40-U+0E44) are written before the consonant, so they are skipped to show the consonant.

fn is_combining(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'          // combining diacritics
        | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' // Thai above/below marks and tones
        | '\u{FE00}'..='\u{FE0F}'        // variation selectors (emoji presentation)
        | '\u{1F3FB}'..='\u{1F3FF}'      // skin tone modifiers
        | '\u{20E3}')
}

/// Tile letter for `name`; `"?"` for an empty name.
pub fn letter(name: &str) -> String {
    let cs: Vec<char> = name.chars().collect();
    if cs.is_empty() {
        return "?".into();
    }
    let mut i = 0;
    while i < cs.len() && ('\u{0E40}'..='\u{0E44}').contains(&cs[i]) {
        i += 1;
    }
    if i >= cs.len() {
        i = 0;
    }
    let mut out: String = cs[i].to_uppercase().collect();
    let mut j = i + 1;
    while j < cs.len() {
        if is_combining(cs[j]) {
            out.push(cs[j]);
            j += 1;
        } else if cs[j] == '\u{200D}' && j + 1 < cs.len() {
            // Zero-width joiner sequence (family/profession emoji): keep the joined character.
            out.push(cs[j]);
            out.push(cs[j + 1]);
            j += 2;
        } else {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::letter;

    #[test]
    fn latin_and_empty() {
        assert_eq!(letter("smoothie"), "S");
        assert_eq!(letter("LightSup"), "L");
        assert_eq!(letter(""), "?");
        assert_eq!(letter("éclair"), "É");
    }

    #[test]
    fn thai_skips_leading_vowel_and_keeps_marks() {
        assert_eq!(letter("เกมทดสอบ"), "ก");
        assert_eq!(letter("ไลบรารี"), "ล");
        assert_eq!(letter("โปรเจกต์"), "ป");
        assert_eq!(letter("นี่"), "นี่");
        assert_eq!(letter("กิ๊ก"), "กิ๊");
        // Name made of leading vowels only: fall back to the first character.
        assert_eq!(letter("เ"), "เ");
    }

    #[test]
    fn emoji_graphemes_stay_whole() {
        assert_eq!(letter("👍🏽 ok"), "👍🏽");
        assert_eq!(letter("👩‍💻 dev"), "👩‍💻");
        assert_eq!(letter("1️⃣ one"), "1️⃣");
    }
}
