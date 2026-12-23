//! Test helpers: a scriptable mock console.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::time::Duration;

use crate::console::{ConsoleRead, ConsoleWrite};
use crate::event::Event;
use crate::input::event_and_raw;

/// One step of scripted console input.
#[derive(Debug)]
pub enum Input {
    /// Bytes that arrive together (one read gets at most these).
    Data(Vec<u8>),
    /// A read finds nothing (WouldBlock, i.e. a timeout).
    WouldBlock,
    /// A read is interrupted by a signal.
    Interrupted,
    /// A read fails with this error kind.
    Error(io::ErrorKind),
}

/// Shared state of a [`MockConsole`].
#[derive(Debug, Default)]
pub struct MockState {
    /// Remaining scripted input, an empty script is EOF.
    pub input: VecDeque<Input>,
    /// Everything written.
    pub output: Vec<u8>,
    /// Number of flushes.
    pub flushes: usize,
    /// Current raw mode.
    pub raw: bool,
    /// If set then set_raw_mode fails with this error kind.
    pub raw_error: Option<io::ErrorKind>,
    /// Leftover byte from parsing events (like ConsoleIn).
    pub leftover: Option<u8>,
    /// How long to wait after a lone Esc (like ConsoleIn).
    pub esc_timeout: Option<Duration>,
    /// Timeouts passed to read_timeout.
    pub timeouts: Vec<Option<Duration>>,
}

/// A mock console implementing ConsoleRead and ConsoleWrite.
///
/// Clones share state so a test can keep a handle to inspect it after the
/// console was moved into a wrapper.
#[derive(Debug, Clone, Default)]
pub struct MockConsole {
    pub state: Rc<RefCell<MockState>>,
}

impl MockConsole {
    /// A console with no input (EOF).
    pub fn new() -> Self {
        Self::default()
    }

    /// A console whose input is the script.
    pub fn with_input(input: impl IntoIterator<Item = Input>) -> Self {
        let con = Self::new();
        con.state.borrow_mut().input = input.into_iter().collect();
        con
    }

    /// A console with all of bytes available in one read.
    pub fn with_bytes(bytes: &[u8]) -> Self {
        Self::with_input([Input::Data(bytes.to_vec())])
    }

    /// Everything written so far.
    pub fn output(&self) -> Vec<u8> {
        self.state.borrow().output.clone()
    }

    /// Everything written so far as a String.
    pub fn output_str(&self) -> String {
        String::from_utf8(self.output()).unwrap()
    }
}

impl Read for MockConsole {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut state = self.state.borrow_mut();
        match state.input.pop_front() {
            None => Ok(0),
            Some(Input::Data(mut data)) => {
                let n = data.len().min(buf.len());
                buf[..n].copy_from_slice(&data[..n]);
                if n < data.len() {
                    state.input.push_front(Input::Data(data.split_off(n)));
                }
                Ok(n)
            }
            Some(Input::WouldBlock) => Err(io::Error::new(io::ErrorKind::WouldBlock, "mock")),
            Some(Input::Interrupted) => Err(io::Error::new(io::ErrorKind::Interrupted, "mock")),
            Some(Input::Error(kind)) => Err(io::Error::new(kind, "mock")),
        }
    }
}

impl ConsoleRead for MockConsole {
    fn get_event_and_raw(
        &mut self,
        timeout: Option<Duration>,
    ) -> Option<io::Result<(Event, Vec<u8>)>> {
        let mut leftover = self.state.borrow_mut().leftover.take();
        let esc_timeout = self.state.borrow().esc_timeout;
        let res = event_and_raw(self, timeout, &mut leftover, esc_timeout);
        self.state.borrow_mut().leftover = leftover;
        res
    }

    fn poll(&mut self, _timeout: Option<Duration>) -> bool {
        matches!(self.state.borrow().input.front(), Some(Input::Data(_)))
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        self.state.borrow_mut().timeouts.push(timeout);
        self.read(buf)
    }
}

impl Write for MockConsole {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.state.borrow_mut().output.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.state.borrow_mut().flushes += 1;
        Ok(())
    }
}

impl ConsoleWrite for MockConsole {
    fn set_raw_mode(&mut self, mode: bool) -> io::Result<bool> {
        let mut state = self.state.borrow_mut();
        if let Some(kind) = state.raw_error {
            return Err(io::Error::new(kind, "mock"));
        }
        let prev = state.raw;
        state.raw = mode;
        Ok(prev)
    }

    fn is_raw_mode(&self) -> bool {
        self.state.borrow().raw
    }
}
