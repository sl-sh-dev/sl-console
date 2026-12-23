//! Support access to the console.
//!
//! The input and output are split and are accessed in a way very similar to
//! stdin/stdout with a similar interface.  The console will be attached to
//! /dev/tty on unix and CONIN$/CONOUT$ on Windows.  This means it bypasses
//! stdin/out, if they were not redirected then they should be the same but
//! even if redirected conin()/conout() will attach to the tty or console
//! directly.
//!
//! The con_init() function should be called once (it is safe to call multiple
//! times) and if it returns an error then no tty/console is available.  If
//! con_init() fails then calls to conin()/conout() will panic.  It is ok to
//! call conin_r()/conout_r() but you will have to deal with the error and
//! conin()/conout() will always work if con_init() was successful.

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::{ReentrantMutex, ReentrantMutexGuard};

use crate::event::Event;
use crate::input::event_and_raw;
use crate::sys::console::*;

fn make_tty_in() -> io::Result<ReentrantMutex<RefCell<ConsoleIn>>> {
    let syscon = open_syscon_in()?;
    Ok(ReentrantMutex::new(RefCell::new(ConsoleIn {
        syscon,
        leftover: None,
        esc_timeout: None,
    })))
}

fn make_tty_out() -> io::Result<ReentrantMutex<RefCell<ConsoleOut>>> {
    let syscon = open_syscon_out()?;
    Ok(ReentrantMutex::new(RefCell::new(ConsoleOut {
        syscon,
        raw_mode: false,
    })))
}

// Protected singletons for the console.  There is only one so try to enforce
// that to avoid a myriad of issues (split into in and out).
static CONSOLE_IN: LazyLock<io::Result<ReentrantMutex<RefCell<ConsoleIn>>>> =
    LazyLock::new(make_tty_in);
static CONSOLE_OUT: LazyLock<io::Result<ReentrantMutex<RefCell<ConsoleOut>>>> =
    LazyLock::new(make_tty_out);

/// Make a new owned error that describes a (static) console init error.
fn init_error(err: &io::Error) -> io::Error {
    io::Error::new(err.kind(), err.to_string())
}

/// Initialize the console lib.
///
/// This will make sure that conin()/conout() will not panic.  It is safe
/// to call multiple times and should always be called before conin()/conout()
/// for the first time.  Do NOT call conin()/conout() if it returns an error,
/// they will panic if the console is in an error state (note they should always
/// work if con_init() returns Ok).  It is ok to call conin_r()/conout_r()
/// even if con_init() is not used- they return a result so will not panic.
pub fn con_init() -> io::Result<()> {
    if let Err(err) = &*CONSOLE_IN {
        return Err(init_error(err));
    }
    if let Err(err) = &*CONSOLE_OUT {
        return Err(init_error(err));
    }
    Ok(())
}

/// Return a handle to the read side of the tty/console.
///
/// The handle is connected to `/dev/tty` (unix) or `CONIN$` (Windows), not to
/// standard input, so piped/redirected stdin is never read through it.  Like
/// [`std::io::Stdin`] each operation locks the console; use [`Conin::lock`]
/// to hold the lock across several operations.
///
/// Returns an error if there is no tty/console.  Calling [`con_init`] first is
/// optional with this function.
pub fn conin_r() -> io::Result<Conin> {
    match &*CONSOLE_IN {
        Ok(conin) => Ok(Conin { inner: conin }),
        Err(err) => Err(init_error(err)),
    }
}

/// Return a handle to the write side of the tty/console.
///
/// The handle is connected to `/dev/tty` (unix) or `CONOUT$` (Windows), not to
/// standard output, so output written to it goes to the terminal even if
/// stdout is piped/redirected.  Like [`std::io::Stdout`] each operation locks
/// the console; use [`Conout::lock`] to hold the lock across several
/// operations.
///
/// Returns an error if there is no tty/console.  Calling [`con_init`] first is
/// optional with this function.
pub fn conout_r() -> io::Result<Conout> {
    match &*CONSOLE_OUT {
        Ok(conout) => Ok(Conout { inner: conout }),
        Err(err) => Err(init_error(err)),
    }
}

/// Return a handle to the read side of the tty/console.
///
/// Same as [`conin_r`] but panics if there is no tty/console.  Call
/// [`con_init`] first and do not call this if it returned an error.
pub fn conin() -> Conin {
    match &*CONSOLE_IN {
        Ok(conin) => Conin { inner: conin },
        Err(err) => {
            eprintln!("Called conin() when no input console exists!");
            eprintln!("Did you call con_init() first and check for an error?");
            panic!("conin() failed: {}", err);
        }
    }
}

/// Return a handle to the write side of the tty/console.
///
/// Same as [`conout_r`] but panics if there is no tty/console.  Call
/// [`con_init`] first and do not call this if it returned an error.
pub fn conout() -> Conout {
    match &*CONSOLE_OUT {
        Ok(conout) => Conout { inner: conout },
        Err(err) => {
            eprintln!("Called conout() when no output console exists!");
            eprintln!("Did you call con_init() first and check for an error?");
            panic!("conout() failed: {}", err);
        }
    }
}

/// Console output trait.
pub trait ConsoleWrite: Write {
    /// Switch the raw mode, true enters raw mode and false exits raw mode.
    ///
    /// This call needs to also lock the conin (conout will have been locked
    /// already).  If it can not lock conin it will return an error of kind
    /// WouldBlock.
    /// On success returns the previous raw mode value (true if was in raw mode
    /// before call).
    fn set_raw_mode(&mut self, mode: bool) -> io::Result<bool>;

    /// True if in raw mode.
    fn is_raw_mode(&self) -> bool;
}

/// Console input trait.
pub trait ConsoleRead: Read {
    /// Get the next input event from the console and the bytes that define it.
    /// If timeout is not None then will return a WouldBlock error after timeout
    /// if no input.
    /// Returns None if the Console has no more data vs a read that would block.
    fn get_event_and_raw(
        &mut self,
        timeout: Option<Duration>,
    ) -> Option<io::Result<(Event, Vec<u8>)>>;

    /// Return when more data is available or timeout is reached.
    /// If timeout is None will poll until data is available.
    /// Returns true if more data was ready, false if timed out.
    ///
    /// Calls to a get_* function or read should return data now.
    /// Assume this can be interrupted.
    fn poll(&mut self, timeout: Option<Duration>) -> bool;

    /// Read data (like read) but with an optional timeout.
    /// If timeout is None then block until there is something to read.  If
    /// timeout is a value then return after the timeout if nothing is available
    /// to read.
    /// Returns a Err of kind WouldBlock if it times out.
    fn read_timeout(&mut self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize>;
}

/// Represents the input side of the tty/console terminal.
///
/// This is a singleton that acquires a lock to access the console (similar to
/// Stdin/Stdout).  It should be used to access the tty/terminal to avoid conflicts
/// and other issues.
pub struct Conin {
    inner: &'static ReentrantMutex<RefCell<ConsoleIn>>,
}

impl Conin {
    /// Locks the input console and returns a guard.
    ///
    /// Lock is released when the guard is dropped.
    pub fn lock<'a>(&self) -> ConsoleInLock<'a> {
        ConsoleInLock {
            inner: self.inner.lock(),
        }
    }

    /// Tries to lock the input console and returns Some(guard) if it could or
    /// None if it could not.  If the lock is already held by another thread
    /// then it will return None.  Underlying lock is a ReentrantMutex from
    /// parking lot so will be fine to use on the same thread.
    ///
    /// Lock is released when the guard is dropped.
    pub fn try_lock<'a>(&self) -> Option<ConsoleInLock<'a>> {
        self.inner.try_lock().map(|inner| ConsoleInLock { inner })
    }
}

impl Conin {
    /// Set how long to wait for more input after an Esc that arrives on its
    /// own, before it is reported as the Esc key.  None (the default) does not
    /// wait.
    ///
    /// The start of an escape sequence (a mouse event for instance) can be
    /// split from the rest of it, on a slow connection or if there is a lot of
    /// input.  Without a timeout it is then read as an Esc key and the rest as
    /// typed characters.  With one (50ms is reasonable) it is read as the
    /// sequence, but the Esc key is reported that much later and a key typed
    /// within the time after Esc is reported as Alt + the key.
    ///
    /// With a timeout each byte after `ESC [` can also take 500ms, not only
    /// 50ms.  Alt-[ is reported that much later, on terminals that send it as
    /// these two bytes.
    ///
    /// This is for all users of the console in the program, the time is added
    /// to the timeout passed when reading an event.
    pub fn set_escape_timeout(&self, timeout: Option<Duration>) {
        self.lock().inner.borrow_mut().esc_timeout = timeout;
    }
}

impl ConsoleRead for Conin {
    fn get_event_and_raw(
        &mut self,
        timeout: Option<Duration>,
    ) -> Option<io::Result<(Event, Vec<u8>)>> {
        self.lock().get_event_and_raw(timeout)
    }

    fn poll(&mut self, timeout: Option<Duration>) -> bool {
        self.lock().poll(timeout)
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        self.lock().read_timeout(buf, timeout)
    }
}

impl Read for Conin {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.lock().read(buf)
    }
}

/// Represents the output side of the tty/console terminal.
///
/// This is a singleton that acquires a lock to access the console (similar to
/// Stdin/Stdout).  It should be used to access the tty/terminal to avoid conflicts
/// and other issues.
pub struct Conout {
    inner: &'static ReentrantMutex<RefCell<ConsoleOut>>,
}

impl Conout {
    /// Locks the output console and returns a guard.
    ///
    /// Lock is released when the guard is dropped.
    pub fn lock<'a>(&self) -> ConsoleOutLock<'a> {
        ConsoleOutLock {
            inner: self.inner.lock(),
        }
    }

    /// Tries to lock the output console and returns Some(guard) if it could or
    /// None if it could not.  If the lock is already held by another thread
    /// then it will return None.  Underlying lock is a ReentrantMutex from
    /// parking lot so will be fine to use on the same thread.
    ///
    /// Lock is released when the guard is dropped.
    pub fn try_lock<'a>(&self) -> Option<ConsoleOutLock<'a>> {
        self.inner.try_lock().map(|inner| ConsoleOutLock { inner })
    }
}

impl ConsoleWrite for Conout {
    fn set_raw_mode(&mut self, mode: bool) -> io::Result<bool> {
        self.lock().set_raw_mode(mode)
    }

    fn is_raw_mode(&self) -> bool {
        self.lock().is_raw_mode()
    }
}

impl Write for Conout {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.lock().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.lock().flush()
    }
}

/// Represents the input side of the tty/console terminal.
///
/// This is a singleton that acquires a lock to access the console (similar to
/// Stdin/Stdout).  It should be used to access the tty/terminal to avoid conflicts
/// and other issues.
pub struct ConsoleIn {
    syscon: SysConsoleIn,
    /// A byte read (but not used) while parsing the last event.
    leftover: Option<u8>,
    /// See [`Conin::set_escape_timeout`].
    esc_timeout: Option<Duration>,
}

/// A locked console input device.
pub struct ConsoleInLock<'a> {
    inner: ReentrantMutexGuard<'a, RefCell<ConsoleIn>>,
}

/// Represents the output side of the tty/console terminal.
///
/// This is a singleton that acquires a lock to access the console (similar to
/// Stdin/Stdout).  It should be used to access the tty/terminal to avoid conflicts
/// and other issues.
pub struct ConsoleOut {
    syscon: SysConsoleOut,
    raw_mode: bool,
}

/// A locked console output device.
pub struct ConsoleOutLock<'a> {
    inner: ReentrantMutexGuard<'a, RefCell<ConsoleOut>>,
}

impl ConsoleRead for ConsoleIn {
    fn get_event_and_raw(
        &mut self,
        timeout: Option<Duration>,
    ) -> Option<io::Result<(Event, Vec<u8>)>> {
        let mut leftover = self.leftover.take();
        let res = event_and_raw(self, timeout, &mut leftover, self.esc_timeout);
        self.leftover = leftover;
        res
    }

    fn poll(&mut self, timeout: Option<Duration>) -> bool {
        if self.leftover.is_some() {
            return true;
        }
        if let Some(timeout) = timeout {
            self.syscon.poll_timeout(timeout)
        } else {
            self.syscon.poll();
            true
        }
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(byte) = self.leftover.take() {
            // Do not lose a byte left over from parsing an event.
            buf[0] = byte;
            return Ok(1);
        }
        if let Some(timeout) = timeout {
            // A timeout too large for an Instant is effectively forever.
            let deadline = std::time::Instant::now().checked_add(timeout);
            loop {
                let remaining = deadline.map_or(timeout, |d| {
                    d.saturating_duration_since(std::time::Instant::now())
                });
                if !self.syscon.poll_timeout(remaining) {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "Timed out on console read.",
                    ));
                }
                match self.syscon.read(buf) {
                    // Ready but nothing to read (spurious wakeup), keep
                    // waiting for the rest of the timeout.
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock && !remaining.is_zero() => {
                        continue;
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    res => return res,
                }
            }
        } else {
            self.syscon.read_block(buf)
        }
    }
}

impl Read for ConsoleIn {
    /// Blocking read from the console.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_timeout(buf, None)
    }
}

impl<'a> ConsoleRead for ConsoleInLock<'a> {
    fn get_event_and_raw(
        &mut self,
        timeout: Option<Duration>,
    ) -> Option<io::Result<(Event, Vec<u8>)>> {
        self.inner.borrow_mut().get_event_and_raw(timeout)
    }

    fn poll(&mut self, timeout: Option<Duration>) -> bool {
        self.inner.borrow_mut().poll(timeout)
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        self.inner.borrow_mut().read_timeout(buf, timeout)
    }
}

impl<'a> Read for ConsoleInLock<'a> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.borrow_mut().read(buf)
    }
}

impl ConsoleWrite for ConsoleOut {
    fn set_raw_mode(&mut self, mode: bool) -> io::Result<bool> {
        let prev_mode = self.raw_mode;
        if self.raw_mode != mode {
            if let Some(conin) = conin_r()?.try_lock() {
                if mode {
                    self.syscon
                        .activate_raw_mode(&conin.inner.borrow().syscon)?;
                } else {
                    self.syscon.suspend_raw_mode(&conin.inner.borrow().syscon)?;
                }
                self.raw_mode = mode;
                Ok(prev_mode)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Conin is already locked.",
                ))
            }
        } else {
            Ok(prev_mode)
        }
    }

    fn is_raw_mode(&self) -> bool {
        self.raw_mode
    }
}

impl Write for ConsoleOut {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.syscon.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.syscon.flush()
    }
}

impl<'a> ConsoleWrite for ConsoleOutLock<'a> {
    fn set_raw_mode(&mut self, mode: bool) -> io::Result<bool> {
        self.inner.borrow_mut().set_raw_mode(mode)
    }

    fn is_raw_mode(&self) -> bool {
        self.inner.borrow().is_raw_mode()
    }
}

impl<'a> Write for ConsoleOutLock<'a> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.borrow_mut().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.borrow_mut().flush()
    }
}

#[cfg(unix)]
mod unix_impl {
    use super::*;
    use std::os::unix::io::{AsRawFd, RawFd};

    impl AsRawFd for Conin {
        fn as_raw_fd(&self) -> RawFd {
            self.lock().as_raw_fd()
        }
    }
    impl AsRawFd for Conout {
        fn as_raw_fd(&self) -> RawFd {
            self.lock().as_raw_fd()
        }
    }

    impl AsRawFd for ConsoleIn {
        fn as_raw_fd(&self) -> RawFd {
            self.syscon.as_raw_fd()
        }
    }
    impl AsRawFd for ConsoleOut {
        fn as_raw_fd(&self) -> RawFd {
            self.syscon.as_raw_fd()
        }
    }

    impl<'a> AsRawFd for ConsoleInLock<'a> {
        fn as_raw_fd(&self) -> RawFd {
            self.inner.borrow_mut().as_raw_fd()
        }
    }
    impl<'a> AsRawFd for ConsoleOutLock<'a> {
        fn as_raw_fd(&self) -> RawFd {
            self.inner.borrow_mut().as_raw_fd()
        }
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::os::windows::io::{AsRawHandle, RawHandle};

    impl AsRawHandle for Conin {
        fn as_raw_handle(&self) -> RawHandle {
            self.lock().as_raw_handle()
        }
    }
    impl AsRawHandle for Conout {
        fn as_raw_handle(&self) -> RawHandle {
            self.lock().as_raw_handle()
        }
    }

    impl AsRawHandle for ConsoleIn {
        fn as_raw_handle(&self) -> RawHandle {
            self.syscon.as_raw_handle()
        }
    }
    impl AsRawHandle for ConsoleOut {
        fn as_raw_handle(&self) -> RawHandle {
            self.syscon.as_raw_handle()
        }
    }

    impl<'a> AsRawHandle for ConsoleInLock<'a> {
        fn as_raw_handle(&self) -> RawHandle {
            self.inner.borrow_mut().as_raw_handle()
        }
    }
    impl<'a> AsRawHandle for ConsoleOutLock<'a> {
        fn as_raw_handle(&self) -> RawHandle {
            self.inner.borrow_mut().as_raw_handle()
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_async_stdin() {
        let mut tty = conin_r().unwrap();
        let mut ev = tty.get_event_and_raw(Some(Duration::from_millis(10)));
        while let Some(Ok(_)) = ev {
            ev = tty.get_event_and_raw(Some(Duration::from_millis(10)));
        }
        if let Some(Err(err)) = ev {
            assert!(err.kind() == io::ErrorKind::WouldBlock);
        } else {
            // Work around some github actions braindamaged tty stuff...
            if ev.is_some() {
                panic!("Should have returned WouldBlock!");
            }
        }
    }

    // Note on locking in these tests: they run in parallel threads, always
    // lock conin before conout (like set_raw_mode does) to avoid deadlocks.

    #[test]
    fn test_init_and_handles() {
        con_init().unwrap();
        // Safe to call more than once.
        con_init().unwrap();
        let conin = conin_r().unwrap();
        let conout = conout_r().unwrap();
        // Reentrant locks.
        let lock1 = conin.lock();
        let lock2 = conin.lock();
        assert!(conin.try_lock().is_some());
        let out_lock = conout.lock();
        assert!(conout.try_lock().is_some());
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            assert_eq!(conin.as_raw_fd(), lock1.as_raw_fd());
            assert_eq!(conout.as_raw_fd(), out_lock.as_raw_fd());
            assert!(crate::is_tty(&conin));
            assert!(crate::is_tty(&conout));
            assert!(crate::is_tty(&out_lock));
        }
        drop((lock1, lock2, out_lock));
    }

    #[test]
    fn test_conout_write() {
        let mut conout = conout();
        assert_eq!(conout.write(b"").unwrap(), 0);
        conout.flush().unwrap();
        let mut lock = conout.lock();
        lock.write_all(b"").unwrap();
        lock.flush().unwrap();
    }

    #[test]
    fn test_leftover_byte() {
        let conin = conin();
        let mut lock = conin.lock();
        let mut buf = [0_u8; 4];
        // A leftover byte from event parsing is returned first.
        lock.inner.borrow_mut().leftover = Some(b'z');
        assert!(lock.poll(Some(Duration::ZERO)));
        assert!(lock.poll(None));
        assert_eq!(
            lock.read_timeout(&mut buf, Some(Duration::ZERO)).unwrap(),
            1
        );
        assert_eq!(buf[0], b'z');
        lock.inner.borrow_mut().leftover = Some(b'y');
        // Blocking read, returns the leftover without waiting.
        assert_eq!(lock.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'y');
        assert!(lock.inner.borrow().leftover.is_none());
        // Through the unlocked handle (relocks, reentrant).
        lock.inner.borrow_mut().leftover = Some(b'w');
        assert_eq!(conin_r().unwrap().read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'w');
        // Empty buffer does not consume a leftover.
        lock.inner.borrow_mut().leftover = Some(b'x');
        assert_eq!(lock.read_timeout(&mut [], None).unwrap(), 0);
        assert_eq!(lock.inner.borrow_mut().leftover.take(), Some(b'x'));
    }

    #[test]
    fn test_escape_timeout() {
        let conin = conin();
        // Keep the lock, other tests read events.
        let lock = conin.lock();
        assert_eq!(lock.inner.borrow().esc_timeout, None);
        let timeout = Some(Duration::from_millis(50));
        conin.set_escape_timeout(timeout);
        assert_eq!(lock.inner.borrow().esc_timeout, timeout);
        conin.set_escape_timeout(None);
        assert_eq!(lock.inner.borrow().esc_timeout, None);
    }

    #[test]
    fn test_read_timeout() {
        let mut conin = conin();
        let mut buf = [0_u8; 16];
        let start = std::time::Instant::now();
        // Ok means input or EOF (CI ttys can be odd), either way it returned.
        if let Err(err) = conin.read_timeout(&mut buf, Some(Duration::from_millis(20))) {
            assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        // Poll with a timeout returns.
        let _ = conin.poll(Some(Duration::from_millis(1)));
    }

    #[test]
    fn test_set_raw_mode() {
        let _conin = conin().lock();
        let mut conout = conout().lock();
        let start = conout.is_raw_mode();
        assert_eq!(conout.set_raw_mode(true).unwrap(), start);
        assert!(conout.is_raw_mode());
        // Same state through another handle.
        assert!(conout_r().unwrap().is_raw_mode());
        // No change.
        assert!(conout.set_raw_mode(true).unwrap());
        assert!(conout.set_raw_mode(false).unwrap());
        assert!(!conout.is_raw_mode());
        // Through the unlocked handle.
        let mut handle = conout_r().unwrap();
        assert!(!handle.set_raw_mode(true).unwrap());
        assert!(handle.set_raw_mode(false).unwrap());
        conout.set_raw_mode(start).unwrap();
    }

    #[test]
    fn test_set_raw_mode_would_block() {
        use std::sync::mpsc;
        use std::thread;

        let (locked_tx, locked_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let holder = thread::spawn(move || {
            let _lock = conin().lock();
            locked_tx.send(()).unwrap();
            let _ = done_rx.recv();
        });
        locked_rx.recv().unwrap();
        {
            let mut conout = conout().lock();
            let mode = conout.is_raw_mode();
            // Conin is locked by another thread so this can not proceed.
            let err = conout.set_raw_mode(!mode).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
            assert_eq!(conout.is_raw_mode(), mode);
        }
        done_tx.send(()).unwrap();
        holder.join().unwrap();
    }
}
