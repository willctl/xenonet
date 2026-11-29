//! Text from outside as one safe line to show: the control characters and
//! the invisible ones that reorder or hide text written out, not sent.

use std::fmt::Write as _;

/// A character that has no place in a name or a line shown to the person:
/// a control character, or one that draws as nothing or as something it is
/// not, so text could read differently from what it holds:
///
/// - Unicode's Default_Ignorable_Code_Point set (soft hyphen, the Hangul
///   fillers U+115F, U+1160, U+3164 and U+FFA0, the zero-width and bidi
///   controls U+200B to U+200F and U+202A to U+202E, the invisible operators
///   and the bidi isolates U+2060 to U+206F, variation selectors, the byte
///   order mark, the tag characters). A line such as
///   `const { timeout,\u{3164} } = req.query;` hides a second name that way.
/// - Format characters that are not ignorable but still change what is drawn
///   (Arabic number signs and the like).
/// - Every space separator but U+0020 (no-break and en/em spaces, the
///   ideographic space) and the braille blank U+2800, which look like a
///   space or like nothing.
/// - The line and paragraph separators U+2028 and U+2029, which many viewers
///   break a line at (U+0085, next line, is a control character already).
/// - Private-use characters (U+E000 to U+F8FF and the two private planes) and
///   noncharacters (U+FDD0 to U+FDEF and the last two of every plane), which
///   draw as whatever a font puts there or as nothing.
///
/// Letters of other scripts that look like Latin ones (homoglyphs) are not
/// named here: they are shown as they are.
pub fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            // Default_Ignorable_Code_Point (the derived property's ranges).
            0x00AD | 0x034F | 0x061C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFF8 | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF
            // Other format characters.
            | 0x0600..=0x0605 | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0xFFF9..=0xFFFB
            // Private use, and noncharacters.
            | 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD | 0xFDD0..=0xFDEF
            // Spaces that are not U+0020, and the braille blank.
            | 0x00A0 | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000 | 0x2800
            // Line and paragraph separators.
            | 0x2028 | 0x2029)
        // The last two code points of every plane are noncharacters.
        || c as u32 & 0xFFFE == 0xFFFE
}

/// `text` as one safe line, written so that different texts never look
/// alike: see [`render`].
pub fn escape(text: &str, keep_tab: bool) -> String {
    render(text.as_bytes(), keep_tab)
}

/// `bytes` as text to show, one-to-one: different bytes always give different
/// text, so what a person looks at is what a file holds.
///
/// - `\` is written `\\`, which frees every other backslash for an escape.
/// - A byte that is not UTF-8 is written `\xNN`.
/// - `\r`, `\n` and `\t` are written that way (a tab stays a tab with
///   `keep_tab`), so a line is never broken or overwritten by a raw one.
/// - Any other ASCII control character is written `\xNN` (`\x1b`).
/// - Any other character [`unsafe_char`] names is written `\u{202e}`, the C1
///   controls included (U+0085 is `\u{85}`, since `\x85` is the byte).
///
/// Everything else is shown as it is.
pub fn render(bytes: &[u8], keep_tab: bool) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\\' => out.push_str("\\\\"),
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
        for byte in chunk.invalid() {
            let _ = write!(out, "\\x{byte:02x}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_unsafe(lo: u32, hi: u32) {
        for cp in lo..=hi {
            assert!(char::from_u32(cp).is_some_and(unsafe_char), "U+{cp:04X}");
        }
    }

    #[test]
    fn the_format_characters_beyond_the_ignorables_are_unsafe() {
        // Arabic pointing marks and the interlinear annotation characters.
        all_unsafe(0x0890, 0x0891);
        all_unsafe(0xFFF9, 0xFFFB);
    }

    #[test]
    fn private_use_characters_are_unsafe() {
        // They draw as whatever a font puts there, so they can pass for a letter.
        all_unsafe(0xE000, 0xF8FF);
        all_unsafe(0xF0000, 0xFFFFD);
        all_unsafe(0x100000, 0x10FFFD);
        assert!(!unsafe_char('\u{dff}') && !unsafe_char('\u{f900}'), "the edges of the range");
    }

    #[test]
    fn noncharacters_are_unsafe() {
        all_unsafe(0xFDD0, 0xFDEF);
        for plane in 0..=0x10u32 {
            all_unsafe(plane << 16 | 0xFFFE, plane << 16 | 0xFFFF);
        }
    }

    #[test]
    fn control_and_invisible_characters_are_written_out() {
        assert_eq!(escape("a\u{1b}b\u{202e}\n\r\t", false), "a\\x1bb\\u{202e}\\n\\r\\t");
        assert_eq!(escape("a\tb", true), "a\tb");
        assert_eq!(escape("plain text é", false), "plain text é");
        assert!(unsafe_char('\u{200b}') && unsafe_char('\u{7}') && !unsafe_char('a'));
    }

    #[test]
    fn line_and_paragraph_separators_and_next_line_are_written_out() {
        // Many viewers break a line at these, so a name or a diff line could show as two.
        for c in ['\u{2028}', '\u{2029}', '\u{85}'] {
            assert!(unsafe_char(c), "{c:?}");
        }
        assert_eq!(escape("a\u{2028}b\u{2029}c\u{85}d", false), "a\\u{2028}b\\u{2029}c\\u{85}d");
    }

    /// Every code point of Unicode's Default_Ignorable_Code_Point (the derived property's ranges,
    /// checked against ICU's data offline), each one.
    #[test]
    fn every_default_ignorable_code_point_is_unsafe() {
        let ranges: [(u32, u32); 17] = [
            (0x00AD, 0x00AD),
            (0x034F, 0x034F),
            (0x061C, 0x061C),
            (0x115F, 0x1160),
            (0x17B4, 0x17B5),
            (0x180B, 0x180F),
            (0x200B, 0x200F),
            (0x202A, 0x202E),
            (0x2060, 0x206F),
            (0x3164, 0x3164),
            (0xFE00, 0xFE0F),
            (0xFEFF, 0xFEFF),
            (0xFFA0, 0xFFA0),
            (0xFFF0, 0xFFF8),
            (0x1BCA0, 0x1BCA3),
            (0x1D173, 0x1D17A),
            (0xE0000, 0xE0FFF),
        ];
        for (lo, hi) in ranges {
            for cp in lo..=hi {
                assert!(char::from_u32(cp).is_some_and(unsafe_char), "U+{cp:04X}");
            }
        }
    }

    #[test]
    fn spaces_that_are_not_a_space_and_the_braille_blank_are_unsafe() {
        let spaces = ['\u{a0}', '\u{1680}', '\u{2000}', '\u{2005}', '\u{200a}', '\u{202f}', '\u{205f}', '\u{3000}', '\u{2800}'];
        for c in spaces {
            assert!(unsafe_char(c), "U+{:04X}", c as u32);
        }
        assert!(!unsafe_char(' '), "an ordinary space is a space");
        assert_eq!(escape("a\u{a0}b\u{3000}c\u{2800}d", false), "a\\u{a0}b\\u{3000}c\\u{2800}d");
    }

    #[test]
    fn a_line_with_an_invisible_name_shows_its_escape() {
        let line = "const { timeout,\u{3164} } = req.query;";
        let shown = render(line.as_bytes(), true);
        assert_eq!(shown, "const { timeout,\\u{3164} } = req.query;");
        assert!(!shown.contains('\u{3164}'));
    }

    /// The test-only inverse of [`render`]: the bytes a rendering stands for.
    fn decode(shown: &str) -> Vec<u8> {
        let (mut out, mut it) = (Vec::new(), shown.chars().peekable());
        while let Some(c) = it.next() {
            if c != '\\' {
                let mut b = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                continue;
            }
            match it.next().expect("an escape ends the text") {
                '\\' => out.push(b'\\'),
                'n' => out.push(b'\n'),
                'r' => out.push(b'\r'),
                't' => out.push(b'\t'),
                'x' => {
                    let hex: String = (0..2).map(|_| it.next().expect("two digits")).collect();
                    out.push(u8::from_str_radix(&hex, 16).expect("hex"));
                }
                'u' => {
                    assert_eq!(it.next(), Some('{'));
                    let hex: String = std::iter::from_fn(|| it.next_if(|c| *c != '}')).collect();
                    assert_eq!(it.next(), Some('}'));
                    let c = char::from_u32(u32::from_str_radix(&hex, 16).expect("hex")).expect("a char");
                    let mut b = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                }
                other => panic!("an escape that isn't one: \\{other}"),
            }
        }
        out
    }

    #[test]
    fn the_rendering_is_one_to_one_with_the_bytes() {
        let corpus: Vec<&[u8]> = vec![
            b"",
            b"plain",
            br"\xff",
            b"\xff",
            br"\r",
            b"\r",
            br"\u{202e}",
            "\u{202e}".as_bytes(),
            b"\x1b",
            br"\x1b",
            br"\\",
            b"\\",
            br"\\x",
            b"\\\xff",
            b"a\tb",
            br"a\tb",
            b"\x00\x01\x7f",
            b"\xc2\x85",
            b"\x85",
            br"\u{85}",
            br"\x85",
            "\u{3164}\u{200b}\u{a0}\u{2800}x".as_bytes(),
            b"\xe2\x80",
            b"\xed\xa0\x80",
            "héllo wörld \u{1f600}".as_bytes(),
            b"\xf0\x9f\x98",
            b"a\\",
        ];
        let mut seen = std::collections::BTreeMap::new();
        for bytes in &corpus {
            for keep_tab in [false, true] {
                let shown = render(bytes, keep_tab);
                assert_eq!(decode(&shown), *bytes, "{bytes:?} shown as {shown:?}");
                assert!(!shown.chars().any(|c| c != '\t' && unsafe_char(c)), "nothing raw is left in {shown:?}");
                if keep_tab {
                    if let Some(other) = seen.insert(shown.clone(), bytes.to_vec()) {
                        assert_eq!(other, *bytes, "two byte strings gave {shown:?}");
                    }
                }
            }
        }
        // The pairs that used to look alike.
        assert_ne!(render(br"\xff", true), render(b"\xff", true));
        assert_ne!(render(br"\r", true), render(b"\r", true));
        assert_ne!(render(br"\u{202e}", true), render("\u{202e}".as_bytes(), true));
        assert_ne!(render(b"\x1b", true), render(br"\x1b", true));
        assert_eq!(render(br"\xff", true), r"\\xff");
        assert_eq!(render(b"\xff", true), r"\xff");
        assert_eq!(render(b"\x1b", true), r"\x1b");
        assert_eq!(render(b"\r", true), r"\r");
    }
}
