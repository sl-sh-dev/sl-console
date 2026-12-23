use std::{io, mem};

use super::{Termios, cvt};

/// Get the terminal attributes for fd.
pub fn get_terminal_attr_fd(fd: i32) -> io::Result<Termios> {
    // SAFETY: termios is a plain C struct, zeroed is a valid value and
    // tcgetattr fills it in (or fails and we discard it).
    unsafe {
        let mut termios = mem::zeroed();
        cvt(libc::tcgetattr(fd, &mut termios))?;
        Ok(termios)
    }
}

/// Set the terminal attributes for fd (immediately).
pub fn set_terminal_attr_fd(fd: i32, termios: &Termios) -> io::Result<()> {
    // SAFETY: termios is a valid reference for the duration of the call.
    cvt(unsafe { libc::tcsetattr(fd, libc::TCSANOW, termios) }).map(|_| ())
}

/// Modify termios to be in raw mode.
pub fn raw_terminal_attr(termios: &mut Termios) {
    // SAFETY: termios is a valid, exclusive reference.
    unsafe { libc::cfmakeraw(termios) }
}
