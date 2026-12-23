//! User input: reading events and keys from the console and mouse support.

use std::fmt;
use std::io::{self, Write};
use std::ops;
use std::time::Duration;

use crate::console::{ConsoleRead, ConsoleWrite};
use crate::event::{self, Event, Key, KeyCode};

/// An iterator over input events.
pub struct EventsAndRaw<R> {
    inner: R,
}

impl<R: ConsoleRead> Iterator for EventsAndRaw<R> {
    type Item = Result<(Event, Vec<u8>), io::Error>;

    fn next(&mut self) -> Option<Result<(Event, Vec<u8>), io::Error>> {
        self.inner.get_event_and_raw(None)
    }
}

/// An iterator over input keys.
pub struct Keys<R> {
    inner: R,
}

impl<R: ConsoleRead> Iterator for Keys<R> {
    type Item = Result<Key, io::Error>;

    fn next(&mut self) -> Option<Result<Key, io::Error>> {
        self.inner.get_key()
    }
}

/// An iterator over input events.
pub struct Events<R> {
    inner: R,
}

impl<R: ConsoleRead> Iterator for Events<R> {
    type Item = Result<Event, io::Error>;

    fn next(&mut self) -> Option<Result<Event, io::Error>> {
        self.inner.get_event()
    }
}

/// How long to wait for the rest of a multi-byte sequence (escape sequence or
/// UTF-8 char) once its first byte has been read.  Without this a lone Esc or
/// Alt-O (for instance) could block until the next key press and be merged
/// with it.
pub(crate) const SEQUENCE_TIMEOUT: Duration = Duration::from_millis(50);

/// Like [`SEQUENCE_TIMEOUT`] but for the bytes after `ESC [` if an escape timeout
/// is set.  That is very likely a sequence that arrives in pieces: giving up on
/// it turns its rest into typed characters.
pub(crate) const CSI_TIMEOUT: Duration = Duration::from_millis(500);

/// Iterator over the remaining bytes of a sequence, each with a short timeout.
///
/// Ends (or returns an error) if no byte arrives within timeout.
struct SequenceBytes<'a, R: ?Sized> {
    source: &'a mut R,
    timeout: Duration,
}

impl<R: ConsoleRead + ?Sized> Iterator for SequenceBytes<'_, R> {
    type Item = io::Result<u8>;

    fn next(&mut self) -> Option<io::Result<u8>> {
        let mut buf = [0_u8; 1];
        loop {
            return match self.source.read_timeout(&mut buf, Some(self.timeout)) {
                Ok(0) => None,
                Ok(_) => Some(Ok(buf[0])),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => Some(Err(e)),
            };
        }
    }
}

/// The rest of a sequence that has started.
fn sequence_bytes<R: ConsoleRead + ?Sized>(source: &mut R) -> SequenceBytes<'_, R> {
    SequenceBytes {
        source,
        timeout: SEQUENCE_TIMEOUT,
    }
}

/// Get the next input event and the bytes that define it.
///
/// If timeout is None this blocks until input is available, otherwise it
/// returns a WouldBlock error if no input arrives before timeout.  leftover
/// holds a byte that was read but not used by the previous event.
///
/// esc_timeout is how long to wait for the rest of an escape sequence after an
/// Esc that arrived on its own, None reports it as the Esc key at once (see
/// [`Conin::set_escape_timeout`](crate::console::Conin::set_escape_timeout)).
/// If set there is also more time for the rest of a sequence (CSI_TIMEOUT).
pub(crate) fn event_and_raw<R: ConsoleRead + ?Sized>(
    source: &mut R,
    timeout: Option<Duration>,
    leftover: &mut Option<u8>,
    esc_timeout: Option<Duration>,
) -> Option<io::Result<(Event, Vec<u8>)>> {
    const ESC: u8 = b'\x1B';
    let esc_key = || Ok((Event::Key(Key::new(KeyCode::Esc)), vec![ESC]));

    // Get the first byte of the event and the next byte if it is already
    // known.
    let (first, second) = if let Some(ch) = leftover.take() {
        // We have a leftover byte, use it.
        if ch == ESC {
            // Need the next byte to tell an Esc from an escape sequence.
            match sequence_bytes(source).next() {
                Some(Ok(next)) => (ch, Some(next)),
                // Nothing (more) is ready, this was the Esc key.
                _ => return Some(esc_key()),
            }
        } else {
            (ch, None)
        }
    } else {
        // Here we read two bytes at a time. We need to distinguish between single ESC key
        // presses, and escape sequences (which start with ESC or a x1B byte). The idea is that
        // if this is an escape sequence, we will read multiple bytes (the first byte being ESC)
        // but if this is a single ESC keypress, we will only read a single byte.
        let mut buf = [0u8; 2];
        match source.read_timeout(&mut buf, timeout) {
            Ok(0) => return None,
            Ok(1) if buf[0] == ESC => {
                let next = esc_timeout
                    .and_then(|timeout| SequenceBytes { source, timeout }.next())
                    .and_then(Result::ok);
                match next {
                    Some(next) => (ESC, Some(next)),
                    // Nothing came after it (or not waiting), the Esc key.
                    None => return Some(esc_key()),
                }
            }
            Ok(1) => (buf[0], None),
            Ok(2) => (buf[0], Some(buf[1])),
            Ok(_) => unreachable!(),
            Err(e) => return Some(Err(e)),
        }
    };

    if first == ESC && second == Some(ESC) {
        // Two (or more) Esc presses arrived together (fast or held down
        // Esc), report one Esc and keep the next for the following event.
        // Note this means a terminal that sends Alt-<seq> as ESC <seq> (rxvt
        // Alt + arrow for instance) is reported as Esc then <seq>.
        *leftover = Some(ESC);
        return Some(esc_key());
    }

    let timeout = if esc_timeout.is_some() && first == ESC && second == Some(b'[') {
        CSI_TIMEOUT
    } else {
        SEQUENCE_TIMEOUT
    };
    let option_iter = &mut second.into_iter();
    let (event, raw, pushback) = {
        let rest = SequenceBytes { source, timeout };
        let mut iter = option_iter.map(Ok).chain(rest);
        parse_event(first, &mut iter)
    };
    // If the option_iter wasn't consumed, keep the byte for later.  A pushed
    // back byte was read after it (so they can not both be set).
    *leftover = option_iter.next().or(pushback);
    Some(Ok((event, raw)))
}

/// Parse an event, returns the event, its raw bytes and a byte that was read
/// but belongs to the next event (if any).
fn parse_event<I>(item: u8, iter: &mut I) -> (Event, Vec<u8>, Option<u8>)
where
    I: Iterator<Item = io::Result<u8>>,
{
    let mut buf = vec![item];
    let mut iter = iter.inspect(|byte| {
        if let Ok(byte) = *byte {
            buf.push(byte);
        }
    });
    // Bad or incomplete input (including an iterator error mid sequence) is
    // reported as Event::Unsupported (or Esc).
    let (event, pushback) = event::parse_event_pushback(item, &mut iter);
    if pushback.is_some() {
        buf.pop();
    }
    (event, buf, pushback)
}

/// Extension to `ConsoleRead` trait.
pub trait ConsoleReadExt {
    /// An iterator over input events and the raw bytes that make them.
    fn events_and_raw(self) -> EventsAndRaw<Self>
    where
        Self: Sized;

    /// An iterator over input events.
    fn events(self) -> Events<Self>
    where
        Self: Sized;

    /// An iterator over key inputs.
    fn keys(self) -> Keys<Self>
    where
        Self: Sized;

    /// Get the next input event from the console.
    /// This version will block until an event is ready.
    /// Returns None if the Console has no more data vs a read that would block.
    fn get_event(&mut self) -> Option<io::Result<Event>>;

    /// Get the next input event from the console.
    ///
    /// If no data is ready before timeout then will return a WouldBlock error.
    /// Returns None if the Console has no more data vs a read that would block.
    fn get_event_timeout(&mut self, timeout: Duration) -> Option<io::Result<Event>>;

    /// Get the next key event from the console.
    ///
    /// This will skip over non-key events (they will be lost).
    /// This version will block until an event is ready.
    /// Returns None if the Console has no more data.
    fn get_key(&mut self) -> Option<io::Result<Key>>;
}

impl<R: ConsoleRead> ConsoleReadExt for R {
    fn events_and_raw(self) -> EventsAndRaw<Self> {
        EventsAndRaw { inner: self }
    }

    fn events(self) -> Events<Self> {
        Events { inner: self }
    }

    fn keys(self) -> Keys<Self> {
        Keys { inner: self }
    }

    fn get_event(&mut self) -> Option<io::Result<Event>> {
        match self.get_event_and_raw(None) {
            Some(Ok((event, _raw))) => Some(Ok(event)),
            Some(Err(err)) => Some(Err(err)),
            None => None,
        }
    }

    fn get_event_timeout(&mut self, timeout: Duration) -> Option<io::Result<Event>> {
        match self.get_event_and_raw(Some(timeout)) {
            Some(Ok((event, _raw))) => Some(Ok(event)),
            Some(Err(err)) => Some(Err(err)),
            None => None,
        }
    }

    fn get_key(&mut self) -> Option<io::Result<Key>> {
        loop {
            match self.get_event() {
                Some(Ok(Event::Key(k))) => return Some(Ok(k)),
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Some(Err(e)),
                None => return None,
            }
        }
    }
}

derive_csi_sequence!(
    "Enable bracketed paste: the terminal reports pasted text between \
     [`Event::PasteStart`] and [`Event::PasteEnd`] (if it supports it).  \
     Disable it with [`DisableBracketedPaste`] before exiting.",
    EnableBracketedPaste,
    "?2004h"
);
derive_csi_sequence!("Disable bracketed paste.", DisableBracketedPaste, "?2004l");

/// A sequence of escape codes to enable terminal mouse support.
const ENTER_MOUSE_SEQUENCE: &str = csi!("?1000h\x1b[?1002h\x1b[?1015h\x1b[?1006h");

/// A sequence of escape codes to disable terminal mouse support.
const EXIT_MOUSE_SEQUENCE: &str = csi!("?1006l\x1b[?1015l\x1b[?1002l\x1b[?1000l");

/// Extension trait for ConsoleWrite to turn mouse support on or off for the console.
pub trait ConsoleMouseExt {
    /// Turn mouse support on for the console.
    fn mouse_on(&mut self) -> io::Result<()>;

    /// Turn mouse support off for the console.
    fn mouse_off(&mut self) -> io::Result<()>;
}

impl<W: ConsoleWrite> ConsoleMouseExt for W {
    fn mouse_on(&mut self) -> io::Result<()> {
        self.write_all(ENTER_MOUSE_SEQUENCE.as_bytes())?;
        Ok(())
    }

    fn mouse_off(&mut self) -> io::Result<()> {
        self.write_all(EXIT_MOUSE_SEQUENCE.as_bytes())?;
        Ok(())
    }
}

/// A terminal with added mouse support.
///
/// This can be obtained through the `From` implementations.
/// You can use this if you want an RAII guard around terminal mouse support.
pub struct MouseTerminal<W: ConsoleWrite> {
    term: W,
}

impl<W: ConsoleWrite> From<W> for MouseTerminal<W> {
    /// Enable mouse support on from and wrap it.
    ///
    /// # Panics
    ///
    /// Panics if the escape sequence to enable mouse support can not be
    /// written.
    fn from(mut from: W) -> MouseTerminal<W> {
        from.write_all(ENTER_MOUSE_SEQUENCE.as_bytes()).unwrap();

        MouseTerminal { term: from }
    }
}

impl<W: ConsoleWrite> Drop for MouseTerminal<W> {
    fn drop(&mut self) {
        // Do not panic in drop (could abort if already unwinding).
        let _ = self.term.write_all(EXIT_MOUSE_SEQUENCE.as_bytes());
        let _ = self.term.flush();
    }
}

impl<W: ConsoleWrite> ops::Deref for MouseTerminal<W> {
    type Target = W;

    fn deref(&self) -> &W {
        &self.term
    }
}

impl<W: ConsoleWrite> ops::DerefMut for MouseTerminal<W> {
    fn deref_mut(&mut self) -> &mut W {
        &mut self.term
    }
}

impl<W: ConsoleWrite> Write for MouseTerminal<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.term.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.term.flush()
    }
}

impl<W: ConsoleWrite> ConsoleWrite for MouseTerminal<W> {
    fn set_raw_mode(&mut self, mode: bool) -> io::Result<bool> {
        self.term.set_raw_mode(mode)
    }

    fn is_raw_mode(&self) -> bool {
        self.term.is_raw_mode()
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::test_util::{Input, MockConsole};
    use event::{Event, Key, KeyCode, KeyMod, MouseButton, MouseEvent};

    fn bytes(b: &[u8]) -> MockConsole {
        MockConsole::with_bytes(b)
    }

    #[test]
    fn test_keys() {
        let mut i = bytes(b"\x1Bayo\x7F\x1B[D").keys();

        assert_eq!(
            i.next().unwrap().unwrap(),
            Key::new_mod(KeyCode::Char('a'), KeyMod::Alt)
        );
        assert_eq!(i.next().unwrap().unwrap(), Key::new(KeyCode::Char('y')));
        assert_eq!(i.next().unwrap().unwrap(), Key::new(KeyCode::Char('o')));
        assert_eq!(i.next().unwrap().unwrap(), Key::new(KeyCode::Backspace));
        assert_eq!(i.next().unwrap().unwrap(), Key::new(KeyCode::Left));
        assert!(i.next().is_none());
    }

    #[test]
    fn test_events() {
        let mut i = bytes(
            b"\x1B[\x00bc\x7F\x1B[D\
                    \x1B[M\x60\x22\x24\x1B[<0;2;4;M\x1B[32;2;4M\x1B[<0;2;4;m\x1B[35;2;4Mb",
        )
        .events();

        // A control char ends the sequence, ESC [ was Alt-[.
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Key(Key::new_mod(KeyCode::Char('['), KeyMod::Alt))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Key(Key::new(KeyCode::Null))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Key(Key::new(KeyCode::Char('b')))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Key(Key::new(KeyCode::Char('c')))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Key(Key::new(KeyCode::Backspace))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Key(Key::new(KeyCode::Left))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Mouse(MouseEvent::Press(MouseButton::WheelUp, 2, 4))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Mouse(MouseEvent::Press(MouseButton::Left, 2, 4))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Mouse(MouseEvent::Press(MouseButton::Left, 2, 4))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Mouse(MouseEvent::Release(2, 4))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Mouse(MouseEvent::Release(2, 4))
        );
        assert_eq!(
            i.next().unwrap().unwrap(),
            Event::Key(Key::new(KeyCode::Char('b')))
        );
        assert!(i.next().is_none());
    }

    #[test]
    fn test_events_and_raw() {
        let input = b"\x1B[\x00bc\x7F\x1B[D\
                    \x1B[M\x60\x22\x24\x1B[<0;2;4;M\x1B[32;2;4M\x1B[<0;2;4;m\x1B[35;2;4Mb";
        let mut output = Vec::<u8>::new();
        {
            let mut i = bytes(input)
                .events_and_raw()
                .map(|res| res.unwrap())
                .inspect(|(_, raw)| {
                    output.extend(raw);
                })
                .map(|(event, _)| event);

            assert_eq!(
                i.next().unwrap(),
                Event::Key(Key::new_mod(KeyCode::Char('['), KeyMod::Alt))
            );
            assert_eq!(i.next().unwrap(), Event::Key(Key::new(KeyCode::Null)));
            assert_eq!(i.next().unwrap(), Event::Key(Key::new(KeyCode::Char('b'))));
            assert_eq!(i.next().unwrap(), Event::Key(Key::new(KeyCode::Char('c'))));
            assert_eq!(i.next().unwrap(), Event::Key(Key::new(KeyCode::Backspace)));
            assert_eq!(i.next().unwrap(), Event::Key(Key::new(KeyCode::Left)));
            assert_eq!(
                i.next().unwrap(),
                Event::Mouse(MouseEvent::Press(MouseButton::WheelUp, 2, 4))
            );
            assert_eq!(
                i.next().unwrap(),
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 2, 4))
            );
            assert_eq!(
                i.next().unwrap(),
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 2, 4))
            );
            assert_eq!(i.next().unwrap(), Event::Mouse(MouseEvent::Release(2, 4)));
            assert_eq!(i.next().unwrap(), Event::Mouse(MouseEvent::Release(2, 4)));
            assert_eq!(i.next().unwrap(), Event::Key(Key::new(KeyCode::Char('b'))));
            assert!(i.next().is_none());
        }

        assert_eq!(input.to_vec(), output)
    }

    #[test]
    fn test_function_keys() {
        let mut st = bytes(b"\x1BOP\x1BOQ\x1BOR\x1BOS").keys();
        for i in 1..5 {
            assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::F(i)));
        }

        let mut st = bytes(
            b"\x1B[11~\x1B[12~\x1B[13~\x1B[14~\x1B[15~\
        \x1B[17~\x1B[18~\x1B[19~\x1B[20~\x1B[21~\x1B[23~\x1B[24~",
        )
        .keys();
        for i in 1..13 {
            assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::F(i)));
        }
    }

    #[test]
    fn test_special_keys() {
        let mut st = bytes(b"\x1B[2~\x1B[H\x1B[7~\x1B[5~\x1B[3~\x1B[F\x1B[8~\x1B[6~").keys();
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Insert));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Home));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Home));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::PageUp));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Delete));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::End));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::End));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::PageDown));
        assert!(st.next().is_none());
    }

    #[test]
    fn test_esc_after_char() {
        // The Esc ends up as the leftover byte from the two byte read, it
        // must still be an Esc (it used to be lost or merged with the next
        // key).
        let mut st = bytes(b"x\x1B").keys();
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Char('x')));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Esc));
        assert!(st.next().is_none());
    }

    #[test]
    fn test_repeated_esc() {
        // Held down (or quickly repeated) Esc is several Escs, not Alt-Esc.
        let mut st = bytes(b"\x1B\x1B").keys();
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Esc));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Esc));
        assert!(st.next().is_none());

        let mut st = bytes(b"x\x1B\x1B\x1B\x1B[A").keys();
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Char('x')));
        for _ in 0..3 {
            assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Esc));
        }
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Up));
        assert!(st.next().is_none());
    }

    #[test]
    fn test_utf8_chars() {
        let mut st = bytes("é€😀a".as_bytes()).keys();
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Char('é')));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Char('€')));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Char('😀')));
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Char('a')));
        assert!(st.next().is_none());
    }

    #[test]
    fn test_esc_key() {
        let mut st = bytes(b"\x1B").keys();
        assert_eq!(st.next().unwrap().unwrap(), Key::new(KeyCode::Esc));
        assert!(st.next().is_none());
    }

    fn key(code: KeyCode) -> Key {
        Key::new(code)
    }

    fn next_key(con: &mut MockConsole) -> Key {
        match con.get_event_timeout(Duration::from_millis(1)) {
            Some(Ok(Event::Key(key))) => key,
            ev => panic!("expected a key, got {ev:?}"),
        }
    }

    fn assert_would_block<T: std::fmt::Debug>(res: Option<io::Result<T>>) {
        match res {
            Some(Err(err)) => assert_eq!(err.kind(), io::ErrorKind::WouldBlock),
            res => panic!("expected WouldBlock, got {res:?}"),
        }
    }

    #[test]
    fn test_get_event_api() {
        let mut con = MockConsole::with_input([
            Input::Data(b"a".to_vec()),
            Input::WouldBlock,
            Input::Data(b"\x1B[<0;3;4M".to_vec()),
        ]);
        let timeout = Duration::from_millis(7);
        assert_eq!(
            con.get_event_timeout(timeout).unwrap().unwrap(),
            Event::Key(key(KeyCode::Char('a')))
        );
        // The caller's timeout is used for the first read.
        assert_eq!(con.state.borrow().timeouts[0], Some(timeout));
        assert_would_block(con.get_event_timeout(timeout));
        assert_eq!(
            con.get_event().unwrap().unwrap(),
            Event::Mouse(MouseEvent::Press(MouseButton::Left, 3, 4))
        );
        // Blocking reads pass no timeout.
        assert_eq!(con.state.borrow().timeouts[2], None);
        // EOF
        assert!(con.get_event().is_none());
        assert!(con.get_event_timeout(timeout).is_none());
    }

    #[test]
    fn test_bracketed_paste() {
        assert_eq!(EnableBracketedPaste.to_string(), "\x1B[?2004h");
        assert_eq!(DisableBracketedPaste.to_string(), "\x1B[?2004l");
        assert_eq!(AsRef::<[u8]>::as_ref(&EnableBracketedPaste), b"\x1B[?2004h");
        // Pasted text arrives as keys between the start and end events.
        let con = bytes(b"a\x1B[200~jk\x1B[201~b");
        let events: Vec<_> = con.events().map(|e| e.unwrap()).collect();
        assert_eq!(
            events,
            vec![
                Event::Key(key(KeyCode::Char('a'))),
                Event::PasteStart,
                Event::Key(key(KeyCode::Char('j'))),
                Event::Key(key(KeyCode::Char('k'))),
                Event::PasteEnd,
                Event::Key(key(KeyCode::Char('b'))),
            ]
        );
    }

    #[test]
    fn test_get_key() {
        // Non-key events are skipped.
        let mut con = bytes(b"\x1B[<0;3;4M\x1B[200~z\x1B[201~");
        assert_eq!(con.get_key().unwrap().unwrap(), key(KeyCode::Char('z')));
        assert!(con.get_key().is_none());

        // Errors are returned.
        let mut con = MockConsole::with_input([Input::Error(io::ErrorKind::BrokenPipe)]);
        let err = con.get_key().unwrap().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
        assert!(con.get_key().is_none());
    }

    #[test]
    fn test_iterators_report_errors() {
        let con = MockConsole::with_input([
            Input::Data(b"a".to_vec()),
            Input::Error(io::ErrorKind::Other),
            Input::Data(b"b".to_vec()),
        ]);
        let events: Vec<_> = con.events().collect();
        assert_eq!(events.len(), 3);
        assert_eq!(
            *events[0].as_ref().unwrap(),
            Event::Key(key(KeyCode::Char('a')))
        );
        assert_eq!(events[1].as_ref().unwrap_err().kind(), io::ErrorKind::Other);
        assert_eq!(
            *events[2].as_ref().unwrap(),
            Event::Key(key(KeyCode::Char('b')))
        );

        let con = MockConsole::with_input([
            Input::Error(io::ErrorKind::Other),
            Input::Data(b"\x1B[A".to_vec()),
        ]);
        let raw: Vec<_> = con.events_and_raw().collect();
        assert!(raw[0].is_err());
        assert_eq!(
            *raw[1].as_ref().unwrap(),
            (Event::Key(key(KeyCode::Up)), b"\x1B[A".to_vec())
        );
    }

    #[test]
    fn test_sequence_split_across_reads() {
        // The rest of a sequence is read with the sequence timeout.
        let mut con = MockConsole::with_input([
            Input::Data(b"\x1B[".to_vec()),
            Input::Data(b"1;5".to_vec()),
            Input::Data(b"A".to_vec()),
        ]);
        assert_eq!(next_key(&mut con), Key::new_mod(KeyCode::Up, KeyMod::Ctrl));
        let timeouts = con.state.borrow().timeouts.clone();
        assert!(timeouts[1..].iter().all(|t| *t == Some(SEQUENCE_TIMEOUT)));

        // Leftover Esc followed by the rest of a sequence in a later read.
        let mut con =
            MockConsole::with_input([Input::Data(b"a\x1B".to_vec()), Input::Data(b"[B".to_vec())]);
        assert_eq!(next_key(&mut con), key(KeyCode::Char('a')));
        assert_eq!(next_key(&mut con), key(KeyCode::Down));

        // UTF-8 char split over reads.
        let mut con = MockConsole::with_input([
            Input::Data(vec![0xE2]),
            Input::Data(vec![0x82]),
            Input::Data(vec![0xAC]),
        ]);
        assert_eq!(next_key(&mut con), key(KeyCode::Char('€')));
    }

    #[test]
    fn test_sequence_timeout() {
        // Nothing follows ESC [ in time, it is Alt-[ and the next byte is a
        // new key.
        let mut con = MockConsole::with_input([
            Input::Data(b"\x1B[".to_vec()),
            Input::WouldBlock,
            Input::Data(b"A".to_vec()),
        ]);
        assert_eq!(
            next_key(&mut con),
            Key::new_mod(KeyCode::Char('['), KeyMod::Alt)
        );
        assert_eq!(next_key(&mut con), key(KeyCode::Char('A')));

        let mut con = MockConsole::with_input([Input::Data(b"\x1BO".to_vec()), Input::WouldBlock]);
        assert_eq!(
            next_key(&mut con),
            Key::new_mod(KeyCode::Char('O'), KeyMod::Alt)
        );

        // A leftover Esc with nothing after it is Esc (it used to be merged
        // with the next key press, Alt-j here).
        let mut con = MockConsole::with_input([
            Input::Data(b"x\x1B".to_vec()),
            Input::WouldBlock,
            Input::Data(b"j".to_vec()),
        ]);
        assert_eq!(next_key(&mut con), key(KeyCode::Char('x')));
        assert_eq!(next_key(&mut con), key(KeyCode::Esc));
        assert_eq!(next_key(&mut con), key(KeyCode::Char('j')));

        // Leftover Esc then another Esc in a later read.
        let mut con = MockConsole::with_input([
            Input::Data(b"x\x1B".to_vec()),
            Input::Data(b"\x1B".to_vec()),
        ]);
        assert_eq!(next_key(&mut con), key(KeyCode::Char('x')));
        assert_eq!(next_key(&mut con), key(KeyCode::Esc));
        assert_eq!(next_key(&mut con), key(KeyCode::Esc));
        assert!(con.get_event().is_none());

        // A truncated sequence is unsupported (with its raw bytes).
        let mut con =
            MockConsole::with_input([Input::Data(b"\x1B[1;5".to_vec()), Input::WouldBlock]);
        assert_eq!(
            con.get_event_and_raw(None).unwrap().unwrap(),
            (
                Event::Unsupported(b"\x1B[1;5".to_vec()),
                b"\x1B[1;5".to_vec()
            )
        );
    }

    #[test]
    fn test_sequence_read_errors() {
        // Interrupted reads are retried.
        let mut con = MockConsole::with_input([
            Input::Data(b"\x1B[".to_vec()),
            Input::Interrupted,
            Input::Data(b"B".to_vec()),
        ]);
        assert_eq!(next_key(&mut con), key(KeyCode::Down));

        // An error mid sequence makes it unsupported.
        let mut con = MockConsole::with_input([
            Input::Data(b"\x1B[1".to_vec()),
            Input::Error(io::ErrorKind::Other),
        ]);
        assert_eq!(
            con.get_event().unwrap().unwrap(),
            Event::Unsupported(b"\x1B[1".to_vec())
        );

        // An error on the first read is returned.
        let mut con = MockConsole::with_input([Input::Error(io::ErrorKind::TimedOut)]);
        assert_eq!(
            con.get_event().unwrap().unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn test_pushback() {
        // A truncated sequence followed by another one does not swallow it.
        let mut con = bytes(b"\x1B[1;5\x1B[A");
        assert_eq!(
            con.get_event_and_raw(None).unwrap().unwrap(),
            (
                Event::Unsupported(b"\x1B[1;5".to_vec()),
                b"\x1B[1;5".to_vec()
            )
        );
        assert_eq!(next_key(&mut con), key(KeyCode::Up));
        // Bad UTF-8 does not eat the next char.
        let mut con = bytes(b"\xC3a");
        assert_eq!(
            con.get_event().unwrap().unwrap(),
            Event::Unsupported(vec![0xC3])
        );
        assert_eq!(next_key(&mut con), key(KeyCode::Char('a')));
        // A truncated sequence then Ctrl-A.
        let mut con = bytes(b"\x1B[2\x01");
        assert!(matches!(
            con.get_event().unwrap().unwrap(),
            Event::Unsupported(_)
        ));
        assert_eq!(
            next_key(&mut con),
            Key::new_mod(KeyCode::Char('a'), KeyMod::Ctrl)
        );
        assert!(con.get_event().is_none());
    }

    #[test]
    fn test_pushback_all_sequences() {
        let up = || Event::Key(key(KeyCode::Up));
        let down = || Event::Key(key(KeyCode::Down));
        let unsupported = |b: &[u8]| Event::Unsupported(b.to_vec());
        let cases: Vec<(&[u8], Vec<Event>)> = vec![
            // Alt-[ / Alt-O then a key sequence in the same read.
            (
                b"\x1B[\x1B[A",
                vec![
                    Event::Key(Key::new_mod(KeyCode::Char('['), KeyMod::Alt)),
                    up(),
                ],
            ),
            (
                b"\x1BO\x1B[B",
                vec![
                    Event::Key(Key::new_mod(KeyCode::Char('O'), KeyMod::Alt)),
                    down(),
                ],
            ),
            // Truncated SS3 / Linux console sequences.
            (b"\x1BO5\x1B[B", vec![unsupported(b"\x1BO5"), down()]),
            (b"\x1B[[\x1B[A", vec![unsupported(b"\x1B[["), up()]),
            // Alt-O and a digit then a char, the char is not lost.
            (
                b"\x1BO2x",
                vec![unsupported(b"\x1BO2"), Event::Key(key(KeyCode::Char('x')))],
            ),
            // CAN/SUB cancel the sequence and are not keys.
            (
                b"\x1B[1;2\x18x",
                vec![
                    unsupported(b"\x1B[1;2\x18"),
                    Event::Key(key(KeyCode::Char('x'))),
                ],
            ),
            (b"\x1B[\x1A", vec![unsupported(b"\x1B[\x1A")]),
            // Other controls end the sequence and are keys.
            (
                b"\x1B[\x01",
                vec![
                    Event::Key(Key::new_mod(KeyCode::Char('['), KeyMod::Alt)),
                    Event::Key(Key::new_mod(KeyCode::Char('a'), KeyMod::Ctrl)),
                ],
            ),
        ];
        for (input, expected) in cases {
            let con = bytes(input);
            let events: Vec<Event> = con.events().map(|e| e.unwrap()).collect();
            assert_eq!(events, expected, "input {input:?}");
        }
        // Raw bytes do not include the pushed back byte.
        let mut con = bytes(b"\x1B[\x1B[A");
        assert_eq!(con.get_event_and_raw(None).unwrap().unwrap().1, b"\x1B[");
        assert_eq!(con.get_event_and_raw(None).unwrap().unwrap().1, b"\x1B[A");
    }

    #[test]
    fn test_cursor_report_not_a_key() {
        let mut con = bytes(b"\x1B[24;1Rx");
        assert_eq!(con.get_key().unwrap().unwrap(), key(KeyCode::Char('x')));
    }

    #[test]
    fn test_mouse_ext() {
        let mut con = MockConsole::new();
        con.mouse_on().unwrap();
        assert_eq!(con.output_str(), ENTER_MOUSE_SEQUENCE);
        con.mouse_off().unwrap();
        assert_eq!(
            con.output_str(),
            format!("{ENTER_MOUSE_SEQUENCE}{EXIT_MOUSE_SEQUENCE}")
        );
        assert_eq!(
            ENTER_MOUSE_SEQUENCE,
            "\x1B[?1000h\x1B[?1002h\x1B[?1015h\x1B[?1006h"
        );
        assert_eq!(
            EXIT_MOUSE_SEQUENCE,
            "\x1B[?1006l\x1B[?1015l\x1B[?1002l\x1B[?1000l"
        );
    }

    #[test]
    fn test_mouse_terminal() {
        let con = MockConsole::new();
        {
            let mut term = MouseTerminal::from(con.clone());
            assert_eq!(con.output_str(), ENTER_MOUSE_SEQUENCE);
            write!(term, "hi").unwrap();
            term.flush().unwrap();
            assert!(!term.set_raw_mode(true).unwrap());
            assert!(term.is_raw_mode());
            // Deref to the wrapped console.
            assert!(term.state.borrow().raw);
            ops::DerefMut::deref_mut(&mut term).write_all(b"!").unwrap();
        }
        assert_eq!(
            con.output_str(),
            format!("{ENTER_MOUSE_SEQUENCE}hi!{EXIT_MOUSE_SEQUENCE}")
        );
        // One explicit flush and one on drop.
        assert_eq!(con.state.borrow().flushes, 2);
    }

    /// The events of input when it arrives in chunks (each its own read).
    fn chunked(esc_timeout: Option<Duration>, chunks: &[&[u8]]) -> (Vec<Event>, MockConsole) {
        let con = MockConsole::with_input(chunks.iter().map(|c| Input::Data(c.to_vec())));
        con.state.borrow_mut().esc_timeout = esc_timeout;
        let events = con.clone().events().map(Result::unwrap).collect();
        (events, con)
    }

    const ESC_TIMEOUT: Option<Duration> = Some(Duration::from_millis(30));

    fn esc() -> Event {
        Event::Key(Key::new(KeyCode::Esc))
    }

    fn ch(c: char) -> Event {
        Event::Key(Key::new(KeyCode::Char(c)))
    }

    #[test]
    fn test_split_after_esc_default() {
        // Without a timeout a lone Esc is reported at once, nothing else is
        // read for it.
        let (events, con) = chunked(None, &[b"\x1B", b"[A"]);
        assert_eq!(events, [esc(), ch('['), ch('A')]);
        let timeouts = con.state.borrow().timeouts.clone();
        assert_eq!(timeouts[..2], [None, None]);
        assert!(!timeouts.contains(&ESC_TIMEOUT));
    }

    #[test]
    fn test_split_after_esc_with_timeout() {
        let up = Event::Key(Key::new(KeyCode::Up));
        let drag = Event::Mouse(MouseEvent::Hold(12, 5));
        let (events, con) = chunked(ESC_TIMEOUT, &[b"\x1B", b"[A", b"x"]);
        assert_eq!(events, [up.clone(), ch('x')]);
        // The first byte waits as asked, the one after Esc for the timeout.
        assert_eq!(con.state.borrow().timeouts[..2], [None, ESC_TIMEOUT]);

        // Split at every place, the raw bytes are all there.
        let seq = b"\x1B[<32;12;5M";
        for at in 1..seq.len() {
            let (events, _) = chunked(ESC_TIMEOUT, &[&seq[..at], &seq[at..], b"y"]);
            assert_eq!(events, [drag.clone(), ch('y')], "split at {at}");
        }
        let mut con = MockConsole::with_input(seq.chunks(1).map(|b| Input::Data(b.to_vec())));
        con.state.borrow_mut().esc_timeout = ESC_TIMEOUT;
        let (event, raw) = con.get_event_and_raw(None).unwrap().unwrap();
        assert_eq!((event, raw.as_slice()), (drag.clone(), seq.as_slice()));
    }

    #[test]
    fn test_time_for_the_rest_of_a_sequence() {
        let seq = b"\x1B[<32;12;5M";
        let bytes: Vec<&[u8]> = seq.chunks(1).collect();
        // Timeouts of the reads after the first one, without the end of input.
        let timeouts = |esc_timeout, chunks: &[&[u8]]| {
            let (_, con) = chunked(esc_timeout, chunks);
            let all = con.state.borrow().timeouts.clone();
            all[1..all.len() - 1].to_vec()
        };
        // After ESC [ there is more time, before that as asked.
        let times = timeouts(ESC_TIMEOUT, &bytes);
        assert_eq!(times[0], ESC_TIMEOUT);
        assert_eq!(times.len(), seq.len() - 1);
        assert!(times[1..].iter().all(|t| *t == Some(CSI_TIMEOUT)));

        // Not without an escape timeout, and not for what may be a key with Alt
        // or a UTF-8 char.
        for (esc_timeout, chunks) in [
            (None, [&seq[..2], &seq[2..]]),
            (ESC_TIMEOUT, [b"\x1BO", b"A"]),
            (ESC_TIMEOUT, [b"\xC3", b"\xA4"]),
        ] {
            let times = timeouts(esc_timeout, &chunks);
            assert!(!times.is_empty(), "{chunks:?}");
            assert!(times.iter().all(|t| *t == Some(SEQUENCE_TIMEOUT)));
        }

        // Nothing follows: still Alt-[, and the next key is its own.
        let con = MockConsole::with_input([
            Input::Data(b"\x1B[".to_vec()),
            Input::WouldBlock,
            Input::Data(b"a".to_vec()),
        ]);
        con.state.borrow_mut().esc_timeout = ESC_TIMEOUT;
        let events: Vec<_> = con.events().map(Result::unwrap).collect();
        let alt = Event::Key(Key::new_mod(KeyCode::Char('['), KeyMod::Alt));
        assert_eq!(events, [alt, ch('a')]);
    }

    #[test]
    fn test_esc_key_with_timeout() {
        // Nothing follows: the Esc key, the next key is its own.
        let run = |input: Vec<Input>| {
            let con = MockConsole::with_input(input);
            con.state.borrow_mut().esc_timeout = ESC_TIMEOUT;
            con.events().map(Result::unwrap).collect::<Vec<_>>()
        };
        let data = |b: &[u8]| Input::Data(b.to_vec());
        assert_eq!(run(vec![data(b"\x1B")]), [esc()]);
        assert_eq!(
            run(vec![data(b"\x1B"), Input::WouldBlock, data(b"a")]),
            [esc(), ch('a')]
        );
        // A signal does not end the wait.
        assert_eq!(
            run(vec![data(b"\x1B"), Input::Interrupted, data(b"[A")]),
            [Event::Key(Key::new(KeyCode::Up))]
        );
        // Esc then an escape sequence, and several Escs.
        assert_eq!(
            run(vec![data(b"\x1B"), data(b"\x1B[A")]),
            [esc(), Event::Key(Key::new(KeyCode::Up))]
        );
        assert_eq!(
            run(vec![data(b"\x1B"), data(b"\x1B"), data(b"\x1B")]),
            [esc(), esc(), esc()]
        );
        // A key within the time is Alt + the key.
        assert_eq!(
            run(vec![data(b"\x1B"), data(b"a")]),
            [Event::Key(Key::new_mod(KeyCode::Char('a'), KeyMod::Alt))]
        );
    }
}
