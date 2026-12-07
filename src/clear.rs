//! Clearing the screen.

use std::fmt;

derive_csi_sequence!("Clear the entire screen.", All, "2J");
derive_csi_sequence!("Clear everything after the cursor.", AfterCursor, "J");
derive_csi_sequence!("Clear everything before the cursor.", BeforeCursor, "1J");
derive_csi_sequence!("Clear the current line.", CurrentLine, "2K");
derive_csi_sequence!("Clear from cursor to newline.", UntilNewline, "K");

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_clear() {
        assert_eq!(All.to_string(), "\x1B[2J");
        assert_eq!(AfterCursor.to_string(), "\x1B[J");
        assert_eq!(BeforeCursor.to_string(), "\x1B[1J");
        assert_eq!(CurrentLine.to_string(), "\x1B[2K");
        assert_eq!(UntilNewline.to_string(), "\x1B[K");
        let bytes: &[u8] = All.as_ref();
        assert_eq!(bytes, b"\x1B[2J");
    }
}
