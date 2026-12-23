//! Scrolling.

use std::fmt;

/// Scroll up.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Up(pub u16);

impl fmt::Display for Up {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("{}S"), self.0)
    }
}

/// Scroll down.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Down(pub u16);

impl fmt::Display for Down {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("{}T"), self.0)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_scroll() {
        assert_eq!(Up(3).to_string(), "\x1B[3S");
        assert_eq!(Down(12).to_string(), "\x1B[12T");
    }
}
