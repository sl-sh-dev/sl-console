//! Support access to the tty/console.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::time::{Duration, Instant};

use super::Termios;
use crate::sys::attr::{get_terminal_attr_fd, raw_terminal_attr, set_terminal_attr_fd};

/// The tty is kept on a high fd, out of the way of the ones a shell's user opens (`exec
/// 3>file`, `exec 10>file`: one in use can't be had): 255 and up, as bash keeps its own, or
/// with a lower fd limit the highest free one under it, but not below LOW_FD.
const HIGH_FD: RawFd = 255;
const LOW_FD: RawFd = 10;

/// file on a high fd (see HIGH_FD; close-on-exec, as file was), if one is free.
fn high(file: File) -> File {
    if file.as_raw_fd() >= HIGH_FD {
        return file;
    }
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: limit is a valid rlimit, which getrlimit only writes into.
    let top = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0 {
        limit
            .rlim_cur
            .saturating_sub(1)
            .min(HIGH_FD as libc::rlim_t) as RawFd
    } else {
        HIGH_FD
    };
    // (F_DUPFD_CLOEXEC gives the lowest free fd from min up, or fails.)
    // SAFETY: fcntl only takes integers; it returns a new fd or -1.
    let copy = (LOW_FD..=top)
        .rev()
        .map(|min| unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, min) })
        .find(|copy| *copy >= 0);
    match copy {
        // SAFETY: copy is a new fd that nothing else owns; file (the low one) is closed on
        // return.
        Some(copy) => unsafe { File::from_raw_fd(copy) },
        None => file,
    }
}

/// Open and return the read side of a tty.
pub fn open_syscon_in() -> io::Result<SysConsoleIn> {
    let tty = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/tty")?;
    let tty = high(tty);
    Ok(SysConsoleIn { tty, peeked: None })
}

/// Open and return the write side of a tty.
pub fn open_syscon_out() -> io::Result<SysConsoleOut> {
    let tty = high(OpenOptions::new().write(true).open("/dev/tty")?);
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
        // The settings to go back to (suspend_raw_mode, drop) are the ones the terminal has
        // now, not the ones it had when it was opened: a program run between two reads may
        // have changed them (`stty -echo`), and they stay, as with readline.  (set_raw_mode
        // only activates raw mode when it is off, so these are never raw settings.)
        self.prev_ios = ios;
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
    /// A byte read to find out if input was ready (when the fd can not be
    /// waited on), returned by the next read.
    peeked: Option<u8>,
}

impl SysConsoleIn {
    /// Return when more data is available.
    ///
    /// Calls to a get_* function should return a value now.
    /// Retries if interrupted by a signal.
    pub fn poll(&mut self) {
        if self.peeked.is_some() {
            return;
        }
        #[cfg(target_vendor = "apple")]
        if self.select_unusable() {
            self.poll_by_reading(None);
            return;
        }
        // On error just return, the following read will report it.
        let _ = wait_readable(self.tty.as_raw_fd(), None);
    }

    /// Return when more data is ready or the timeout is reached.
    ///
    /// Retries (with the remaining time) if interrupted by a signal.
    /// Returns true if the more data was ready, false if timed out.
    pub fn poll_timeout(&mut self, timeout: Duration) -> bool {
        if self.peeked.is_some() {
            return true;
        }
        #[cfg(target_vendor = "apple")]
        if self.select_unusable() {
            return self.poll_by_reading(Some(timeout));
        }
        // On error report ready so the following read will report it.
        wait_readable(self.tty.as_raw_fd(), Some(timeout)).unwrap_or(true)
    }

    /// True if select can not be used with the tty fd (above FD_SETSIZE, and
    /// poll does not work with ttys on Apple platforms).
    #[cfg(target_vendor = "apple")]
    fn select_unusable(&self) -> bool {
        self.tty.as_raw_fd() as usize >= libc::FD_SETSIZE
    }

    /// Wait for input (forever if timeout is None) by trying a non-blocking
    /// read every POLL_FALLBACK_INTERVAL, a byte read is kept for the next
    /// read.  Returns false on timeout.
    #[cfg(target_vendor = "apple")]
    fn poll_by_reading(&mut self, timeout: Option<Duration>) -> bool {
        // A timeout too large to represent as an Instant is the same as forever.
        let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
        loop {
            let mut byte = [0_u8];
            match self.tty.read(&mut byte) {
                Ok(1) => {
                    self.peeked = Some(byte[0]);
                    return true;
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                // EOF or an error, the following read will report it.
                _ => return true,
            }
            let remaining = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            if remaining.is_some_and(|r| r.is_zero()) {
                return false;
            }
            std::thread::sleep(
                remaining
                    .unwrap_or(POLL_FALLBACK_INTERVAL)
                    .min(POLL_FALLBACK_INTERVAL),
            );
        }
    }

    /// Read from the byte stream.
    ///
    /// This version blocks, the read from the Read trait does not.
    pub(crate) fn read_block(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Some(n) = self.take_peeked(buf) {
                return Ok(n);
            }
            #[cfg(target_vendor = "apple")]
            if self.select_unusable() {
                self.poll();
                if let Some(n) = self.take_peeked(buf) {
                    return Ok(n);
                }
            } else {
                wait_readable(self.tty.as_raw_fd(), None)?;
            }
            #[cfg(not(target_vendor = "apple"))]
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

/// How often to check for input when the tty fd can not be used with select.
#[cfg(target_vendor = "apple")]
const POLL_FALLBACK_INTERVAL: Duration = Duration::from_millis(10);

/// Longest single wait passed to poll/select.  Longer timeouts are waited
/// in slices (select rejects tv_sec > 1e8 and poll takes c_int milliseconds).
const MAX_WAIT_SLICE: Duration = Duration::from_secs(24 * 60 * 60);

/// Wait for fd to be readable or until timeout (forever if None).
///
/// Returns Ok(true) if fd is readable and Ok(false) on timeout.  Signal
/// interruptions are retried with the remaining time.
fn wait_readable(fd: RawFd, timeout: Option<Duration>) -> io::Result<bool> {
    // A timeout too large to represent as an Instant is the same as forever.
    let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
    loop {
        let remaining = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        let slice = remaining.unwrap_or(MAX_WAIT_SLICE).min(MAX_WAIT_SLICE);
        match wait_readable_once(fd, slice) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            // Timed out a slice but not the whole timeout.
            Ok(false) if remaining.is_none_or(|r| r > slice) => continue,
            res => return res,
        }
    }
}

// poll(2) does not work with tty devices on macOS (and friends) so use select
// there.  Everywhere else use poll to avoid the FD_SETSIZE limit of select.
#[cfg(not(target_vendor = "apple"))]
fn wait_readable_once(fd: RawFd, timeout: Duration) -> io::Result<bool> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // Round up so a small non-zero timeout does not become a busy loop.
    let timeout_ms: libc::c_int = timeout
        .as_nanos()
        .div_ceil(1_000_000)
        .try_into()
        .unwrap_or(libc::c_int::MAX);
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
fn wait_readable_once(fd: RawFd, timeout: Duration) -> io::Result<bool> {
    use libc::{fd_set, suseconds_t, time_t, timeval};

    if fd < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid console file descriptor.",
        ));
    }
    if fd as usize >= libc::FD_SETSIZE {
        // Can not select on this fd (and poll does not work on ttys here).
        // Fall back to checking every POLL_FALLBACK_INTERVAL, report "maybe
        // ready" and let the (non-blocking) read decide.
        std::thread::sleep(timeout.min(POLL_FALLBACK_INTERVAL));
        return Ok(true);
    }
    // SAFETY: fd_set is a plain C struct, zeroed is valid and FD_ZERO/FD_SET
    // are given a valid fd_set and an fd < FD_SETSIZE (checked above).
    let mut rfdset: fd_set = unsafe { std::mem::zeroed() };
    unsafe {
        libc::FD_ZERO(&mut rfdset);
        libc::FD_SET(fd, &mut rfdset);
    }
    // timeout is at most MAX_WAIT_SLICE so fits in time_t and select's limit.
    let mut tv = timeval {
        tv_sec: timeout.as_secs() as time_t,
        tv_usec: timeout.subsec_micros() as suseconds_t,
    };
    // SAFETY: all pointers are valid or null as allowed by select.
    let res = unsafe {
        libc::select(
            fd + 1,
            &mut rfdset,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut tv,
        )
    };
    if res < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(res > 0)
    }
}

impl SysConsoleIn {
    /// Put a peeked byte (if any) in buf, returns the number of bytes.
    fn take_peeked(&mut self, buf: &mut [u8]) -> Option<usize> {
        if buf.is_empty() {
            return None;
        }
        let byte = self.peeked.take()?;
        buf[0] = byte;
        Some(1)
    }
}

impl Read for SysConsoleIn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.take_peeked(buf) {
            Some(n) => Ok(n),
            None => self.tty.read(buf),
        }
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

#[cfg(test)]
mod test {
    use super::*;

    /// The tty is kept on a high fd, out of the way of the fds a shell's user opens (3 and
    /// up, 10 and up in bash).
    #[test]
    fn tty_fds_are_high() {
        // (Without a tty there is nothing to check.)
        if let (Ok(conin), Ok(conout)) = (open_syscon_in(), open_syscon_out()) {
            assert!(conin.tty.as_raw_fd() >= 100, "{}", conin.tty.as_raw_fd());
            assert!(conout.tty.as_raw_fd() >= 100, "{}", conout.tty.as_raw_fd());
        }
    }

    fn pipe() -> (File, File) {
        let mut fds = [0; 2];
        // SAFETY: fds is a valid array of two fds for pipe to fill in.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: the fds were just created and are owned by the Files.
        unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) }
    }

    #[test]
    fn test_wait_readable() {
        let (read, mut write) = pipe();
        let fd = read.as_raw_fd();
        // Nothing to read, times out.
        assert!(!wait_readable(fd, Some(Duration::from_millis(10))).unwrap());
        write.write_all(b"x").unwrap();
        assert!(wait_readable(fd, Some(Duration::from_millis(10))).unwrap());
        // Huge timeouts used to panic (Instant overflow).
        assert!(wait_readable(fd, Some(Duration::MAX)).unwrap());
        assert!(wait_readable(fd, None).unwrap());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn test_large_fd_fallback() {
        const BIG_FD: i32 = 2000;
        // Need a file limit above BIG_FD (with room for other tests' fds),
        // skip if it can not be raised.
        let mut lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: lim is a valid rlimit to fill in / read.
        unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim), 0);
            if lim.rlim_cur <= (BIG_FD + 100) as libc::rlim_t {
                lim.rlim_cur = (BIG_FD + 100) as libc::rlim_t;
                if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
                    return;
                }
            }
        }
        let (read, mut write) = pipe();
        // SAFETY: duplicating an open fd to an unused fd number we then own,
        // making it non-blocking like the tty.
        let tty = unsafe {
            // Lowest free fd >= BIG_FD (dup2 could close another test's fd).
            let fd = libc::fcntl(read.as_raw_fd(), libc::F_DUPFD, BIG_FD);
            assert!(fd >= BIG_FD);
            assert_eq!(libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK), 0);
            File::from_raw_fd(fd)
        };
        let mut con = SysConsoleIn { tty, peeked: None };
        // No select possible, checks by reading: nothing ready times out
        // (after waiting, not a busy spin and not an error).
        let start = Instant::now();
        assert!(!con.poll_timeout(Duration::from_millis(30)));
        assert!(start.elapsed() >= Duration::from_millis(30));
        assert!(!con.poll_timeout(Duration::ZERO));
        let mut buf = [0_u8; 4];
        assert_eq!(
            con.read(&mut buf).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        // Ready input is reported (it used to always be "maybe ready") and the
        // byte read to find out is not lost.
        write.write_all(b"xy").unwrap();
        assert!(con.poll_timeout(Duration::ZERO));
        assert!(con.poll_timeout(Duration::ZERO));
        con.poll();
        assert_eq!(con.read(&mut buf[..0]).unwrap(), 0);
        assert_eq!(con.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'x');
        assert_eq!(con.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'y');
        // A blocking read still works, also after a poll.
        write.write_all(b"z").unwrap();
        assert_eq!(con.read_block(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'z');
        write.write_all(b"w").unwrap();
        assert!(con.poll_timeout(Duration::from_millis(30)));
        assert_eq!(con.read_block(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'w');
        // A write from another thread wakes up a blocking poll.
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            write.write_all(b"v").unwrap();
        });
        con.poll();
        writer.join().unwrap();
        assert_eq!(con.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'v');
    }
}
