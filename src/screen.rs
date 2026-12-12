//! Managing switching between main and alternate screen buffers.
//!
//! Note that this implementation uses xterm's new escape sequences for screen switching and thus
//! only works for xterm compatible terminals (which should be most terminals nowadays).
//!
//! # Example
//!
//! ```rust,no_run
//! use sl_console::{con_init, conout};
//! use sl_console::screen::AlternateScreen;
//! use std::io::Write;
//!
//! con_init().unwrap();
//! {
//!     let mut screen = AlternateScreen::from(conout());
//!     write!(screen, "Writing to alternate screen!").unwrap();
//!     screen.flush().unwrap();
//! }
//! println!("Writing to main screen.");
//! ```

use std::fmt;
use std::io::{self, Write};
use std::ops;

use crate::console::ConsoleWrite;

/// Switch to the main screen buffer of the terminal.
#[derive(Debug, Copy, Clone)]
pub struct ToMainScreen;

impl fmt::Display for ToMainScreen {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("?1049l"))
    }
}

/// Switch to the alternate screen buffer of the terminal.
#[derive(Debug, Copy, Clone)]
pub struct ToAlternateScreen;

impl fmt::Display for ToAlternateScreen {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, csi!("?1049h"))
    }
}

/// A terminal restorer, which wraps a type implementing Write, and causes all writes to be written
/// to an alternate screen.
///
/// This is achieved by switching the terminal to the alternate screen on creation and
/// automatically switching it back to the original screen on drop.
pub struct AlternateScreen<W: ConsoleWrite> {
    /// The output target.
    output: W,
}

impl<W: ConsoleWrite> AlternateScreen<W> {
    /// Create an alternate screen wrapper struct for the provided output and switch the terminal
    /// to the alternate screen.
    ///
    /// # Panics
    ///
    /// Panics if the escape sequence to switch screens can not be written.
    #[allow(clippy::should_implement_trait)]
    pub fn from(mut output: W) -> Self {
        write!(output, "{}", ToAlternateScreen).expect("switch to alternate screen");
        AlternateScreen { output }
    }
}

impl<W: ConsoleWrite> Drop for AlternateScreen<W> {
    fn drop(&mut self) {
        // Do not panic in drop (could abort if already unwinding).
        let _ = write!(self, "{}", ToMainScreen);
        let _ = self.flush();
    }
}

impl<W: ConsoleWrite> ops::Deref for AlternateScreen<W> {
    type Target = W;

    fn deref(&self) -> &W {
        &self.output
    }
}

impl<W: ConsoleWrite> ops::DerefMut for AlternateScreen<W> {
    fn deref_mut(&mut self) -> &mut W {
        &mut self.output
    }
}

impl<W: ConsoleWrite> Write for AlternateScreen<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

impl<W: ConsoleWrite> ConsoleWrite for AlternateScreen<W> {
    fn set_raw_mode(&mut self, mode: bool) -> io::Result<bool> {
        self.output.set_raw_mode(mode)
    }

    fn is_raw_mode(&self) -> bool {
        self.output.is_raw_mode()
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::test_util::MockConsole;

    #[test]
    fn test_alternate_screen() {
        assert_eq!(ToAlternateScreen.to_string(), "\x1B[?1049h");
        assert_eq!(ToMainScreen.to_string(), "\x1B[?1049l");

        let con = MockConsole::new();
        {
            let mut screen = AlternateScreen::from(con.clone());
            write!(screen, "x").unwrap();
            screen.flush().unwrap();
            assert!(!screen.set_raw_mode(true).unwrap());
            assert!(screen.is_raw_mode());
            assert!(screen.state.borrow().raw);
            ops::DerefMut::deref_mut(&mut screen)
                .write_all(b"y")
                .unwrap();
        }
        assert_eq!(con.output_str(), "\x1B[?1049hxy\x1B[?1049l");
        assert_eq!(con.state.borrow().flushes, 2);
    }
}
