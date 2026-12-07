//! Text styling management.

use std::fmt;

derive_csi_sequence!("Reset SGR parameters.", Reset, "m");
derive_csi_sequence!("Bold text.", Bold, "1m");
derive_csi_sequence!("Fainted text (not widely supported).", Faint, "2m");
derive_csi_sequence!("Italic text.", Italic, "3m");
derive_csi_sequence!("Underlined text.", Underline, "4m");
derive_csi_sequence!("Blinking text (not widely supported).", Blink, "5m");
derive_csi_sequence!("Inverted colors (negative mode).", Invert, "7m");
derive_csi_sequence!("Crossed out text (not widely supported).", CrossedOut, "9m");
// Note: SGR 21 is double underline (ECMA-48), 22 is normal intensity.
derive_csi_sequence!("Undo bold text (also undoes faint).", NoBold, "22m");
derive_csi_sequence!(
    "Undo fainted text (also undoes bold, not widely supported).",
    NoFaint,
    "22m"
);
derive_csi_sequence!("Undo italic text.", NoItalic, "23m");
derive_csi_sequence!("Undo underlined text.", NoUnderline, "24m");
derive_csi_sequence!("Undo blinking text (not widely supported).", NoBlink, "25m");
derive_csi_sequence!("Undo inverted colors (negative mode).", NoInvert, "27m");
derive_csi_sequence!(
    "Undo crossed out text (not widely supported).",
    NoCrossedOut,
    "29m"
);
derive_csi_sequence!("Framed text (not widely supported).", Framed, "51m");

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_styles() {
        let all: [(&dyn fmt::Display, &str); 17] = [
            (&Reset, "m"),
            (&Bold, "1m"),
            (&Faint, "2m"),
            (&Italic, "3m"),
            (&Underline, "4m"),
            (&Blink, "5m"),
            (&Invert, "7m"),
            (&CrossedOut, "9m"),
            // Not 21 (double underline).
            (&NoBold, "22m"),
            (&NoFaint, "22m"),
            (&NoItalic, "23m"),
            (&NoUnderline, "24m"),
            (&NoBlink, "25m"),
            (&NoInvert, "27m"),
            (&NoCrossedOut, "29m"),
            (&Framed, "51m"),
            (&Bold, "1m"),
        ];
        for (style, code) in all {
            assert_eq!(style.to_string(), format!("\x1B[{code}"));
        }
        let s: &str = NoBold.as_ref();
        assert_eq!(s, "\x1B[22m");
    }
}
