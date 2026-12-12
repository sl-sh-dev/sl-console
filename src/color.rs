//! Color management.
//!
//! # Example
//!
//! ```rust
//! use sl_console::color;
//!
//!     println!("{}Red", color::Fg(color::Red));
//!     println!("{}Blue", color::Fg(color::Blue));
//!     println!("{}Back again", color::Fg(color::Reset));
//! ```

use std::fmt;
use std::fmt::Debug;

/// A terminal color.
pub trait Color: Debug {
    /// Write the foreground version of this color.
    fn write_fg(&self, f: &mut fmt::Formatter) -> fmt::Result;
    /// Write the background version of this color.
    fn write_bg(&self, f: &mut fmt::Formatter) -> fmt::Result;
}

macro_rules! derive_color {
    ($doc:expr, $name:ident, $value:expr) => {
        #[doc = $doc]
        #[derive(Copy, Clone, Debug)]
        pub struct $name;

        impl Color for $name {
            #[inline]
            fn write_fg(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(self.fg_str())
            }

            #[inline]
            fn write_bg(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(self.bg_str())
            }
        }

        impl $name {
            #[inline]
            /// Returns the ANSI escape sequence as a string.
            pub fn fg_str(&self) -> &'static str {
                csi!("38;5;", $value, "m")
            }

            #[inline]
            /// Returns the ANSI escape sequences as a string.
            pub fn bg_str(&self) -> &'static str {
                csi!("48;5;", $value, "m")
            }
        }
    };
}

derive_color!("Black.", Black, "0");
derive_color!("Red.", Red, "1");
derive_color!("Green.", Green, "2");
derive_color!("Yellow.", Yellow, "3");
derive_color!("Blue.", Blue, "4");
derive_color!("Magenta.", Magenta, "5");
derive_color!("Cyan.", Cyan, "6");
derive_color!("White.", White, "7");
derive_color!("High-intensity light black.", LightBlack, "8");
derive_color!("High-intensity light red.", LightRed, "9");
derive_color!("High-intensity light green.", LightGreen, "10");
derive_color!("High-intensity light yellow.", LightYellow, "11");
derive_color!("High-intensity light blue.", LightBlue, "12");
derive_color!("High-intensity light magenta.", LightMagenta, "13");
derive_color!("High-intensity light cyan.", LightCyan, "14");
derive_color!("High-intensity light white.", LightWhite, "15");

impl Color for &dyn Color {
    #[inline]
    fn write_fg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        (*self).write_fg(f)
    }

    #[inline]
    fn write_bg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        (*self).write_bg(f)
    }
}

/// An arbitrary ANSI color value.
#[derive(Clone, Copy, Debug)]
pub struct AnsiValue(pub u8);

impl AnsiValue {
    /// 216-color (r, g, b ≤ 5) RGB.
    pub fn rgb(r: u8, g: u8, b: u8) -> AnsiValue {
        debug_assert!(
            r <= 5,
            "Red color fragment (r = {}) is out of bound. Make sure r ≤ 5.",
            r
        );
        debug_assert!(
            g <= 5,
            "Green color fragment (g = {}) is out of bound. Make sure g ≤ 5.",
            g
        );
        debug_assert!(
            b <= 5,
            "Blue color fragment (b = {}) is out of bound. Make sure b ≤ 5.",
            b
        );

        AnsiValue(16 + 36 * r + 6 * g + b)
    }

    /// Grayscale color.
    ///
    /// There are 24 shades of gray.
    pub fn grayscale(shade: u8) -> AnsiValue {
        // Unfortunately, there are a little less than fifty shades.
        debug_assert!(
            shade < 24,
            "Grayscale out of bound (shade = {}). There are only 24 shades of \
                      gray.",
            shade
        );

        AnsiValue(0xE8 + shade)
    }
}

impl AnsiValue {
    /// Returns the ANSI sequence as a string.
    pub fn fg_string(self) -> String {
        format!(csi!("38;5;{}m"), self.0)
    }

    /// Returns the ANSI sequence as a string.
    pub fn bg_string(self) -> String {
        format!(csi!("48;5;{}m"), self.0)
    }
}

impl Color for AnsiValue {
    #[inline]
    fn write_fg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("38;5;{}m"), self.0)
    }

    #[inline]
    fn write_bg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("48;5;{}m"), self.0)
    }
}

/// A truecolor RGB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Returns the ANSI sequence as a string.
    pub fn fg_string(self) -> String {
        format!(csi!("38;2;{};{};{}m"), self.0, self.1, self.2)
    }

    /// Returns the ANSI sequence as a string.
    pub fn bg_string(self) -> String {
        format!(csi!("48;2;{};{};{}m"), self.0, self.1, self.2)
    }
}

impl Color for Rgb {
    #[inline]
    fn write_fg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("38;2;{};{};{}m"), self.0, self.1, self.2)
    }

    #[inline]
    fn write_bg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("48;2;{};{};{}m"), self.0, self.1, self.2)
    }
}

/// Reset colors to defaults.
#[derive(Debug, Clone, Copy)]
pub struct Reset;

const RESET_FG: &str = csi!("39m");
const RESET_BG: &str = csi!("49m");

impl Reset {
    /// Returns the ANSI sequence as a string.
    pub fn fg_str(self) -> &'static str {
        RESET_FG
    }
    /// Returns the ANSI sequence as a string.
    pub fn bg_str(self) -> &'static str {
        RESET_BG
    }
}

impl Color for Reset {
    #[inline]
    fn write_fg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(RESET_FG)
    }

    #[inline]
    fn write_bg(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(RESET_BG)
    }
}

/// A foreground color.
#[derive(Debug, Clone, Copy)]
pub struct Fg<C: Color>(pub C);

impl<C: Color> fmt::Display for Fg<C> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.write_fg(f)
    }
}

/// A background color.
#[derive(Debug, Clone, Copy)]
pub struct Bg<C: Color>(pub C);

impl<C: Color> fmt::Display for Bg<C> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.write_bg(f)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_named_colors() {
        assert_eq!(Fg(Red).to_string(), "\x1B[38;5;1m");
        assert_eq!(Bg(Red).to_string(), "\x1B[48;5;1m");
        assert_eq!(Black.fg_str(), "\x1B[38;5;0m");
        assert_eq!(LightWhite.fg_str(), "\x1B[38;5;15m");
        assert_eq!(LightWhite.bg_str(), "\x1B[48;5;15m");
        let all: [(&dyn Color, u8); 16] = [
            (&Black, 0),
            (&Red, 1),
            (&Green, 2),
            (&Yellow, 3),
            (&Blue, 4),
            (&Magenta, 5),
            (&Cyan, 6),
            (&White, 7),
            (&LightBlack, 8),
            (&LightRed, 9),
            (&LightGreen, 10),
            (&LightYellow, 11),
            (&LightBlue, 12),
            (&LightMagenta, 13),
            (&LightCyan, 14),
            (&LightWhite, 15),
        ];
        for (color, n) in all {
            // Also exercises the &dyn Color impl.
            assert_eq!(Fg(color).to_string(), format!("\x1B[38;5;{n}m"));
            assert_eq!(Bg(color).to_string(), format!("\x1B[48;5;{n}m"));
        }
    }

    #[test]
    fn test_ansi_value() {
        assert_eq!(Fg(AnsiValue(200)).to_string(), "\x1B[38;5;200m");
        assert_eq!(Bg(AnsiValue(0)).to_string(), "\x1B[48;5;0m");
        assert_eq!(AnsiValue(255).fg_string(), "\x1B[38;5;255m");
        assert_eq!(AnsiValue(7).bg_string(), "\x1B[48;5;7m");
        assert_eq!(AnsiValue::rgb(0, 0, 0).0, 16);
        assert_eq!(AnsiValue::rgb(1, 2, 3).0, 67);
        assert_eq!(AnsiValue::rgb(5, 5, 5).0, 231);
        assert_eq!(AnsiValue::grayscale(0).0, 232);
        assert_eq!(AnsiValue::grayscale(23).0, 255);
    }

    #[test]
    fn test_rgb_and_reset() {
        assert_eq!(Fg(Rgb(1, 2, 3)).to_string(), "\x1B[38;2;1;2;3m");
        assert_eq!(Bg(Rgb(255, 0, 128)).to_string(), "\x1B[48;2;255;0;128m");
        assert_eq!(Rgb(10, 20, 30).fg_string(), "\x1B[38;2;10;20;30m");
        assert_eq!(Rgb(10, 20, 30).bg_string(), "\x1B[48;2;10;20;30m");
        assert_eq!(Fg(Reset).to_string(), "\x1B[39m");
        assert_eq!(Bg(Reset).to_string(), "\x1B[49m");
        assert_eq!(Reset.fg_str(), "\x1B[39m");
        assert_eq!(Reset.bg_str(), "\x1B[49m");
    }
}
