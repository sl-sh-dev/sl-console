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
#[derive(Copy, Clone, PartialEq, Eq)]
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
#[derive(Copy, Clone, PartialEq, Eq)]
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
#[derive(Copy, Clone, PartialEq, Eq)]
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
#[derive(Copy, Clone, PartialEq, Eq)]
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
#[derive(Copy, Clone, PartialEq, Eq)]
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
pub fn cursor_pos() -> io::Result<(u16, u16)> {
    let delimiter = b'R';

    {
        let mut conout = conout_r()?.lock();
        // Where is the cursor?
        // Use `ESC [ 6 n`.
        write!(conout, "\x1B[6n")?;
        conout.flush()?;
    }

    let mut conin = conin_r()?.lock();
    let mut buf: [u8; 1] = [0];
    let mut read_chars = Vec::new();

    let timeout = Duration::from_millis(CONTROL_SEQUENCE_TIMEOUT);
    let now = Instant::now();
    while buf[0] != delimiter && now.elapsed() < timeout {
        // saturating_sub, elapsed may have passed timeout since the loop check.
        match conin.read_timeout(&mut buf, Some(timeout.saturating_sub(now.elapsed()))) {
            Ok(1) => {
                read_chars.push(buf[0]);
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

    if read_chars.pop().unwrap_or(b'\0') == delimiter && !read_chars.is_empty() {
        // The answer will look like `ESC [ Cy ; Cx R`.
        // The pop in the if removes and verifies the delimiter
        if let Ok(read_str) = String::from_utf8(read_chars)
            && let Some(beg) = read_str.rfind('[')
        {
            // rfind returns a byte index (there may be non-ASCII input before
            // the reply).
            let mut nums = read_str[beg + 1..].split(';');
            if let (Some(cy), Some(cx)) = (nums.next(), nums.next())
                && let (Ok(cy), Ok(cx)) = (cy.parse::<u16>(), cx.parse::<u16>())
            {
                return Ok((cx, cy));
            }
        }
        return Err(Error::other(
            "Failed to parse coords from chars read from console.",
        ));
    }
    Err(Error::other("Cursor position detection timed out."))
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
