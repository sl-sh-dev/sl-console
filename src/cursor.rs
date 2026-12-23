//! Cursor movement.

use crate::console::*;
use std::fmt;
use std::io::{self, Error, Write};
use std::ops;
use std::time::{Duration, Instant};

/// The timeout of an escape code control sequence, in milliseconds.
const CONTROL_SEQUENCE_TIMEOUT: u64 = 100;

derive_csi_sequence!("Hide the cursor.", Hide, "?25l");
derive_csi_sequence!("Show the cursor.", Show, "?25h");

derive_csi_sequence!("Restore the cursor.", Restore, "u");
derive_csi_sequence!("Save the cursor.", Save, "s");

derive_csi_sequence!(
    "Change the cursor style to blinking block",
    BlinkingBlock,
    "\x31 q"
);
derive_csi_sequence!(
    "Change the cursor style to steady block",
    SteadyBlock,
    "\x32 q"
);
derive_csi_sequence!(
    "Change the cursor style to blinking underline",
    BlinkingUnderline,
    "\x33 q"
);
derive_csi_sequence!(
    "Change the cursor style to steady underline",
    SteadyUnderline,
    "\x34 q"
);
derive_csi_sequence!(
    "Change the cursor style to blinking bar",
    BlinkingBar,
    "\x35 q"
);
derive_csi_sequence!("Change the cursor style to steady bar", SteadyBar, "\x36 q");

/// Goto some position ((1,1)-based).
///
/// # Why one-based?
///
/// ANSI escapes are very poorly designed, and one of the many odd aspects is being one-based. This
/// can be quite strange at first, but it is not that big of an obstruction once you get used to
/// it.
///
/// # Example
///
/// ```rust
/// extern crate sl_console;
///
/// fn main() {
///     print!("{}{}Stuff", sl_console::clear::All, sl_console::cursor::Goto(5, 3));
/// }
/// ```
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Goto(pub u16, pub u16);

impl From<Goto> for String {
    fn from(this: Goto) -> String {
        format!("\x1B[{};{}H", this.1, this.0)
    }
}

impl Default for Goto {
    fn default() -> Goto {
        Goto(1, 1)
    }
}

impl fmt::Display for Goto {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        debug_assert!(self != &Goto(0, 0), "Goto is one-based.");
        write!(f, "\x1B[{};{}H", self.1, self.0)
    }
}

/// Move cursor left.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Left(pub u16);

impl From<Left> for String {
    fn from(this: Left) -> String {
        format!("\x1B[{}D", this.0)
    }
}

impl fmt::Display for Left {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "\x1B[{}D", self.0)
    }
}

/// Move cursor right.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Right(pub u16);

impl From<Right> for String {
    fn from(this: Right) -> String {
        format!("\x1B[{}C", this.0)
    }
}

impl fmt::Display for Right {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "\x1B[{}C", self.0)
    }
}

/// Move cursor up.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Up(pub u16);

impl From<Up> for String {
    fn from(this: Up) -> String {
        format!("\x1B[{}A", this.0)
    }
}

impl fmt::Display for Up {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "\x1B[{}A", self.0)
    }
}

/// Move cursor down.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Down(pub u16);

impl From<Down> for String {
    fn from(this: Down) -> String {
        format!("\x1B[{}B", this.0)
    }
}

impl fmt::Display for Down {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "\x1B[{}B", self.0)
    }
}

/// Move the cursor to (x, y) (one-based) on the console.
///
/// This a convenience wrapper that writes [`Goto`] to [`conout_r`] and flushes.
pub fn goto(x: u16, y: u16) -> io::Result<()> {
    let mut conout = conout_r()?.lock();
    write!(conout, "{}", Goto(x, y))?;
    conout.flush()?;
    Ok(())
}

/// Return the current cursor position as (x, y), one-based.
///
/// This writes a cursor position request to the console and reads the
/// terminal's reply, so it needs raw mode to work reliably (otherwise the
/// reply is line buffered and echoed).  Input that arrives before the reply
/// (keys typed ahead) will be discarded.  Times out after 100ms.
///
/// A modified F3 key (`ESC [ 1 ; 2..8 R`) typed just before the reply is
/// indistinguishable from a reply with the cursor in row 1 and will be
/// returned as the position.
pub fn cursor_pos() -> io::Result<(u16, u16)> {
    {
        let mut conout = conout_r()?.lock();
        // Where is the cursor?
        // Use `ESC [ 6 n`.
        write!(conout, "\x1B[6n")?;
        conout.flush()?;
    }

    let mut conin = conin_r()?.lock();
    read_cursor_pos(&mut conin, Duration::from_millis(CONTROL_SEQUENCE_TIMEOUT))
}

/// Read and parse the reply to a cursor position request.
fn read_cursor_pos<R: ConsoleRead + ?Sized>(
    conin: &mut R,
    timeout: Duration,
) -> io::Result<(u16, u16)> {
    let mut buf: [u8; 1] = [0];
    let mut read_chars = Vec::new();

    let now = Instant::now();
    // Read until a complete reply has been read (typed ahead input, which
    // may include an 'R', is skipped).
    while now.elapsed() < timeout {
        // saturating_sub, elapsed may have passed timeout since the loop check.
        match conin.read_timeout(&mut buf, Some(timeout.saturating_sub(now.elapsed()))) {
            Ok(1) => {
                read_chars.push(buf[0]);
                if buf[0] == b'R'
                    && let Some(pos) = parse_cursor_pos(&read_chars)
                {
                    return Ok(pos);
                }
            }
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Unexpected EOF.",
                ));
            }
            Ok(_) => {}
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(err) => return Err(err),
        }
    }

    Err(Error::other("Cursor position detection timed out."))
}

/// Parse the coordinates from a cursor position reply (`ESC [ Cy ; Cx R`) at
/// the end of `reply`, which may be preceded by other input.  Returns (x, y).
fn parse_cursor_pos(reply: &[u8]) -> Option<(u16, u16)> {
    let reply = reply.strip_suffix(b"R")?;
    // Work on bytes, other (possibly non-UTF-8) input may precede the reply.
    let beg = reply.windows(2).rposition(|w| w == b"\x1B[")?;
    let coords = std::str::from_utf8(&reply[beg + 2..]).ok()?;
    let (cy, cx) = coords.split_once(';')?;
    Some((cx.parse().ok()?, cy.parse().ok()?))
}

/// Hide the cursor for the lifetime of this struct.
/// It will hide the cursor on creation with from() and show it back on drop().
pub struct HideCursor<W: ConsoleWrite> {
    /// The output target.
    output: W,
}

impl<W: ConsoleWrite> HideCursor<W> {
    /// Create a hide cursor wrapper struct for the provided output and hides the cursor.
    ///
    /// # Panics
    ///
    /// Panics if the escape sequence to hide the cursor can not be written.
    #[allow(clippy::should_implement_trait)]
    pub fn from(mut output: W) -> Self {
        write!(output, "{}", Hide).expect("hide the cursor");
        HideCursor { output }
    }
}

impl<W: ConsoleWrite> Drop for HideCursor<W> {
    fn drop(&mut self) {
        // Do not panic in drop (could abort if already unwinding).
        let _ = write!(self, "{}", Show);
        let _ = self.flush();
    }
}

impl<W: ConsoleWrite> ops::Deref for HideCursor<W> {
    type Target = W;

    fn deref(&self) -> &W {
        &self.output
    }
}

impl<W: ConsoleWrite> ops::DerefMut for HideCursor<W> {
    fn deref_mut(&mut self) -> &mut W {
        &mut self.output
    }
}

impl<W: ConsoleWrite> Write for HideCursor<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

impl<W: ConsoleWrite> ConsoleWrite for HideCursor<W> {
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
    use crate::test_util::{Input, MockConsole};

    fn s<T: AsRef<str>>(t: T) -> String {
        t.as_ref().to_string()
    }

    #[test]
    fn test_sequences() {
        assert_eq!(Hide.to_string(), "\x1B[?25l");
        assert_eq!(Show.to_string(), "\x1B[?25h");
        assert_eq!(Restore.to_string(), "\x1B[u");
        assert_eq!(Save.to_string(), "\x1B[s");
        assert_eq!(BlinkingBlock.to_string(), "\x1B[1 q");
        assert_eq!(SteadyBlock.to_string(), "\x1B[2 q");
        assert_eq!(BlinkingUnderline.to_string(), "\x1B[3 q");
        assert_eq!(SteadyUnderline.to_string(), "\x1B[4 q");
        assert_eq!(BlinkingBar.to_string(), "\x1B[5 q");
        assert_eq!(SteadyBar.to_string(), "\x1B[6 q");
        // AsRef impls from derive_csi_sequence!
        assert_eq!(s(Hide), "\x1B[?25l");
        let bytes: &[u8] = Show.as_ref();
        assert_eq!(bytes, b"\x1B[?25h");
    }

    #[test]
    fn test_movement() {
        assert_eq!(Goto(5, 3).to_string(), "\x1B[3;5H");
        assert_eq!(String::from(Goto(5, 3)), "\x1B[3;5H");
        assert_eq!(Goto::default(), Goto(1, 1));
        assert_eq!(
            String::from(Goto(u16::MAX, 1)),
            format!("\x1B[1;{}H", u16::MAX)
        );
        assert_eq!(Left(4).to_string(), "\x1B[4D");
        assert_eq!(String::from(Left(4)), "\x1B[4D");
        assert_eq!(Right(12).to_string(), "\x1B[12C");
        assert_eq!(String::from(Right(12)), "\x1B[12C");
        assert_eq!(Up(1).to_string(), "\x1B[1A");
        assert_eq!(String::from(Up(1)), "\x1B[1A");
        assert_eq!(Down(300).to_string(), "\x1B[300B");
        assert_eq!(String::from(Down(300)), "\x1B[300B");
    }

    #[test]
    fn test_parse_cursor_pos() {
        assert_eq!(parse_cursor_pos(b"\x1B[12;5R"), Some((5, 12)));
        assert_eq!(parse_cursor_pos(b"\x1B[1;1R"), Some((1, 1)));
        // Typed ahead input before the reply (including non-ASCII and
        // invalid UTF-8).
        assert_eq!(parse_cursor_pos("é\x1B[12;5R".as_bytes()), Some((5, 12)));
        assert_eq!(parse_cursor_pos(b"\xC3\x1B[12;5R"), Some((5, 12)));
        assert_eq!(parse_cursor_pos(b"\x1B[A\x1B[2;3R"), Some((3, 2)));
        // Not a reply.
        assert_eq!(parse_cursor_pos(b"[12;5R"), None);
        assert_eq!(parse_cursor_pos(b"\x1B[12;5RR"), None);
        // Garbage
        assert_eq!(parse_cursor_pos(b"R"), None);
        assert_eq!(parse_cursor_pos(b"\x1B[12R"), None);
        assert_eq!(parse_cursor_pos(b"\x1B[a;bR"), None);
        assert_eq!(parse_cursor_pos(b"\x1B[12;5"), None);
        assert_eq!(parse_cursor_pos(b"\x1B[99999;5R"), None);
    }

    #[test]
    fn test_read_cursor_pos() {
        let timeout = Duration::from_millis(100);
        // Reply split over reads with timeouts and interrupts in between.
        let mut con = MockConsole::with_input([
            Input::Data(b"\x1B[".to_vec()),
            Input::WouldBlock,
            Input::Interrupted,
            Input::Data(b"7;9R".to_vec()),
            Input::Data(b"x".to_vec()),
        ]);
        assert_eq!(read_cursor_pos(&mut con, timeout).unwrap(), (9, 7));
        // Stops reading at the R.
        assert_eq!(con.state.borrow().input.len(), 1);

        let mut con = MockConsole::with_bytes(b"\x1B[7;");
        let err = read_cursor_pos(&mut con, timeout).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

        let mut con = MockConsole::with_input([Input::Error(io::ErrorKind::BrokenPipe)]);
        let err = read_cursor_pos(&mut con, timeout).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);

        // Typed ahead R (and F3, ESC O R) do not end the reply.
        let mut con = MockConsole::with_bytes(b"R\x1BOR\x1B[3;4R");
        assert_eq!(read_cursor_pos(&mut con, timeout).unwrap(), (4, 3));

        // Not a reply, keeps reading until EOF.
        let mut con = MockConsole::with_bytes(b"\x1B[x;yR");
        assert!(read_cursor_pos(&mut con, timeout).is_err());

        // No reply before the timeout.
        let mut con = MockConsole::with_input((0..10).map(|_| Input::WouldBlock));
        let err = read_cursor_pos(&mut con, Duration::ZERO).unwrap_err();
        assert!(err.to_string().contains("timed out"));
    }

    #[test]
    fn test_hide_cursor() {
        let con = MockConsole::new();
        {
            let mut hide = HideCursor::from(con.clone());
            write!(hide, "x").unwrap();
            hide.flush().unwrap();
            assert!(!hide.set_raw_mode(true).unwrap());
            assert!(hide.is_raw_mode());
            assert!(hide.state.borrow().raw);
            ops::DerefMut::deref_mut(&mut hide).write_all(b"y").unwrap();
        }
        assert_eq!(con.output_str(), "\x1B[?25lxy\x1B[?25h");
        assert_eq!(con.state.borrow().flushes, 2);
    }
}
