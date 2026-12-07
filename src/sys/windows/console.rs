//! Support async reading of the tty/console.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, sync_channel};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::System::Console::{
    ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT, ENABLE_VIRTUAL_TERMINAL_INPUT,
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, ReadConsoleW, SetConsoleMode,
};

use crate::sys::attr::result;

const RAW_MODE_IN_MASK: u32 = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;

/// How long to wait for more input after an escape byte.
const ESCAPE_WAIT: Duration = Duration::from_millis(3);

/// Pause after a read error (or empty read) so a persistent error does not
/// spin.
const READ_BACKOFF: Duration = Duration::from_millis(10);

/// Consecutive read errors (other than aborted reads) before the reader
/// thread gives up and input is at EOF.
const MAX_READ_ERRORS: u32 = 100;

/// Win32 error for a read aborted by Ctrl-C (or Ctrl-Break).
const ERROR_OPERATION_ABORTED: i32 = 995;

/// Bytes the reader thread can get ahead of the reads.
const CHANNEL_SIZE: usize = 64 * 1024;

/// Read console input as UTF-16 (ReadFile would return bytes in the console
/// input code page which is usually not UTF-8).
fn read_console(console: &File, buf: &mut [u16]) -> io::Result<usize> {
    let mut read = 0_u32;
    let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
    // SAFETY: console is an open console input handle, buf is valid for len
    // u16s and read is a valid out pointer.
    result(unsafe {
        ReadConsoleW(
            console.as_raw_handle(),
            buf.as_mut_ptr().cast(),
            len,
            &mut read,
            std::ptr::null(),
        )
    })?;
    Ok(read as usize)
}

/// Converts the console's UTF-16 to UTF-8.  A high surrogate at the end of a
/// read is kept for the next one (a surrogate pair may be split over reads).
#[derive(Debug, Default)]
struct Utf16Decoder {
    pending: Option<u16>,
}

impl Utf16Decoder {
    fn decode(&mut self, units: &[u16], out: &mut Vec<u8>) {
        let mut wide: Vec<u16> = self.pending.take().into_iter().collect();
        wide.extend_from_slice(units);
        if let Some(last) = wide.last()
            && (0xD800..=0xDBFF).contains(last)
        {
            self.pending = wide.pop();
        }
        let mut utf8 = [0_u8; 4];
        for ch in char::decode_utf16(wide) {
            let ch = ch.unwrap_or(char::REPLACEMENT_CHARACTER);
            out.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
        }
    }
}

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
    // handle stays valid for console mode changes.
    let reader = tty.try_clone()?;
    // Bounded so a reader thread that gets ahead (or a persistent error)
    // can not use unbounded memory, it blocks until input is consumed.
    let (send, recv) = sync_channel(CHANNEL_SIZE);
    thread::spawn(move || {
        let mut wide = [0_u16; 512];
        let mut decoder = Utf16Decoder::default();
        let mut bytes = Vec::new();
        let mut errors = 0;
        loop {
            let res = match read_console(&reader, &mut wide) {
                // Nothing read (Ctrl-C or Ctrl-Z in cooked mode for instance),
                // the console is still there so this is not EOF.
                Ok(0) => {
                    thread::sleep(READ_BACKOFF);
                    continue;
                }
                Ok(n) => {
                    errors = 0;
                    bytes.clear();
                    decoder.decode(&wide[..n], &mut bytes);
                    bytes.iter().try_for_each(|b| send.send(Ok(*b)))
                }
                // Ctrl-C (in cooked mode) aborts the read, not an error.
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.raw_os_error() == Some(ERROR_OPERATION_ABORTED) => {
                    thread::sleep(READ_BACKOFF);
                    continue;
                }
                Err(e) => {
                    // Report the error and keep reading, pause so a
                    // persistent error does not spin.  Give up (EOF) if it
                    // keeps failing (the console is gone).
                    errors += 1;
                    if errors > MAX_READ_ERRORS {
                        return;
                    }
                    let res = send.send(Err(e));
                    thread::sleep(READ_BACKOFF);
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

#[cfg(test)]
mod test {
    use super::*;
    use std::sync::mpsc::{Sender, channel};

    /// A SysConsoleIn fed by the returned sender (no real console needed).
    fn console() -> (SysConsoleIn, Sender<io::Result<u8>>) {
        let (send, recv) = channel();
        let path = std::env::temp_dir().join(format!(
            "sl-console-test-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        let tty = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        // std opens with FILE_SHARE_DELETE, removed when closed.
        let _ = std::fs::remove_file(&path);
        let con = SysConsoleIn {
            recv,
            peeked: None,
            normal_mode: 0,
            tty,
        };
        (con, send)
    }

    fn send_bytes(send: &Sender<io::Result<u8>>, bytes: &[u8]) {
        for b in bytes {
            send.send(Ok(*b)).unwrap();
        }
    }

    #[test]
    fn test_read_non_blocking() {
        let (mut con, send) = console();
        let mut buf = [0_u8; 4];
        assert_eq!(con.read(&mut []).unwrap(), 0);
        let err = con.read(&mut buf).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        send_bytes(&send, b"abcdef");
        assert_eq!(con.read(&mut buf).unwrap(), 4);
        assert_eq!(&buf, b"abcd");
        assert_eq!(con.read(&mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], b"ef");
        // A lone escape (waits briefly for more, then returns it).
        send_bytes(&send, b"\x1B");
        assert_eq!(con.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], 0x1B);
    }

    #[test]
    fn test_read_block() {
        let (mut con, send) = console();
        let mut buf = [0_u8; 4];
        assert_eq!(con.read_block(&mut []).unwrap(), 0);
        send_bytes(&send, b"\x1B[A");
        assert_eq!(con.read_block(&mut buf).unwrap(), 3);
        assert_eq!(&buf[..3], b"\x1B[A");
        // Bytes before an error are returned, the error on the next read.
        send_bytes(&send, b"a");
        send.send(Err(io::Error::other("boom"))).unwrap();
        send_bytes(&send, b"b");
        assert_eq!(con.read_block(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'a');
        assert_eq!(
            con.read_block(&mut buf).unwrap_err().to_string(),
            "boom".to_string()
        );
        assert_eq!(con.read_block(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'b');
        // Blocks until data arrives.
        let sender = send.clone();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            send_bytes(&sender, b"z");
        });
        assert_eq!(con.read_block(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'z');
        t.join().unwrap();
    }

    #[test]
    fn test_poll() {
        let (mut con, send) = console();
        let mut buf = [0_u8; 4];
        assert!(!con.poll_timeout(Duration::from_millis(1)));
        send_bytes(&send, b"q");
        assert!(con.poll_timeout(Duration::from_millis(1)));
        // Polling again does not lose the peeked byte.
        assert!(con.poll_timeout(Duration::ZERO));
        con.poll();
        assert_eq!(con.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'q');
        send_bytes(&send, b"p");
        con.poll();
        assert_eq!(con.read_block(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], b'p');
    }

    #[test]
    fn test_disconnected_is_eof() {
        let (mut con, send) = console();
        let mut buf = [0_u8; 4];
        send_bytes(&send, b"x");
        drop(send);
        assert_eq!(con.read(&mut buf).unwrap(), 1);
        assert_eq!(con.read(&mut buf).unwrap(), 0);
        assert_eq!(con.read_block(&mut buf).unwrap(), 0);
        // Reports ready so the following read sees the EOF.
        assert!(con.poll_timeout(Duration::from_millis(1)));
        con.poll();
        assert_eq!(con.read_block(&mut buf).unwrap(), 0);
    }

    #[test]
    fn test_utf16_decoder() {
        let mut decoder = Utf16Decoder::default();
        let mut out = Vec::new();
        let wide: Vec<u16> = "a\u{1b}[Aé€😀".encode_utf16().collect();
        decoder.decode(&wide, &mut out);
        assert_eq!(out, "a\u{1b}[Aé€😀".as_bytes());
        // Surrogate pair split over reads.
        let pair: Vec<u16> = "😀".encode_utf16().collect();
        out.clear();
        decoder.decode(&pair[..1], &mut out);
        assert!(out.is_empty());
        decoder.decode(&pair[1..], &mut out);
        assert_eq!(out, "😀".as_bytes());
        // Lone low surrogate is replaced.
        out.clear();
        decoder.decode(&[0xDC00, b'x' as u16], &mut out);
        assert_eq!(out, "\u{FFFD}x".as_bytes());
    }
}
