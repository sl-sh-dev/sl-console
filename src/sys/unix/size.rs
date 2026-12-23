use std::fs::File;
use std::io;
use std::os::unix::io::AsRawFd;

use super::cvt;

/// Query the tty for its window size.
fn winsize() -> io::Result<libc::winsize> {
    // Open (and automatically close) the controlling tty so this works even if
    // stdin/stdout/stderr are redirected.
    let tty = File::open("/dev/tty")?;
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: tty is an open fd and size is a valid winsize for TIOCGWINSZ to
    // fill in.
    cvt(unsafe { libc::ioctl(tty.as_raw_fd(), libc::TIOCGWINSZ, &mut size) })?;
    Ok(size)
}

/// Get the size of the terminal as (columns, rows).
pub fn terminal_size() -> io::Result<(u16, u16)> {
    let size = winsize()?;
    Ok((size.ws_col, size.ws_row))
}

/// Get the size of the terminal, in pixels, as (width, height).
///
/// Note that many terminals do not report this and will return (0, 0).
pub fn terminal_size_pixels() -> io::Result<(u16, u16)> {
    let size = winsize()?;
    Ok((size.ws_xpixel, size.ws_ypixel))
}
