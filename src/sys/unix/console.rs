//! Support access to the tty/console.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{AsRawFd, RawFd};
use std::time::{Duration, Instant};

use super::Termios;
use crate::sys::attr::{get_terminal_attr_fd, raw_terminal_attr, set_terminal_attr_fd};

/// Open and return the read side of a tty.
pub fn open_syscon_in() -> io::Result<SysConsoleIn> {
    let tty = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/tty")?;
    Ok(SysConsoleIn { tty })
}

/// Open and return the write side of a tty.
pub fn open_syscon_out() -> io::Result<SysConsoleOut> {
    let tty = OpenOptions::new().write(true).open("/dev/tty")?;
    let tty_fd = tty.as_raw_fd();
    let ios = get_terminal_attr_fd(tty_fd)?;
    let prev_ios = ios;
    Ok(SysConsoleOut { tty, prev_ios })
}

/// Represents system specific part of a tty/console output.
pub struct SysConsoleOut {
    tty: File,
    prev_ios: Termios,
}

impl Drop for SysConsoleOut {
    fn drop(&mut self) {
        // Nothing useful can be done with an error in drop.
        let _ = set_terminal_attr_fd(self.tty.as_raw_fd(), &self.prev_ios);
    }
}

impl SysConsoleOut {
    /// Temporarily switch to original mode
    pub fn suspend_raw_mode(&self, _conin: &SysConsoleIn) -> io::Result<()> {
        set_terminal_attr_fd(self.tty.as_raw_fd(), &self.prev_ios)?;
        Ok(())
    }

    /// Switch back to raw mode
    pub fn activate_raw_mode(&mut self, _conin: &SysConsoleIn) -> io::Result<()> {
        let tty_fd = self.tty.as_raw_fd();
        let mut ios = get_terminal_attr_fd(tty_fd)?;
        raw_terminal_attr(&mut ios);
        set_terminal_attr_fd(tty_fd, &ios)?;
        Ok(())
    }
}

impl Write for SysConsoleOut {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tty.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tty.flush()
    }
}

/// Represents system specific part of a tty/console input.
pub struct SysConsoleIn {
    tty: File,
}

impl SysConsoleIn {
    /// Return when more data is available.
    ///
    /// Calls to a get_* function should return a value now.
    /// Retries if interrupted by a signal.
    pub fn poll(&mut self) {
        // On error just return, the following read will report it.
        let _ = wait_readable(self.tty.as_raw_fd(), None);
    }

    /// Return when more data is ready or the timeout is reached.
    ///
    /// Retries (with the remaining time) if interrupted by a signal.
    /// Returns true if the more data was ready, false if timed out.
    pub fn poll_timeout(&mut self, timeout: Duration) -> bool {
        // On error report ready so the following read will report it.
        wait_readable(self.tty.as_raw_fd(), Some(timeout)).unwrap_or(true)
    }

    /// Read from the byte stream.
    ///
    /// This version blocks, the read from the Read trait does not.
    pub(crate) fn read_block(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            wait_readable(self.tty.as_raw_fd(), None)?;
            match self.tty.read(buf) {
                // Spurious wakeup (or something else read the data first).
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                res => return res,
            }
        }
    }
}

/// Wait for fd to be readable or until timeout (forever if None).
///
/// Returns Ok(true) if fd is readable and Ok(false) on timeout.  Signal
/// interruptions are retried with the remaining time.
fn wait_readable(fd: RawFd, timeout: Option<Duration>) -> io::Result<bool> {
    let deadline = timeout.map(|t| Instant::now() + t);
    loop {
        let remaining = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        match wait_readable_once(fd, remaining) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            res => return res,
        }
    }
}

// poll(2) does not work with tty devices on macOS (and friends) so use select
// there.  Everywhere else use poll to avoid the FD_SETSIZE limit of select.
#[cfg(not(target_vendor = "apple"))]
fn wait_readable_once(fd: RawFd, timeout: Option<Duration>) -> io::Result<bool> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout_ms: libc::c_int = match timeout {
        // Round up so a small non-zero timeout does not become a busy loop.
        Some(t) => t
            .as_nanos()
            .div_ceil(1_000_000)
            .try_into()
            .unwrap_or(libc::c_int::MAX),
        None => -1,
    };
    // SAFETY: pfd is a valid pollfd and we pass a count of 1.
    let res = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    if res < 0 {
        Err(io::Error::last_os_error())
    } else {
        // Treat errors/hangups as readable so the read reports them.
        Ok(res > 0)
    }
}

#[cfg(target_vendor = "apple")]
fn wait_readable_once(fd: RawFd, timeout: Option<Duration>) -> io::Result<bool> {
    use libc::{fd_set, suseconds_t, time_t, timeval};

    if fd < 0 || fd as usize >= libc::FD_SETSIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Console file descriptor is too large for select.",
        ));
    }
    // SAFETY: fd_set is a plain C struct, zeroed is valid and FD_ZERO/FD_SET
    // are given a valid fd_set and an fd < FD_SETSIZE (checked above).
    let mut rfdset: fd_set = unsafe { std::mem::zeroed() };
    unsafe {
        libc::FD_ZERO(&mut rfdset);
        libc::FD_SET(fd, &mut rfdset);
    }
    let mut tv = timeout.map(|t| timeval {
        tv_sec: t.as_secs() as time_t,
        tv_usec: t.subsec_micros() as suseconds_t,
    });
    let tv_ptr = match tv.as_mut() {
        Some(tv) => tv as *mut timeval,
        None => std::ptr::null_mut(),
    };
    // SAFETY: all pointers are valid or null as allowed by select.
    let res = unsafe {
        libc::select(
            fd + 1,
            &mut rfdset,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            tv_ptr,
        )
    };
    if res < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(res > 0)
    }
}

impl Read for SysConsoleIn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tty.read(buf)
    }
}

impl AsRawFd for SysConsoleOut {
    fn as_raw_fd(&self) -> RawFd {
        self.tty.as_raw_fd()
    }
}

impl AsRawFd for SysConsoleIn {
    fn as_raw_fd(&self) -> RawFd {
        self.tty.as_raw_fd()
    }
}
