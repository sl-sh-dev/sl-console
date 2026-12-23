//! Sl-console is a pure Rust, bindless library for low-level handling, manipulating
//! and reading information about terminals.  This is a fork of termion that
//! adds Windows support and a thread safe console singleton.
//!
//! Sl-console aims to be simple and yet expressive. It is bindless, meaning that it
//! is not a front-end to some other library (e.g., ncurses or termbox), but a
//! standalone library directly talking to the TTY.
//!
//! Supports macOS, Linux, the BSDs and Windows 10+ (or, in general, ANSI terminals).
//!
//! # Overview
//!
//! - [`con_init`], [`conin`] and [`conout`] give access to the tty/console
//!   (bypassing stdin/stdout, so it works even if they are redirected).
//! - [`RawModeExt`] switches the console into and out of raw mode.
//! - [`ConsoleReadExt`] reads [`event::Event`]s and [`event::Key`]s, blocking
//!   or with a timeout.
//! - [`color`], [`style`], [`cursor`], [`clear`], [`scroll`] and [`screen`]
//!   provide escape sequences as [`Display`](std::fmt::Display) types to
//!   `write!` to a terminal.
//! - [`terminal_size`], [`cursor::cursor_pos`] and [`is_tty`] query the
//!   terminal.
//!
//! # Example
//!
//! ```no_run
//! use sl_console::*;
//! use sl_console::event::{Event, KeyCode};
//! use std::io::Write;
//!
//! con_init().expect("no tty/console");
//! let mut conout = conout().into_raw_mode().unwrap();
//! write!(conout, "{}{}Press q to quit.", clear::All, cursor::Goto(1, 1)).unwrap();
//! conout.flush().unwrap();
//! for event in conin().events() {
//!     if let Event::Key(key) = event.unwrap() {
//!         if key.code == KeyCode::Char('q') {
//!             break;
//!         }
//!     }
//! }
//! ```
//!
//! For more information refer to the [README](https://github.com/sl-sh-dev/sl-console).
#![warn(missing_docs)]

#[cfg(unix)]
#[path = "sys/unix/mod.rs"]
mod sys;

#[cfg(windows)]
#[path = "sys/windows/mod.rs"]
mod sys;

pub use console::{ConsoleRead, ConsoleWrite, con_init, conin, conout};
pub use input::ConsoleReadExt;
pub use raw::RawModeExt;
pub use sys::size::terminal_size;
#[cfg(unix)]
pub use sys::size::terminal_size_pixels;
pub use sys::tty::is_tty;

#[macro_use]
mod macros;
pub mod clear;
pub mod color;
pub mod console;
pub mod cursor;
pub mod event;
pub mod input;
pub mod raw;
pub mod screen;
pub mod scroll;
pub mod style;

#[cfg(test)]
mod test_util;

// Compile the README examples as doc tests to keep them up to date.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(test)]
mod test {
    use super::sys;

    #[test]
    fn test_size() {
        sys::size::terminal_size().unwrap();
        #[cfg(unix)]
        crate::terminal_size_pixels().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn test_is_tty() {
        use std::fs::File;
        use std::os::unix::io::FromRawFd;

        let mut fds = [0; 2];
        // SAFETY: fds is a valid array of two fds for pipe to fill in.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: the fds were just created and are owned by the Files.
        let (read, write) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        assert!(!crate::is_tty(&read));
        assert!(!crate::is_tty(&write));
        assert!(crate::is_tty(&crate::conout()));
    }
}
