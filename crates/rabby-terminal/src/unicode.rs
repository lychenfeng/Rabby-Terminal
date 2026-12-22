//! Unicode width calculation for terminal characters
//!
//! This module provides utilities for calculating the display width of Unicode
//! characters, handling wide characters (CJK, emoji), combining characters,
//! and zero-width characters.

/// Get the display width of a character
///
/// Returns:
/// - 0 for zero-width characters (combining marks, control characters)
/// - 1 for normal characters
/// - 2 for wide characters (CJK, emoji, etc.)
pub fn char_width(ch: char) -> usize {
    let cp = ch as u32;

    // Control characters (including C0 and C1 controls)
    if cp < 32 || (0x7F..0xA0).contains(&cp) {
        return 0;
    }

    // Combining characters (zero-width)
    if is_combining_character(cp) {
        return 0;
    }

    // Zero-width characters
    if is_zero_width(cp) {
        return 0;
    }

    // Wide characters (CJK, emoji, etc.)
    if is_wide_character(cp) {
        return 2;
    }

    // Default: normal width
    1
}

/// Check if a codepoint is a combining character
fn is_combining_character(cp: u32) -> bool {
    // Combining diacritical marks
    (0x0300..=0x036F).contains(&cp)
        // Combining diacritical marks extended
        || (0x1AB0..=0x1AFF).contains(&cp)
        // Combining half marks
        || (0x1DC0..=0x1DFF).contains(&cp)
        // Combining diacritical marks supplement
        || (0x20D0..=0x20FF).contains(&cp)
        // Combining characters for symbols
        || (0xFE00..=0xFE0F).contains(&cp)
        // Variation selectors
        || (0xFE20..=0xFE2F).contains(&cp)
        // CJK compatibility forms
        || (0xFE00..=0xFEFF).contains(&cp)
}

/// Check if a codepoint is zero-width
fn is_zero_width(cp: u32) -> bool {
    // Soft hyphen
    cp == 0x00AD
        // Zero width space
        || cp == 0x200B
        // Zero width non-joiner
        || cp == 0x200C
        // Zero width joiner
        || cp == 0x200D
        // Left-to-right mark
        || cp == 0x200E
        // Right-to-left mark
        || cp == 0x200F
        // Left-to-right override
        || cp == 0x202E
        // Pop directional formatting
        || cp == 0x202C
}

/// Check if a codepoint is a wide character (displays as 2 cells)
fn is_wide_character(cp: u32) -> bool {
    // CJK Unified Ideographs
    (0x4E00..=0x9FFF).contains(&cp)
        // CJK Unified Ideographs Extension A
        || (0x3400..=0x4DBF).contains(&cp)
        // CJK Unified Ideographs Extension B
        || (0x20000..=0x2A6DF).contains(&cp)
        // CJK Compatibility Ideographs
        || (0xF900..=0xFAFF).contains(&cp)
        // CJK Symbol
        || (0x3000..=0x303F).contains(&cp)
        // Hiragana
        || (0x3040..=0x309F).contains(&cp)
        // Katakana
        || (0x30A0..=0x30FF).contains(&cp)
        // Bopomofo
        || (0x3100..=0x312F).contains(&cp)
        // Hangul Compatibility Jamo
        || (0x3130..=0x318F).contains(&cp)
        // Phags-pa
        || (0xA840..=0xA87F).contains(&cp)
        // Hangul Syllables
        || (0xAC00..=0xD7AF).contains(&cp)
        // Emoji and symbols (simplified - many ranges)
        || (0x1F300..=0x1F9FF).contains(&cp) // Misc symbols and pictographs
        || (0x1F600..=0x1F64F).contains(&cp) // Emoticons
        || (0x1F680..=0x1F6FF).contains(&cp) // Transport and map symbols
        // Fullwidth forms
        || (0xFF00..=0xFF60).contains(&cp)
        || (0xFFE0..=0xFFE6).contains(&cp)
}

/// Calculate the total display width of a string
pub fn string_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// Truncate a string to fit within a maximum width
///
/// Returns the truncated string and the number of cells used
pub fn truncate_to_width(s: &str, max_width: usize) -> (String, usize) {
    let mut result = String::new();
    let mut current_width = 0;

    for ch in s.chars() {
        let ch_width = char_width(ch);

        if current_width + ch_width > max_width {
            break;
        }

        result.push(ch);
        current_width += ch_width;
    }

    (result, current_width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ascii_width() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('Z'), 1);
        assert_eq!(char_width('5'), 1);
        assert_eq!(char_width(' '), 1);
    }

    #[test]
    fn test_cjk_width() {
        assert_eq!(char_width('中'), 2);
        assert_eq!(char_width('文'), 2);
        assert_eq!(char_width('あ'), 2); // Hiragana
        assert_eq!(char_width('ア'), 2); // Katakana
    }

    #[test]
    fn test_emoji_width() {
        assert_eq!(char_width('🎉'), 2);
        assert_eq!(char_width('👍'), 2);
        assert_eq!(char_width('🚀'), 2);
    }

    #[test]
    fn test_zero_width() {
        assert_eq!(char_width('\u{200B}'), 0); // Zero width space
        assert_eq!(char_width('\u{200D}'), 0); // Zero width joiner
    }

    #[test]
    fn test_control_characters() {
        assert_eq!(char_width('\n'), 0);
        assert_eq!(char_width('\t'), 0);
        assert_eq!(char_width('\r'), 0);
    }

    #[test]
    fn test_string_width() {
        assert_eq!(string_width("Hello"), 5);
        assert_eq!(string_width("中文"), 4);
        assert_eq!(string_width("Hello中文"), 9);
        assert_eq!(string_width("🎉"), 2);
    }

    #[test]
    fn test_truncate() {
        let (truncated, width) = truncate_to_width("Hello World", 5);
        assert_eq!(truncated, "Hello");
        assert_eq!(width, 5);

        let (truncated, width) = truncate_to_width("中文测试", 5);
        assert_eq!(truncated, "中文");
        assert_eq!(width, 4);
    }

    #[test]
    fn test_mixed_width() {
        let text = "A中B";
        assert_eq!(string_width(text), 4); // A(1) + 中(2) + B(1) = 4
    }
}
