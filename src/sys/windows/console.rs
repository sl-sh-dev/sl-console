//! Support async reading of the tty/console.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::System::Console::{
    ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT, ENABLE_VIRTUAL_TERMINAL_INPUT,
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, SetConsoleMode,
};

use crate::sys::attr::result;

const RAW_MODE_IN_MASK: u32 = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;

/// How long to wait for more input after an escape byte.
const ESCAPE_WAIT: Duration = Duration::from_millis(3);

/// Consecutive read errors before the reader thread gives up (EOF).
const MAX_READ_ERRORS: u32 = 100;

/// Pause after a read error so a persistent error does not spin.
const READ_ERROR_BACKOFF: Duration = Duration::from_millis(10);

fn open_console(name: &str) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).open(name)
}

fn get_console_mode(handle: RawHandle) -> io::Result<u32> {
    let mut console_mode = 0;
    // SAFETY: handle is an open console handle, console_mode is valid.
    result(unsafe { GetConsoleMode(handle, &mut console_mode) })?;
    Ok(console_mode)
}

fn set_console_mode(handle: RawHandle, mode: u32) -> io::Result<()> {
    // SAFETY: handle is an open console handle.
    result(unsafe { SetConsoleMode(handle, mode) })
}

/// Open and return the read side of a console.
pub fn open_syscon_in() -> io::Result<SysConsoleIn> {
    let tty = open_console("CONIN$")?;
    let normal_mode = get_console_mode(tty.as_raw_handle())? | ENABLE_VIRTUAL_TERMINAL_INPUT;
    set_console_mode(tty.as_raw_handle(), normal_mode)?;

    // The reader thread gets its own (duplicated) handle so SysConsoleIn's
    // handle stays valid for console mode changes even if the thread exits.
    let mut reader = tty.try_clone()?;
    let (send, recv) = channel();
    thread::spawn(move || {
        let mut buf = [0_u8; 1024];
        let mut errors = 0;
        loop {
            let res = match reader.read(&mut buf) {
                // EOF, dropping send will disconnect the channel.
                Ok(0) => return,
                Ok(n) => {
                    errors = 0;
                    buf[..n].iter().try_for_each(|b| send.send(Ok(*b)))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    // Report the error and keep reading (errors such as an
                    // aborted read on Ctrl-C can be transient) but give up
                    // (EOF) if it keeps failing.
                    errors += 1;
                    if errors > MAX_READ_ERRORS {
                        return;
                    }
                    let res = send.send(Err(e));
                    thread::sleep(READ_ERROR_BACKOFF);
                    res
                }
            };
            if res.is_err() {
                // Receiver is gone.
                return;
            }
        }
    });
    Ok(SysConsoleIn {
        recv,
        peeked: None,
        normal_mode,
        tty,
    })
}

/// Open and return the write side of a console.
pub fn open_syscon_out() -> io::Result<SysConsoleOut> {
    let tty = open_console("CONOUT$")?;
    let normal_mode = get_console_mode(tty.as_raw_handle())? | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
    set_console_mode(tty.as_raw_handle(), normal_mode)?;

    Ok(SysConsoleOut { tty, normal_mode })
}

/// Represents system specific part of a tty/console output.
pub struct SysConsoleOut {
    tty: File,
    /// The "normal" console attribs for out.
    normal_mode: u32,
}

/// An asynchronous reader.
///
/// A thread reads the console and sends the bytes over a channel so reads can
/// be non-blocking and polled.
pub struct SysConsoleIn {
    /// The underlying receiver.
    recv: Receiver<io::Result<u8>>,
    /// A value received by a poll that has not been read yet.
    peeked: Option<io::Result<u8>>,
    /// The "normal" console attribs for in.
    normal_mode: u32,
    /// CONIN$ (the reader thread has its own handle).
    tty: File,
}

impl SysConsoleOut {
    /// Switch to original mode
    pub fn suspend_raw_mode(&self, conin: &SysConsoleIn) -> io::Result<()> {
        set_console_mode(self.tty.as_raw_handle(), self.normal_mode)?;
        set_console_mode(conin.as_raw_handle(), conin.normal_mode)?;
        Ok(())
    }

    /// Switch to raw mode
    pub fn activate_raw_mode(&mut self, conin: &SysConsoleIn) -> io::Result<()> {
        let raw_mode = conin.normal_mode & !RAW_MODE_IN_MASK;
        set_console_mode(conin.as_raw_handle(), raw_mode)?;
        Ok(())
    }
}

impl SysConsoleIn {
    /// Return when more data is available.
    ///
    /// Calls to a get_* function should return a value now.
    pub fn poll(&mut self) {
        if self.peeked.is_none() {
            // If disconnected just return, the read will report it.
            if let Ok(val) = self.recv.recv() {
                self.peeked = Some(val);
            }
        }
    }

    /// Return when more data is ready or the timeout is reached.
    ///
    /// Returns true if the more data was ready, false if timed out.
    pub fn poll_timeout(&mut self, timeout: Duration) -> bool {
        if self.peeked.is_some() {
            return true;
        }
        match self.recv.recv_timeout(timeout) {
            Ok(val) => {
                self.peeked = Some(val);
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            // Let the following read report EOF.
            Err(RecvTimeoutError::Disconnected) => true,
        }
    }

    /// Get the next value without blocking.
    fn try_next(&mut self) -> Result<io::Result<u8>, TryRecvError> {
        match self.peeked.take() {
            Some(val) => Ok(val),
            None => self.recv.try_recv(),
        }
    }

    /// Fill buf with what is available (non-blocking).  If the last byte
    /// read is an escape then pause briefly for the rest of the sequence.
    fn read_available(&mut self, buf: &mut [u8], mut total: usize) -> io::Result<usize> {
        let mut last_byte = if total > 0 { buf[total - 1] } else { b'\0' };
        while total < buf.len() {
            match self.try_next() {
                Ok(Ok(b)) => {
                    last_byte = b;
                    buf[total] = b;
                    total += 1;
                }
                // Return what was read, report the error on the next read.
                Ok(Err(e)) if total > 0 => {
                    self.peeked = Some(Err(e));
                    break;
                }
                Ok(Err(e)) => return Err(e),
                Err(TryRecvError::Empty) if last_byte == b'\x1B' => {
                    // If last byte was an escape small pause for the next byte
                    // in case it is an escape code...
                    self.poll_timeout(ESCAPE_WAIT);
                    last_byte = b'\0';
                }
                Err(TryRecvError::Empty) if total == 0 => {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "No console input available.",
                    ));
                }
                // Read what we can or EOF (thread exited) on a disconnect.
                Err(_) => break,
            }
        }
        Ok(total)
    }

    /// Read from the byte stream.
    ///
    /// This version blocks, the read from the Read trait does not.
    pub(crate) fn read_block(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let first = match self.peeked.take() {
            Some(val) => val,
            None => match self.recv.recv() {
                Ok(val) => val,
                // Reader thread is gone, EOF.
                Err(_) => return Ok(0),
            },
        };
        buf[0] = first?;
        self.read_available(buf, 1)
    }
}

impl Read for SysConsoleIn {
    /// Read from the byte stream.
    ///
    /// This read is non-blocking.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.read_available(buf, 0)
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

impl AsRawHandle for SysConsoleOut {
    fn as_raw_handle(&self) -> RawHandle {
        self.tty.as_raw_handle()
    }
}

impl AsRawHandle for SysConsoleIn {
    fn as_raw_handle(&self) -> RawHandle {
        self.tty.as_raw_handle()
    }
}
