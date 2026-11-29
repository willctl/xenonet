//! Text from outside as one safe line to show: the control characters and
//! the invisible ones that reorder or hide text written out, not sent.

use std::fmt::Write as _;

/// A character that has no place in a name or a line shown to the person:
/// a control character, or an invisible one that reorders or hides text
/// (Unicode's format characters: bidi controls such as U+202E and
/// U+2066 to U+2069, zero-width ones such as U+200B to U+200F, the byte
/// order mark, soft hyphen and the tag characters).
pub fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x08E2 | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F
            | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// `text` with those characters written out: `\x1b` for an ASCII control
/// character, `\u{202e}` for another, `\n`, `\r` and `\t` for those (a tab
/// stays a tab with `keep_tab`).
pub fn escape(text: &str, keep_tab: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' if keep_tab => out.push('\t'),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x80 && c.is_control() => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if unsafe_char(c) => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_and_invisible_characters_are_written_out() {
        assert_eq!(escape("a\u{1b}b\u{202e}\n\r\t", false), "a\\x1bb\\u{202e}\\n\\r\\t");
        assert_eq!(escape("a\tb", true), "a\tb");
        assert_eq!(escape("plain text é", false), "plain text é");
        assert!(unsafe_char('\u{200b}') && unsafe_char('\u{7}') && !unsafe_char('a'));
    }
}
