//! Mouse and key events.

use std::io::Error;
use std::{io, str};

/// An event reported by the terminal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Event {
    /// A key press.
    Key(Key),
    /// A mouse button press, release or wheel use at specific coordinates.
    Mouse(MouseEvent),
    /// Start of pasted text (bracketed paste, see
    /// [`EnableBracketedPaste`](crate::input::EnableBracketedPaste)).  The
    /// pasted text follows as key events, then [`Event::PasteEnd`].
    PasteStart,
    /// End of pasted text (bracketed paste).
    PasteEnd,
    /// An event that cannot currently be evaluated.
    Unsupported(Vec<u8>),
}

/// A mouse related event.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum MouseEvent {
    /// A mouse button was pressed.
    ///
    /// The coordinates are one-based.
    Press(MouseButton, u16, u16),
    /// A mouse button was released.
    ///
    /// The coordinates are one-based.
    Release(u16, u16),
    /// A mouse button is held over the given coordinates.
    ///
    /// The coordinates are one-based.
    Hold(u16, u16),
}

/// A mouse button.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// The left mouse button.
    Left,
    /// The right mouse button.
    Right,
    /// The middle mouse button.
    Middle,
    /// Mouse wheel is going up.
    ///
    /// This event is typically only used with Mouse::Press.
    WheelUp,
    /// Mouse wheel is going down.
    ///
    /// This event is typically only used with Mouse::Press.
    WheelDown,
}

/// A key press, a [`KeyCode`] and optional [`KeyMod`].
///
/// Terminals can not report every combination, notably (unless the terminal
/// supports the [fixterms](http://www.leonerd.org.uk/hacks/fixterms/) `CSI u`
/// encoding):
/// - `KeyMod::AltCtrlShift` and `KeyCode::Char(<any>)`, e.g. `KeyCode::Char('h')`
///   will report `Key { code: Char('h'), mods: Some(KeyMod::AltCtrl) }` despite
///   the shift key being pressed.
/// - `KeyMod::AltCtrl` and `KeyCode::Char('0'..='9')` are not supported.
/// - `KeyMod::CtrlShift` and `KeyCode::Char('0'..='9')` are not supported.
/// - Modifier keys with Backspace/Tab are not supported, except
///   `KeyMod::Shift` with Tab which is reported as `KeyCode::BackTab`.
/// - Shift+Insert is not supported (usually intercepted by the terminal).
/// - Shifted letters are reported as the upper case char without
///   `KeyMod::Shift`.
/// - Ctrl + letter is reported as the lower case letter with `KeyMod::Ctrl`
///   (so Ctrl-H and Backspace on some terminals, Ctrl-I and Tab, Ctrl-M and
///   Enter can not be told apart).
/// - Enter is always reported as `KeyCode::Char('\n')`.
/// - Some terminals do not support modifier keys and certain non
///   alpha-numeric keys.
#[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
pub struct Key {
    /// The key that was pressed.
    pub code: KeyCode,
    /// Any modifiers (ctrl, alt, shift) that were held, excluding shift for
    /// capital letters.
    pub mods: Option<KeyMod>,
}

impl Key {
    /// Creates a new Key with no KeyMod
    ///
    /// Returns Key
    pub fn new(key: KeyCode) -> Self {
        Self {
            code: key,
            mods: None,
        }
    }

    /// Creates a new Key with provided KeyMod
    ///
    /// Returns Key
    pub fn new_mod(key: KeyCode, mods: KeyMod) -> Self {
        Self {
            code: key,
            mods: Some(mods),
        }
    }
}

/// A key.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyCode {
    /// Backspace.
    Backspace,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Backward Tab key.
    BackTab,
    /// Delete key.
    Delete,
    /// Insert key.
    Insert,
    /// Function keys.
    ///
    /// Only function keys 1 through 12 are supported.
    F(u8),
    /// Normal character.
    Char(char),
    /// Null byte.
    Null,
    /// Esc key.
    Esc,
}

/// Modifier key combinations that can be held with a [`KeyCode`].
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum KeyMod {
    /// Alt modifier key
    Alt,
    /// Ctrl modifier key
    /// Note that certain keys may not be modifiable with `ctrl`, due to limitations of terminals.
    Ctrl,
    /// Shift modifier key
    /// Note that capital letters do not note the `shift` modifier.
    Shift,
    /// Alt + Ctrl
    AltCtrl,
    /// Alt + Shift
    AltShift,
    /// Ctrl + Shift
    CtrlShift,
    /// Alt + Ctrl + Shift
    AltCtrlShift,
}

/// Parse an Event from `item` and possibly subsequent bytes through `iter`.
///
/// Input that can not be parsed is returned as [`Event::Unsupported`] holding
/// the bytes that were consumed, so this does not currently return an error.
/// If `iter` ends (or errors) right after an Esc byte the result is the Esc
/// key, if it ends (or errors) in the middle of a sequence the sequence is
/// unsupported.
pub fn parse_event<I>(item: u8, iter: &mut I) -> io::Result<Event>
where
    I: Iterator<Item = io::Result<u8>>,
{
    // Public API, a byte can not be pushed back so a sequence that was
    // interrupted is unsupported (including the interrupting byte).
    let mut seq = vec![item];
    let mut iter = iter.inspect(|k| {
        if let Ok(k) = k {
            seq.push(*k);
        }
    });
    Ok(match parse_event_pushback(item, &mut iter) {
        (_, Some(_)) => Event::Unsupported(seq),
        (event, None) => event,
    })
}

/// Like [`parse_event`] but if a byte read from `iter` ended an unsupported
/// sequence without belonging to it (an Esc that starts the next sequence for
/// instance) it is not included in the event but returned to be used for the
/// next event.
pub(crate) fn parse_event_pushback<I>(item: u8, iter: &mut I) -> (Event, Option<u8>)
where
    I: Iterator<Item = io::Result<u8>>,
{
    let mut control_seq = vec![item];
    let result = {
        let mut iter = iter.inspect(|k| {
            if let Ok(k) = k {
                control_seq.push(*k);
            }
        });
        parse_event_inner(item, &mut iter)
    };

    match result {
        Ok(event) => (event, None),
        Err(error) => {
            log::debug!("Failed to parse event {control_seq:?}: {error}");
            match error.into_inner().map(|e| e.downcast::<Pushback>()) {
                Some(Ok(pushback)) => {
                    // The pushed back byte was the last one read.
                    control_seq.pop();
                    let event = pushback.event.unwrap_or(Event::Unsupported(control_seq));
                    (event, Some(pushback.byte))
                }
                _ => (Event::Unsupported(control_seq), None),
            }
        }
    }
}

/// Parse error payload: the last byte read (`byte`) is not part of the
/// sequence and should be used for the next event.  The bytes before it are
/// `event` (or unsupported if None).
#[derive(Debug)]
struct Pushback {
    byte: u8,
    event: Option<Event>,
}

impl std::fmt::Display for Pushback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sequence interrupted by byte {:#04x}", self.byte)
    }
}

impl std::error::Error for Pushback {}

fn pushback_error(byte: u8) -> Error {
    Error::other(Pushback { byte, event: None })
}

/// A control byte `c` inside an escape sequence.  CAN and SUB cancel the
/// sequence (ECMA-48), any other control (an Esc in particular) ends it and
/// starts the next event: the bytes before it are `event` if they are a
/// complete key (ESC [ is Alt-[ for instance) otherwise unsupported.
fn control_in_sequence(c: u8, event: Option<Event>) -> Error {
    match c {
        0x18 | 0x1A => parse_error("Sequence cancelled"),
        _ => Error::other(Pushback { byte: c, event }),
    }
}

/// Maximum length of CSI parameters we will accept (protects against
/// accumulating garbage forever).
const MAX_CSI_PARAM_LEN: usize = 64;

fn parse_error(msg: &'static str) -> Error {
    Error::other(msg)
}

fn key(code: KeyCode) -> Event {
    Event::Key(Key::new(code))
}

fn key_mod(code: KeyCode, mods: KeyMod) -> Event {
    Event::Key(Key::new_mod(code, mods))
}

/// Make a key event with an xterm style modifier parameter (1 is no modifier).
fn key_with_mods(code: KeyCode, mods: u32) -> io::Result<Event> {
    // The kitty protocol also reports Caps Lock (64) and Num Lock (128), they do
    // not make it another key.  mods is 1 + the modifier bits.
    let mods = match mods.checked_sub(1) {
        Some(bits) => (bits & !(64 | 128)) + 1,
        None => mods,
    };
    if mods == 1 {
        Ok(key(code))
    } else {
        parse_key_mods(mods)
            .map(|mods| key_mod(code, mods))
            .ok_or_else(|| parse_error("Unsupported key modifier"))
    }
}

fn parse_event_inner<I>(item: u8, iter: &mut I) -> io::Result<Event>
where
    I: Iterator<Item = io::Result<u8>>,
{
    match item {
        // 8 bit CSI, proposed CSI extension mentioned at bottom of page:
        // http://www.leonerd.org.uk/hacks/fixterms/
        // Note this is never a valid first byte of a UTF-8 char.
        b'\x9B' => parse_csi(iter),
        b'\x1B' => parse_esc(iter),
        b'\n' | b'\r' => Ok(key(KeyCode::Char('\n'))),
        b'\t' => Ok(key(KeyCode::Char('\t'))),
        b'\x7F' => Ok(key(KeyCode::Backspace)),
        c @ b'\x01'..=b'\x1A' => Ok(key_mod(
            KeyCode::Char((c - 0x1 + b'a') as char),
            KeyMod::Ctrl,
        )),
        c @ b'\x1C'..=b'\x1F' => Ok(key_mod(
            KeyCode::Char((c - 0x1C + b'4') as char),
            KeyMod::Ctrl,
        )),
        b'\0' => Ok(key(KeyCode::Null)),
        c => Ok(key(KeyCode::Char(parse_utf8_char(c, iter)?))),
    }
}

/// Parse what follows an Esc byte.
fn parse_esc<I>(iter: &mut I) -> io::Result<Event>
where
    I: Iterator<Item = io::Result<u8>>,
{
    match iter.next() {
        // Nothing followed the Esc so it was the Esc key.
        None | Some(Err(_)) => Ok(key(KeyCode::Esc)),
        Some(Ok(b'O')) => parse_ss3(iter),
        Some(Ok(b'[')) => match iter.next() {
            // Nothing followed so this is Alt-[ not a CSI.
            None | Some(Err(_)) => Ok(key_mod(KeyCode::Char('['), KeyMod::Alt)),
            Some(Ok(c @ 0x00..=0x1F)) => Err(control_in_sequence(
                c,
                Some(key_mod(KeyCode::Char('['), KeyMod::Alt)),
            )),
            Some(Ok(first)) => parse_csi_from(first, iter),
        },
        // Consistent with the unmodified enter and tab keys.
        Some(Ok(b'\n' | b'\r')) => Ok(key_mod(KeyCode::Char('\n'), KeyMod::Alt)),
        Some(Ok(b'\t')) => Ok(key_mod(KeyCode::Char('\t'), KeyMod::Alt)),
        Some(Ok(c @ b'\x01'..=b'\x1A')) => Ok(key_mod(
            KeyCode::Char((c - 0x1 + b'a') as char),
            KeyMod::AltCtrl,
        )),
        Some(Ok(b'\x1B')) => Ok(key_mod(KeyCode::Esc, KeyMod::Alt)),
        Some(Ok(b'\x7F')) => Ok(key_mod(KeyCode::Backspace, KeyMod::Alt)),
        Some(Ok(c)) => Ok(key_mod(
            KeyCode::Char(parse_utf8_char(c, iter)?),
            KeyMod::Alt,
        )),
    }
}

/// Parse an SS3 sequence (after reading ESC O).
fn parse_ss3<I>(iter: &mut I) -> io::Result<Event>
where
    I: Iterator<Item = io::Result<u8>>,
{
    match iter.next() {
        // Nothing followed so this is Alt-O.
        None | Some(Err(_)) => Ok(key_mod(KeyCode::Char('O'), KeyMod::Alt)),
        Some(Ok(c @ 0x00..=0x1F)) => Err(control_in_sequence(
            c,
            Some(key_mod(KeyCode::Char('O'), KeyMod::Alt)),
        )),
        // Modifier digit (ESC O 5 P is Ctrl-F1, ESC O 2 P Shift-F1 ...).
        Some(Ok(m @ b'2'..=b'8')) => match iter.next() {
            Some(Ok(c)) => match parse_other_special_key_code(c) {
                Some(code) => key_with_mods(code, (m - b'0') as u32),
                // Not a key, most likely Alt-O and the digit typed fast,
                // keep this byte for the next event.
                None => Err(control_in_sequence(c, None)),
            },
            _ => Err(parse_error("Incomplete escape code after ESC O <mods>")),
        },
        // F1-F4 and the cursor keys in application mode.
        Some(Ok(c)) => parse_other_special_key_code(c)
            .map(key)
            .ok_or_else(|| parse_error("Unknown escape code after ESC O")),
    }
}

/// Reference for parse_special_key_code, parse_other_special_key_code, and parse_key_mods
/// <https://invisible-island.net/xterm/ctlseqs/ctlseqs.html>
fn parse_special_key_code(code: u32) -> Option<KeyCode> {
    let code = match code {
        1 | 7 => KeyCode::Home,
        2 => KeyCode::Insert,
        3 => KeyCode::Delete,
        4 | 8 => KeyCode::End,
        5 => KeyCode::PageUp,
        6 => KeyCode::PageDown,
        v @ 11..=15 => KeyCode::F(v as u8 - 10),
        v @ 17..=21 => KeyCode::F(v as u8 - 11),
        v @ 23..=24 => KeyCode::F(v as u8 - 12),
        _ => return None,
    };
    Some(code)
}

fn parse_other_special_key_code(code: u8) -> Option<KeyCode> {
    let code = match code {
        b'D' => KeyCode::Left,
        b'C' => KeyCode::Right,
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'H' => KeyCode::Home,
        b'F' => KeyCode::End,
        b'Z' => KeyCode::BackTab,
        b'P' => KeyCode::F(1),
        b'Q' => KeyCode::F(2),
        b'R' => KeyCode::F(3),
        b'S' => KeyCode::F(4),
        _ => return None,
    };
    Some(code)
}

fn parse_libtickit_key_codes(code: u32) -> Option<KeyCode> {
    match code {
        0 => Some(KeyCode::Null),
        // Be consistent with the unmodified tab and enter keys.
        9 => Some(KeyCode::Char('\t')),
        13 => Some(KeyCode::Char('\n')),
        27 => Some(KeyCode::Esc),
        127 => Some(KeyCode::Backspace),
        // The keypad with the kitty keyboard protocol, the same keys as without
        // it.
        57399..=57408 => char::from_digit(code - 57399, 10).map(KeyCode::Char),
        57409 => Some(KeyCode::Char('.')),
        57410 => Some(KeyCode::Char('/')),
        57411 => Some(KeyCode::Char('*')),
        57412 => Some(KeyCode::Char('-')),
        57413 => Some(KeyCode::Char('+')),
        57414 => Some(KeyCode::Char('\n')),
        57415 => Some(KeyCode::Char('=')),
        57416 => Some(KeyCode::Char(',')),
        57417 => Some(KeyCode::Left),
        57418 => Some(KeyCode::Right),
        57419 => Some(KeyCode::Up),
        57420 => Some(KeyCode::Down),
        57421 => Some(KeyCode::PageUp),
        57422 => Some(KeyCode::PageDown),
        57423 => Some(KeyCode::Home),
        57424 => Some(KeyCode::End),
        57425 => Some(KeyCode::Insert),
        57426 => Some(KeyCode::Delete),
        // Other control chars are not keys, the rest of the private use area is
        // used for other functional keys by the kitty protocol (not supported).
        1..=31 | 0x80..=0x9F | 0xE000..=0xF8FF => None,
        code => char::from_u32(code).map(KeyCode::Char),
    }
}

fn parse_key_mods(mods: u32) -> Option<KeyMod> {
    let mods = match mods {
        2 => KeyMod::Shift,
        3 => KeyMod::Alt,
        4 => KeyMod::AltShift,
        5 => KeyMod::Ctrl,
        6 => KeyMod::CtrlShift,
        7 => KeyMod::AltCtrl,
        8 => KeyMod::AltCtrlShift,
        _ => return None,
    };
    Some(mods)
}

/// Parses a CSI sequence, just after reading ESC [ (or the 8 bit CSI).
fn parse_csi<I>(iter: &mut I) -> io::Result<Event>
where
    I: Iterator<Item = io::Result<u8>>,
{
    match iter.next() {
        Some(Ok(first)) => parse_csi_from(first, iter),
        _ => Err(parse_error("Incomplete CSI sequence")),
    }
}

/// Parses a CSI sequence whose first byte (after ESC [) is `first`.
fn parse_csi_from<I>(first: u8, iter: &mut I) -> io::Result<Event>
where
    I: Iterator<Item = io::Result<u8>>,
{
    match first {
        // Linux console F1-F5.
        b'[' => match iter.next() {
            Some(Ok(val @ b'A'..=b'E')) => Ok(key(KeyCode::F(1 + val - b'A'))),
            Some(Ok(c @ 0x00..=0x1F)) => Err(control_in_sequence(c, None)),
            _ => Err(parse_error("Failed to parse csi code [")),
        },
        b'D' => Ok(key(KeyCode::Left)),
        b'C' => Ok(key(KeyCode::Right)),
        b'A' => Ok(key(KeyCode::Up)),
        b'B' => Ok(key(KeyCode::Down)),
        b'H' => Ok(key(KeyCode::Home)),
        b'F' => Ok(key(KeyCode::End)),
        b'Z' => Ok(key(KeyCode::BackTab)),
        b'M' => parse_x10_mouse(iter),
        b'<' => {
            // xterm (SGR) mouse encoding:
            // ESC [ < Cb ; Cx ; Cy (;) (M or m)
            let (params, fin) = read_csi_params(Vec::new(), iter, false)?;
            match (parse_csi_params(&params)?.as_slice(), fin) {
                ([cb, cx, cy, ..], b'M' | b'm') => {
                    let (cx, cy) = mouse_coords(*cx, *cy)?;
                    Ok(Event::Mouse(mouse_event(*cb, cx, cy, fin == b'm')?))
                }
                _ => Err(parse_error(
                    "Failed to parse xterm mouse encoding. Expected: ESC [ < Cb ; Cx ; Cy (;) (M or m)",
                )),
            }
        }
        c @ (b'0'..=b'9' | b';') => {
            // Numbered escape code.
            let (params, fin) = read_csi_params(vec![c], iter, true)?;
            parse_numbered_csi(&parse_csi_params(&params)?, fin)
        }
        // Some other parameter byte (private sequence, a reply to a query
        // for instance), consume it so it does not turn into key presses.
        c @ 0x30..=0x3F => {
            read_csi_params(vec![c], iter, false)?;
            Err(parse_error("Unsupported private CSI sequence"))
        }
        _ => Err(parse_error(
            "Failed to parse input as csi code, unexpected value",
        )),
    }
}

/// Read the parameter (and intermediate) bytes of a CSI sequence up to and
/// including the final byte.  Returns the parameter bytes and the final byte.
///
/// If `rxvt_dollar` then treat a '$' after a single parameter as a final byte
/// (rxvt sends shifted special keys as ESC [ x $).  Otherwise '$' is an
/// intermediate byte (ESC [ 4 ; 2 $ y for instance).
fn read_csi_params<I>(
    mut params: Vec<u8>,
    iter: &mut I,
    rxvt_dollar: bool,
) -> io::Result<(Vec<u8>, u8)>
where
    I: Iterator<Item = io::Result<u8>>,
{
    loop {
        match iter.next() {
            // The final byte of a CSI sequence is in the range 64-126.
            Some(Ok(c @ 64..=126)) => return Ok((params, c)),
            Some(Ok(b'$')) if rxvt_dollar && !params.contains(&b';') => {
                return Ok((params, b'$'));
            }
            // An Esc (or other control) ends the sequence, it is most
            // likely the start of the next key/sequence.
            Some(Ok(c @ 0x00..=0x1F)) => return Err(control_in_sequence(c, None)),
            Some(Ok(c)) if params.len() < MAX_CSI_PARAM_LEN => params.push(c),
            Some(Ok(_)) => return Err(parse_error("CSI sequence too long")),
            None | Some(Err(_)) => return Err(parse_error("Incomplete CSI sequence")),
        }
    }
}

/// Split CSI parameters on ';' into numbers.  Empty parameters get the
/// default value of 1 (except a trailing one, some mouse encodings end with
/// a ';').
fn parse_csi_params(params: &[u8]) -> io::Result<Vec<u32>> {
    let params =
        str::from_utf8(params).map_err(|_| parse_error("Invalid CSI parameters (not UTF-8)"))?;
    let params = params.strip_suffix(';').unwrap_or(params);
    if params.is_empty() {
        return Ok(Vec::new());
    }
    params
        .split(';')
        .map(|p| {
            if p.is_empty() {
                Ok(1)
            } else {
                p.parse::<u32>()
                    .map_err(|_| parse_error("Invalid CSI parameter (not a number)"))
            }
        })
        .collect()
}

/// Parse a CSI sequence that started with a number (or ;).
fn parse_numbered_csi(nums: &[u32], fin: u8) -> io::Result<Event> {
    let special = |code: u32| {
        parse_special_key_code(code).ok_or_else(|| parse_error("Unrecognized special key code."))
    };
    match (fin, nums) {
        // rxvt mod + special keys: ESC [ x ^ (ctrl), ESC [ x $ (shift) and
        // ESC [ x @ (ctrl + shift).
        (b'^', [code]) => Ok(key_mod(special(*code)?, KeyMod::Ctrl)),
        (b'$', [code]) => Ok(key_mod(special(*code)?, KeyMod::Shift)),
        (b'@', [code]) => Ok(key_mod(special(*code)?, KeyMod::CtrlShift)),
        // Bracketed paste start and end: ESC [ 200 ~ and ESC [ 201 ~
        (b'~', [200]) => Ok(Event::PasteStart),
        (b'~', [201]) => Ok(Event::PasteEnd),
        // Special key code with optional modifiers: ESC [ x (; mods) ~
        (b'~', [code]) => Ok(key(special(*code)?)),
        (b'~', [code, mods]) => key_with_mods(special(*code)?, *mods),
        // libtickit/fixterms specification:
        // http://www.leonerd.org.uk/hacks/fixterms/
        // ESC [ codepoint (; mods) u
        (b'u', [code] | [code, _]) => {
            let key_code = parse_libtickit_key_codes(*code)
                .ok_or_else(|| parse_error("Invalid libtickit codepoint"))?;
            key_with_mods(key_code, nums.get(1).copied().unwrap_or(1))
        }
        // rxvt mouse encoding: ESC [ Cb ; Cx ; Cy (;) M
        (b'M', [cb, cx, cy, ..]) => {
            let cb = cb
                .checked_sub(32)
                .ok_or_else(|| parse_error("Invalid rxvt mouse button"))?;
            let (cx, cy) = mouse_coords(*cx, *cy)?;
            Ok(Event::Mouse(mouse_event(cb, cx, cy, false)?))
        }
        // Modified cursor keys, home/end, F1-F4: ESC [ 1 ; mods x
        // ESC [ row ; 1 R is a cursor position report not F3.
        (b'R', [_, 1]) => Err(parse_error("Cursor position report")),
        (fin, [1, mods]) => match parse_other_special_key_code(fin) {
            Some(key_code) => key_with_mods(key_code, *mods),
            None => Err(parse_error("Failed to parse csi code")),
        },
        _ => Err(parse_error("Failed to parse numbered escape code")),
    }
}

fn mouse_coords(cx: u32, cy: u32) -> io::Result<(u16, u16)> {
    match (u16::try_from(cx), u16::try_from(cy)) {
        (Ok(cx), Ok(cy)) => Ok((cx, cy)),
        _ => Err(parse_error("Mouse coordinates out of range")),
    }
}

/// Decode an xterm mouse button code (without the 32 offset of the X10 and
/// rxvt encodings).
fn mouse_event(cb: u32, cx: u16, cy: u16, release: bool) -> io::Result<MouseEvent> {
    // Ignore the modifier bits (shift = 4, meta = 8, ctrl = 16).
    let cb = cb & !0b1_1100;
    if cb & 32 != 0 {
        // Motion bit, mouse moved with a button down.
        return Ok(MouseEvent::Hold(cx, cy));
    }
    if release {
        return Ok(MouseEvent::Release(cx, cy));
    }
    Ok(match cb {
        0 => MouseEvent::Press(MouseButton::Left, cx, cy),
        1 => MouseEvent::Press(MouseButton::Middle, cx, cy),
        2 => MouseEvent::Press(MouseButton::Right, cx, cy),
        3 => MouseEvent::Release(cx, cy),
        64 => MouseEvent::Press(MouseButton::WheelUp, cx, cy),
        65 => MouseEvent::Press(MouseButton::WheelDown, cx, cy),
        _ => return Err(parse_error("Unsupported mouse button")),
    })
}

/// X10 emulation mouse encoding: ESC [ M CB Cx Cy (6 characters only).
fn parse_x10_mouse<I>(iter: &mut I) -> io::Result<Event>
where
    I: Iterator<Item = io::Result<u8>>,
{
    let mut next = || match iter.next() {
        Some(Ok(b)) => Ok(b),
        _ => Err(parse_error(
            "Failed to parse X10 emulation mouse encoding. Expected: ESC [ M CB Cx Cy (6 characters only).",
        )),
    };
    let (cb, cx, cy) = (next()?, next()?, next()?);
    let cb = cb
        .checked_sub(32)
        .ok_or_else(|| parse_error("Invalid X10 mouse button"))?;
    let cx = cx.saturating_sub(32) as u16;
    let cy = cy.saturating_sub(32) as u16;
    Ok(Event::Mouse(mouse_event(cb as u32, cx, cy, false)?))
}

/// Parse `c` as either a single byte ASCII char or a variable size UTF-8 char.
fn parse_utf8_char<I>(c: u8, iter: &mut I) -> io::Result<char>
where
    I: Iterator<Item = io::Result<u8>>,
{
    let len = match c {
        0x00..=0x7F => return Ok(c as char),
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        // Continuation or invalid byte, do not consume any more input.
        _ => return Err(parse_error("Input character is not valid UTF-8")),
    };
    let mut bytes = [c, 0, 0, 0];
    for byte in bytes.iter_mut().take(len).skip(1) {
        match iter.next() {
            Some(Ok(next @ 0x80..=0xBF)) => *byte = next,
            // Not a continuation byte, it starts the next char/key.
            Some(Ok(next)) => return Err(pushback_error(next)),
            _ => return Err(parse_error("Input character is not valid UTF-8")),
        }
    }
    str::from_utf8(&bytes[..len])
        .ok()
        .and_then(|st| st.chars().next())
        .ok_or_else(|| parse_error("Input character is not valid UTF-8"))
}

#[cfg(test)]
mod test {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn test_parse_utf8() {
        let st = "abcéŷ¤£€ù%323";
        let bytes = &mut st.bytes().map(Ok);
        let chars = st.chars();
        for c in chars {
            let b = bytes.next().unwrap().unwrap();
            assert!(c == parse_utf8_char(b, bytes).unwrap());
        }
    }

    fn test_parse_event_dynamic(item: u8, map: &mut HashMap<String, Event>) {
        for (key, val) in map.iter() {
            let mut iter = key.bytes().map(Ok);
            assert_eq!(*val, parse_event(item, &mut iter).unwrap())
        }
    }

    fn test_parse_event(item: u8, map: &mut HashMap<&str, Event>) {
        for (key, val) in map.iter() {
            let mut iter = key.bytes().map(Ok);
            assert_eq!(*val, parse_event(item, &mut iter).unwrap())
        }
    }

    #[test]
    fn test_parse_valid_csi_special_codes() {
        let mut map = HashMap::<_, _>::from_iter([
            ("[1~", Event::Key(Key::new(KeyCode::Home))),
            ("[7~", Event::Key(Key::new(KeyCode::Home))),
            ("[7^", Event::Key(Key::new_mod(KeyCode::Home, KeyMod::Ctrl))),
            ("[2~", Event::Key(Key::new(KeyCode::Insert))),
            ("[4~", Event::Key(Key::new(KeyCode::End))),
            ("[8~", Event::Key(Key::new(KeyCode::End))),
            ("[5~", Event::Key(Key::new(KeyCode::PageUp))),
            ("[6~", Event::Key(Key::new(KeyCode::PageDown))),
            ("[H", Event::Key(Key::new(KeyCode::Home))),
            ("[F", Event::Key(Key::new(KeyCode::End))),
            ("[D", Event::Key(Key::new(KeyCode::Left))),
            ("[Z", Event::Key(Key::new(KeyCode::BackTab))),
            (
                "[1;2F",
                Event::Key(Key::new_mod(KeyCode::End, KeyMod::Shift)),
            ),
            ("[1;3F", Event::Key(Key::new_mod(KeyCode::End, KeyMod::Alt))),
            (
                "[1;4F",
                Event::Key(Key::new_mod(KeyCode::End, KeyMod::AltShift)),
            ),
            (
                "[1;5F",
                Event::Key(Key::new_mod(KeyCode::End, KeyMod::Ctrl)),
            ),
            (
                "[1;6F",
                Event::Key(Key::new_mod(KeyCode::End, KeyMod::CtrlShift)),
            ),
            (
                "[1;7F",
                Event::Key(Key::new_mod(KeyCode::End, KeyMod::AltCtrl)),
            ),
            (
                "[1;8F",
                Event::Key(Key::new_mod(KeyCode::End, KeyMod::AltCtrlShift)),
            ),
            (
                "[1;2C",
                Event::Key(Key::new_mod(KeyCode::Right, KeyMod::Shift)),
            ),
            (
                "[1;3C",
                Event::Key(Key::new_mod(KeyCode::Right, KeyMod::Alt)),
            ),
            (
                "[1;4C",
                Event::Key(Key::new_mod(KeyCode::Right, KeyMod::AltShift)),
            ),
            (
                "[1;5C",
                Event::Key(Key::new_mod(KeyCode::Right, KeyMod::Ctrl)),
            ),
            (
                "[1;6C",
                Event::Key(Key::new_mod(KeyCode::Right, KeyMod::CtrlShift)),
            ),
            (
                "[1;7C",
                Event::Key(Key::new_mod(KeyCode::Right, KeyMod::AltCtrl)),
            ),
            (
                "[1;8C",
                Event::Key(Key::new_mod(KeyCode::Right, KeyMod::AltCtrlShift)),
            ),
            ("[C", Event::Key(Key::new(KeyCode::Right))),
            ("[A", Event::Key(Key::new(KeyCode::Up))),
            ("[B", Event::Key(Key::new(KeyCode::Down))),
            (
                "[11^",
                Event::Key(Key::new_mod(KeyCode::F(1), KeyMod::Ctrl)),
            ),
            ("[11~", Event::Key(Key::new(KeyCode::F(1)))),
            ("[12~", Event::Key(Key::new(KeyCode::F(2)))),
            ("[13~", Event::Key(Key::new(KeyCode::F(3)))),
            ("[14~", Event::Key(Key::new(KeyCode::F(4)))),
            ("[15~", Event::Key(Key::new(KeyCode::F(5)))),
            ("[17~", Event::Key(Key::new(KeyCode::F(6)))),
            ("[18~", Event::Key(Key::new(KeyCode::F(7)))),
            ("[19~", Event::Key(Key::new(KeyCode::F(8)))),
            ("[20~", Event::Key(Key::new(KeyCode::F(9)))),
            ("[21~", Event::Key(Key::new(KeyCode::F(10)))),
            ("[23~", Event::Key(Key::new(KeyCode::F(11)))),
            ("[24~", Event::Key(Key::new(KeyCode::F(12)))),
            (
                "[3;2~",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::Shift)),
            ),
            (
                "[3;3~",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::Alt)),
            ),
            (
                "[3;4~",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::AltShift)),
            ),
            (
                "[3;5~",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::Ctrl)),
            ),
            (
                "[3;6~",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::CtrlShift)),
            ),
            (
                "[3;7~",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::AltCtrl)),
            ),
            (
                "[3;8~",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::AltCtrlShift)),
            ),
            (
                "[5;2~",
                Event::Key(Key::new_mod(KeyCode::PageUp, KeyMod::Shift)),
            ),
            (
                "[6;2~",
                Event::Key(Key::new_mod(KeyCode::PageDown, KeyMod::Shift)),
            ),
            (
                "[15;2~",
                Event::Key(Key::new_mod(KeyCode::F(5), KeyMod::Shift)),
            ),
            (
                "[17;2~",
                Event::Key(Key::new_mod(KeyCode::F(6), KeyMod::Shift)),
            ),
            (
                "[18;2~",
                Event::Key(Key::new_mod(KeyCode::F(7), KeyMod::Shift)),
            ),
            (
                "[19;2~",
                Event::Key(Key::new_mod(KeyCode::F(8), KeyMod::Shift)),
            ),
            (
                "[20;2~",
                Event::Key(Key::new_mod(KeyCode::F(9), KeyMod::Shift)),
            ),
            (
                "[21;2~",
                Event::Key(Key::new_mod(KeyCode::F(10), KeyMod::Shift)),
            ),
            (
                "[23;2~",
                Event::Key(Key::new_mod(KeyCode::F(11), KeyMod::Shift)),
            ),
            (
                "[24;2~",
                Event::Key(Key::new_mod(KeyCode::F(12), KeyMod::Shift)),
            ),
            // Modifier 1 means no modifiers.
            ("[3;1~", Event::Key(Key::new(KeyCode::Delete))),
            ("[1;1A", Event::Key(Key::new(KeyCode::Up))),
            // Linux console F1-F5.
            ("[[A", Event::Key(Key::new(KeyCode::F(1)))),
            ("[[E", Event::Key(Key::new(KeyCode::F(5)))),
            // rxvt shift and ctrl-shift special keys.
            (
                "[3$",
                Event::Key(Key::new_mod(KeyCode::Delete, KeyMod::Shift)),
            ),
            (
                "[2@",
                Event::Key(Key::new_mod(KeyCode::Insert, KeyMod::CtrlShift)),
            ),
            (
                "[1;5P",
                Event::Key(Key::new_mod(KeyCode::F(1), KeyMod::Ctrl)),
            ),
        ]);

        let item = b'\x1B';
        test_parse_event(item, &mut map);
    }

    #[test]
    fn test_parse_x10_emulation_mouse_encoding() {
        // Cb, Cx and Cy are all offset by 32.
        let mut map = HashMap::<_, _>::from_iter([
            (
                "[M\x60\x21\x21",
                Event::Mouse(MouseEvent::Press(MouseButton::WheelUp, 1, 1)),
            ),
            (
                "[M\x20\x30\x32",
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 16, 18)),
            ),
            (
                "[M\x61\x21\x21",
                Event::Mouse(MouseEvent::Press(MouseButton::WheelDown, 1, 1)),
            ),
            (
                "[M\x21\x29\x30",
                Event::Mouse(MouseEvent::Press(MouseButton::Middle, 9, 16)),
            ),
            (
                "[M\x22\x20\x30",
                Event::Mouse(MouseEvent::Press(MouseButton::Right, 0, 16)),
            ),
            ("[M\x23\x30\x7F", Event::Mouse(MouseEvent::Release(16, 95))),
            // Motion with left button down (drag).
            ("[M\x40\x30\x32", Event::Mouse(MouseEvent::Hold(16, 18))),
            // Ctrl + left click (modifier bits are ignored).
            (
                "[M\x30\x21\x22",
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 1, 2)),
            ),
        ]);

        let item = b'\x1B';
        test_parse_event(item, &mut map);
    }

    #[test]
    fn test_parse_x10_mouse_invalid() {
        // Button bytes below 32 (or high bytes) used to overflow/panic.
        for seq in [&b"[M\x00\x00\x00"[..], b"[M\x80\x21\x21", b"[M\xFF\xFF\xFF"] {
            let mut iter = seq.iter().map(|b| Ok(*b));
            let mut expected = vec![b'\x1B'];
            expected.extend_from_slice(seq);
            match parse_event(b'\x1B', &mut iter).unwrap() {
                Event::Unsupported(raw) => assert_eq!(raw, expected),
                Event::Mouse(_) => {} // \x80 is a valid (if odd) button code.
                ev => panic!("unexpected event {ev:?}"),
            }
        }
    }

    #[test]
    fn test_parse_rxvt_mouse_encoding() {
        let mut map = HashMap::<_, _>::from_iter([
            (
                "[32;65;8;M",
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 65, 8)),
            ),
            (
                "[33;5;2;M",
                Event::Mouse(MouseEvent::Press(MouseButton::Middle, 5, 2)),
            ),
            (
                "[34;65;8;M",
                Event::Mouse(MouseEvent::Press(MouseButton::Right, 65, 8)),
            ),
            ("[35;65;8;M", Event::Mouse(MouseEvent::Release(65, 8))),
            ("[64;113;234;M", Event::Mouse(MouseEvent::Hold(113, 234))),
            (
                "[96;65;8;M",
                Event::Mouse(MouseEvent::Press(MouseButton::WheelUp, 65, 8)),
            ),
            (
                "[97;65;8;M",
                Event::Mouse(MouseEvent::Press(MouseButton::WheelDown, 65, 8)),
            ),
        ]);

        let item = b'\x1B';
        test_parse_event(item, &mut map);
    }

    #[test]
    fn test_parse_valid_csi_xterm_mouse() {
        let mut map = HashMap::<_, _>::from_iter([
            (
                "[<0;65;8;M",
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 65, 8)),
            ),
            (
                "[<1;5;2;M",
                Event::Mouse(MouseEvent::Press(MouseButton::Middle, 5, 2)),
            ),
            (
                "[<2;65;8;M",
                Event::Mouse(MouseEvent::Press(MouseButton::Right, 65, 8)),
            ),
            (
                "[<64;65;8;M",
                Event::Mouse(MouseEvent::Press(MouseButton::WheelUp, 65, 8)),
            ),
            (
                "[<65;82;1;M",
                Event::Mouse(MouseEvent::Press(MouseButton::WheelDown, 82, 1)),
            ),
            ("[<3;65;8;m", Event::Mouse(MouseEvent::Release(65, 8))),
            ("[<32;113;234;m", Event::Mouse(MouseEvent::Hold(113, 234))),
            // Without the trailing ; (what xterm actually sends).
            (
                "[<0;65;8M",
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 65, 8)),
            ),
            ("[<0;65;8m", Event::Mouse(MouseEvent::Release(65, 8))),
            // Drag with right button.
            ("[<34;10;12M", Event::Mouse(MouseEvent::Hold(10, 12))),
            // Shift (4) and ctrl (16) + left click.
            (
                "[<20;3;4M",
                Event::Mouse(MouseEvent::Press(MouseButton::Left, 3, 4)),
            ),
        ]);

        let item = b'\x1B';
        test_parse_event(item, &mut map);
    }

    #[test]
    fn test_parse_ctrl_key_alphanumeric() {
        // a
        let mut map = HashMap::<_, _>::from_iter([(
            "",
            Event::Key(Key::new_mod(KeyCode::Char('a'), KeyMod::Ctrl)),
        )]);

        let item = b'\x01';
        test_parse_event(item, &mut map);

        // z
        let mut map = HashMap::<_, _>::from_iter([(
            "",
            Event::Key(Key::new_mod(KeyCode::Char('z'), KeyMod::Ctrl)),
        )]);

        let item = b'\x1A';
        test_parse_event(item, &mut map);

        // 4
        let mut map = HashMap::<_, _>::from_iter([(
            "",
            Event::Key(Key::new_mod(KeyCode::Char('4'), KeyMod::Ctrl)),
        )]);

        let item = b'\x1C';
        test_parse_event(item, &mut map);

        // 7
        let mut map = HashMap::<_, _>::from_iter([(
            "",
            Event::Key(Key::new_mod(KeyCode::Char('7'), KeyMod::Ctrl)),
        )]);

        let item = b'\x1F';
        test_parse_event(item, &mut map);

        // newline
        let mut map = HashMap::<_, _>::from_iter([("", Event::Key(Key::new(KeyCode::Char('\n'))))]);

        let item = b'\n';
        test_parse_event(item, &mut map);

        // carriage return
        let mut map = HashMap::<_, _>::from_iter([("", Event::Key(Key::new(KeyCode::Char('\n'))))]);

        let item = b'\r';
        test_parse_event(item, &mut map);

        // tab
        let mut map = HashMap::<_, _>::from_iter([("", Event::Key(Key::new(KeyCode::Char('\t'))))]);

        let item = b'\t';
        test_parse_event(item, &mut map);

        // backspace
        let mut map = HashMap::<_, _>::from_iter([("", Event::Key(Key::new(KeyCode::Backspace)))]);

        let item = b'\x7F';
        test_parse_event(item, &mut map);

        // null
        let mut map = HashMap::<_, _>::from_iter([("", Event::Key(Key::new(KeyCode::Null)))]);

        let item = b'\0';
        test_parse_event(item, &mut map);
    }

    #[test]
    fn test_parse_non_csi_escape_codes() {
        let mut map = HashMap::<_, _>::from_iter([
            ("OP", Event::Key(Key::new(KeyCode::F(1)))),
            ("OS", Event::Key(Key::new(KeyCode::F(4)))),
            // Cursor keys in application mode.
            ("OA", Event::Key(Key::new(KeyCode::Up))),
            ("OB", Event::Key(Key::new(KeyCode::Down))),
            ("OC", Event::Key(Key::new(KeyCode::Right))),
            ("OD", Event::Key(Key::new(KeyCode::Left))),
            ("OH", Event::Key(Key::new(KeyCode::Home))),
            ("OF", Event::Key(Key::new(KeyCode::End))),
            // Nothing after ESC O is Alt-O.
            (
                "O",
                Event::Key(Key::new_mod(KeyCode::Char('O'), KeyMod::Alt)),
            ),
            // Nothing after ESC [ is Alt-[.
            (
                "[",
                Event::Key(Key::new_mod(KeyCode::Char('['), KeyMod::Alt)),
            ),
            // Nothing after ESC is Esc.
            ("", Event::Key(Key::new(KeyCode::Esc))),
            (
                "\u{1b}",
                Event::Key(Key::new_mod(KeyCode::Esc, KeyMod::Alt)),
            ),
            (
                "\u{7f}",
                Event::Key(Key::new_mod(KeyCode::Backspace, KeyMod::Alt)),
            ),
            // Alt + enter and tab.
            (
                "\r",
                Event::Key(Key::new_mod(KeyCode::Char('\n'), KeyMod::Alt)),
            ),
            (
                "\n",
                Event::Key(Key::new_mod(KeyCode::Char('\n'), KeyMod::Alt)),
            ),
            (
                "\t",
                Event::Key(Key::new_mod(KeyCode::Char('\t'), KeyMod::Alt)),
            ),
            // Alt + non-ASCII char.
            (
                "é",
                Event::Key(Key::new_mod(KeyCode::Char('é'), KeyMod::Alt)),
            ),
            (
                "€",
                Event::Key(Key::new_mod(KeyCode::Char('€'), KeyMod::Alt)),
            ),
            (
                "O5P^",
                Event::Key(Key::new_mod(KeyCode::F(1), KeyMod::Ctrl)),
            ),
            (
                "O5Q^",
                Event::Key(Key::new_mod(KeyCode::F(2), KeyMod::Ctrl)),
            ),
            (
                "O5R^",
                Event::Key(Key::new_mod(KeyCode::F(3), KeyMod::Ctrl)),
            ),
            (
                "O5S^",
                Event::Key(Key::new_mod(KeyCode::F(4), KeyMod::Ctrl)),
            ),
            (
                "\u{1}",
                Event::Key(Key::new_mod(KeyCode::Char('a'), KeyMod::AltCtrl)),
            ),
            (
                "\u{1a}",
                Event::Key(Key::new_mod(KeyCode::Char('z'), KeyMod::AltCtrl)),
            ),
            (
                "\u{61}",
                Event::Key(Key::new_mod(KeyCode::Char('a'), KeyMod::Alt)),
            ),
            (
                "\u{7a}",
                Event::Key(Key::new_mod(KeyCode::Char('z'), KeyMod::Alt)),
            ),
        ]);
        let item = b'\x1B';
        test_parse_event(item, &mut map);
    }

    #[test]
    fn test_parse_invalid() {
        let item = b'\x1B';
        let mut iter = "[x".bytes().map(Ok);
        assert_eq!(
            parse_event(item, &mut iter).unwrap(),
            Event::Unsupported(vec![b'\x1B', b'[', b'x']),
        )
    }

    fn assert_unsupported(seq: &[u8]) {
        let mut iter = seq.iter().map(|b| Ok(*b));
        let mut expected = vec![b'\x1B'];
        expected.extend_from_slice(seq);
        assert_eq!(
            parse_event(b'\x1B', &mut iter).unwrap(),
            Event::Unsupported(expected),
            "sequence {seq:?}"
        );
    }

    #[test]
    fn test_parse_truncated_sequences() {
        // These used to loop forever (and allocate until out of memory).
        assert_unsupported(b"[<0;2");
        assert_unsupported(b"[<");
        assert_unsupported(b"[12;5");
        assert_unsupported(b"[1");
        assert_unsupported(b"[M\x20");
    }

    #[test]
    fn test_parse_bracketed_paste() {
        let parse = |b: &[u8]| {
            let mut iter = b[1..].iter().map(|b| Ok(*b));
            parse_event(b[0], &mut iter).unwrap()
        };
        assert_eq!(parse(b"\x1B[200~"), Event::PasteStart);
        assert_eq!(parse(b"\x1B[201~"), Event::PasteEnd);
        // 8 bit CSI.
        assert_eq!(parse(b"\x9B200~"), Event::PasteStart);
    }

    #[test]
    fn test_parse_unsupported_has_raw_bytes() {
        // Unsupported events carry the raw bytes (not parsed numbers).
        assert_unsupported(b"[202~");
        assert_unsupported(b"[200;2~");
        assert_unsupported(b"[99~");
        assert_unsupported(b"[3;9~");
        assert_unsupported(b"[1;2;3~");
        // Private sequences are consumed whole (not turned into key presses).
        assert_unsupported(b"[?1;2c");
        assert_unsupported(b"[>0;276;0c");
        // DECRPM reply ($ is an intermediate byte here, not rxvt shift).
        assert_unsupported(b"[4;2$y");
        // Overly long sequence.
        let mut long = b"[".to_vec();
        long.extend(std::iter::repeat_n(b'1', 100));
        let mut iter = long.iter().map(|b| Ok(*b));
        assert!(matches!(
            parse_event(b'\x1B', &mut iter).unwrap(),
            Event::Unsupported(_)
        ));
    }

    #[test]
    fn test_parse_invalid_sequences() {
        // Unknown SS3 sequences.
        assert_unsupported(b"O5X");
        assert_unsupported(b"OX");
        // Linux console F-key out of range.
        assert_unsupported(b"[[X");
        // SGR mouse with too few parameters or bad final byte.
        assert_unsupported(b"[<1;2M");
        assert_unsupported(b"[<0;1;2X");
        // Mouse coordinates that do not fit in a u16.
        assert_unsupported(b"[<0;70000;1M");
        assert_unsupported(b"[32;1;70000M");
        // rxvt mouse button below 32.
        assert_unsupported(b"[10;5;5M");
        // Unsupported mouse button (horizontal wheel).
        assert_unsupported(b"[<66;1;1M");
        // Invalid unicode codepoint.
        assert_unsupported(b"[1114112u");
        assert_unsupported(b"[55296;5u");
        // Unknown final byte with modifiers.
        assert_unsupported(b"[1;5X");
        // Non-numeric parameter.
        assert_unsupported(b"[1:2~");
        // Not a CSI at all.
        assert_unsupported(b"[\x7F");

        // 8 bit CSI with nothing after it.
        let mut iter = std::iter::empty();
        assert_eq!(
            parse_event(0x9B, &mut iter).unwrap(),
            Event::Unsupported(vec![0x9B])
        );
        // Invalid 4 byte UTF-8, stops at the first non-continuation byte
        // (the public API includes it in the unsupported bytes).
        let mut iter = [0x28_u8, 0x8C, 0x28].into_iter().map(Ok);
        assert_eq!(
            parse_event(0xF0, &mut iter).unwrap(),
            Event::Unsupported(vec![0xF0, 0x28])
        );
        assert_eq!(iter.next().unwrap().unwrap(), 0x8C);
        // Bad continuation byte (overlong encoding).
        let mut iter = [0x80_u8, 0x80, 0x80].into_iter().map(Ok);
        assert_eq!(
            parse_event(0xF0, &mut iter).unwrap(),
            Event::Unsupported(vec![0xF0, 0x80, 0x80, 0x80])
        );
        // SS3 Z (seen on some terminals for shift-tab).
        let mut iter = b"OZ".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event(b'\x1B', &mut iter).unwrap(),
            Event::Key(Key::new(KeyCode::BackTab))
        );
    }

    #[test]
    fn test_parse_review_fixes() {
        let mut map = HashMap::<_, _>::from_iter([
            // SS3 with a modifier digit.
            (
                "O2P",
                Event::Key(Key::new_mod(KeyCode::F(1), KeyMod::Shift)),
            ),
            ("O3Q", Event::Key(Key::new_mod(KeyCode::F(2), KeyMod::Alt))),
            ("O5A", Event::Key(Key::new_mod(KeyCode::Up, KeyMod::Ctrl))),
            ("O5S", Event::Key(Key::new_mod(KeyCode::F(4), KeyMod::Ctrl))),
            // CSI u special codepoints.
            ("[0u", Event::Key(Key::new(KeyCode::Null))),
            (
                "[9;5u",
                Event::Key(Key::new_mod(KeyCode::Char('\t'), KeyMod::Ctrl)),
            ),
            // Empty parameters default to 1.
            ("[;5A", Event::Key(Key::new_mod(KeyCode::Up, KeyMod::Ctrl))),
            (
                "[;5~",
                Event::Key(Key::new_mod(KeyCode::Home, KeyMod::Ctrl)),
            ),
            // Ctrl-F3 and a cursor report at row 1, column 5 are the same
            // sequence, the key wins.
            (
                "[1;5R",
                Event::Key(Key::new_mod(KeyCode::F(3), KeyMod::Ctrl)),
            ),
        ]);
        test_parse_event(b'\x1B', &mut map);

        // Cursor position reports in column 1 used to be F3.
        assert_unsupported(b"[24;1R");
        assert_unsupported(b"[1;1R");
        // Modified keys always have 1 as the first parameter.
        assert_unsupported(b"[5;5A");
        assert_unsupported(b"[1;;5A");
        // Unsupported SS3.
        assert_unsupported(b"O2X");
        assert_unsupported(b"O2");
        // Control codepoints and the kitty functional keys are not chars.
        assert_unsupported(b"[1;5u");
        assert_unsupported(b"[57358u");
    }

    #[test]
    fn test_parse_pushback() {
        // An Esc cancels a CSI sequence and is pushed back.
        let mut iter = b"[1;5\x1B[A".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event_pushback(b'\x1B', &mut iter),
            (Event::Unsupported(b"\x1B[1;5".to_vec()), Some(b'\x1B'))
        );
        // The rest is left for the next event.
        assert_eq!(iter.next().unwrap().unwrap(), b'[');
        // The public API keeps the byte in the unsupported bytes.
        let mut iter = b"[1;5\x1B".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event(b'\x1B', &mut iter).unwrap(),
            Event::Unsupported(b"\x1B[1;5\x1B".to_vec())
        );
        // Other control chars too.
        let mut iter = b"[1\x01".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event_pushback(b'\x1B', &mut iter),
            (Event::Unsupported(b"\x1B[1".to_vec()), Some(0x01))
        );
        // A UTF-8 lead byte followed by a non-continuation byte.
        let mut iter = b"a".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event_pushback(0xC3, &mut iter),
            (Event::Unsupported(vec![0xC3]), Some(b'a'))
        );
        let mut iter = b"a".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event(0xC3, &mut iter).unwrap(),
            Event::Unsupported(vec![0xC3, b'a'])
        );
        // A complete key before the pushed back byte.
        let mut iter = b"[\x1B".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event_pushback(b'\x1B', &mut iter),
            (
                Event::Key(Key::new_mod(KeyCode::Char('['), KeyMod::Alt)),
                Some(b'\x1B')
            )
        );
        // The public API can not push back so it is unsupported.
        let mut iter = b"[\x1B".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event(b'\x1B', &mut iter).unwrap(),
            Event::Unsupported(b"\x1B[\x1B".to_vec())
        );
        // No pushback for good input.
        let mut iter = b"[A".iter().map(|b| Ok(*b));
        assert_eq!(
            parse_event_pushback(b'\x1B', &mut iter),
            (Event::Key(Key::new(KeyCode::Up)), None)
        );
    }

    #[test]
    fn test_parse_bad_utf8() {
        // A stray continuation byte does not eat the following input.
        let mut iter = "abc".bytes().map(Ok);
        assert_eq!(
            parse_event(0x80, &mut iter).unwrap(),
            Event::Unsupported(vec![0x80])
        );
        assert_eq!(iter.next().unwrap().unwrap(), b'a');
        // Truncated multi-byte char.
        let mut iter = std::iter::empty();
        assert_eq!(
            parse_event(0xE2, &mut iter).unwrap(),
            Event::Unsupported(vec![0xE2])
        );
    }

    #[test]
    fn test_parse_libtickit_unicode_and_no_mods() {
        let mut map = HashMap::<_, _>::from_iter([
            // Codepoints > 255 used to be dropped.
            (
                "[8364;5u",
                Event::Key(Key::new_mod(KeyCode::Char('€'), KeyMod::Ctrl)),
            ),
            ("[97u", Event::Key(Key::new(KeyCode::Char('a')))),
            ("[97;1u", Event::Key(Key::new(KeyCode::Char('a')))),
            (
                "[13;5u",
                Event::Key(Key::new_mod(KeyCode::Char('\n'), KeyMod::Ctrl)),
            ),
        ]);
        test_parse_event(b'\x1B', &mut map);
    }

    #[test]
    fn test_parse_libtickit_ascii() {
        let csi_sequences = *b"\x1b\x9b";
        let mod_map =
            HashMap::<_, _>::from_iter([("6", KeyMod::CtrlShift), ("8", KeyMod::AltCtrlShift)]);
        let mut upper_letters = HashMap::new();
        for n in 65..91 {
            upper_letters.insert(format!("{}", n), KeyCode::Char((n as u8) as char));
        }

        for csi in csi_sequences.iter() {
            let item = csi;
            let mut map = HashMap::new();
            for (mod_str, mods) in mod_map.iter() {
                for (letter_str, code) in upper_letters.iter() {
                    let start_seq = if *csi == b'\x9b' { "" } else { "[" };
                    let str = format!("{}{};{}u", start_seq, letter_str, mod_str);
                    map.insert(str, Event::Key(Key::new_mod(*code, *mods)));
                }
            }
            test_parse_event_dynamic(*item, &mut map);
        }
    }

    #[test]
    fn test_parse_libtickit_special() {
        let csi_sequences = *b"\x1b\x9b";
        let mod_map = HashMap::<_, _>::from_iter([
            ("2", KeyMod::Shift),
            ("3", KeyMod::Alt),
            ("4", KeyMod::AltShift),
            ("5", KeyMod::Ctrl),
            ("6", KeyMod::CtrlShift),
            ("7", KeyMod::AltCtrl),
            ("8", KeyMod::AltCtrlShift),
        ]);
        let mut special_key_codes = HashMap::new();
        special_key_codes.insert("27", KeyCode::Esc);
        special_key_codes.insert("127", KeyCode::Backspace);
        for csi in csi_sequences.iter() {
            let mut map = HashMap::new();
            let item = csi;
            for (mod_str, mods) in mod_map.iter() {
                for (letter_str, code) in special_key_codes.iter() {
                    let start_seq = if *csi == b'\x9b' { "" } else { "[" };
                    let str = format!("{}{};{}u", start_seq, letter_str, mod_str);
                    map.insert(str, Event::Key(Key::new_mod(*code, *mods)));
                }
            }
            test_parse_event_dynamic(*item, &mut map);
        }
    }

    /// Parse seq (what follows the Esc).
    fn parse_seq(seq: &str) -> Event {
        parse_event(b'\x1B', &mut seq.bytes().map(Ok)).unwrap()
    }

    #[test]
    fn test_parse_kitty_lock_keys() {
        let key = |code, mods| Event::Key(Key { code, mods });
        // 1 + the bits: Caps Lock 64, Num Lock 128 or both.
        for lock in [0, 64, 128, 192] {
            for (seq, code, mods) in [
                (
                    format!("[99;{}u", 5 + lock),
                    KeyCode::Char('c'),
                    KeyMod::Ctrl,
                ),
                (
                    format!("[13;{}u", 2 + lock),
                    KeyCode::Char('\n'),
                    KeyMod::Shift,
                ),
                (format!("[1;{}A", 5 + lock), KeyCode::Up, KeyMod::Ctrl),
                (format!("[3;{}~", 3 + lock), KeyCode::Delete, KeyMod::Alt),
            ] {
                assert_eq!(parse_seq(&seq), key(code, Some(mods)), "{seq}");
            }
            assert_eq!(
                parse_seq(&format!("[27;{}u", 1 + lock)),
                key(KeyCode::Esc, None)
            );
            assert_eq!(
                parse_seq(&format!("[1;{}A", 1 + lock)),
                key(KeyCode::Up, None)
            );
        }
        // Super, hyper and meta make it another key (not supported), 0 is not
        // valid.
        for mods in [0, 9, 17, 33, 9 + 128] {
            let seq = format!("[99;{mods}u");
            assert!(matches!(parse_seq(&seq), Event::Unsupported(_)), "{seq}");
        }
    }

    #[test]
    fn test_parse_kitty_keypad() {
        let codes: Vec<_> = (57399..=57426)
            .map(|code| match parse_seq(&format!("[{code}u")) {
                Event::Key(Key { code, mods: None }) => code,
                event => panic!("{code}: {event:?}"),
            })
            .collect();
        let mut expected: Vec<_> = "0123456789./*-+\n=,".chars().map(KeyCode::Char).collect();
        expected.extend([
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::Insert,
            KeyCode::Delete,
        ]);
        assert_eq!(codes, expected);
        assert_eq!(
            parse_seq("[57400;133u"),
            Event::Key(Key::new_mod(KeyCode::Char('1'), KeyMod::Ctrl))
        );
        // Not keypad keys: Caps Lock, begin.
        for code in [57358, 57398, 57427] {
            assert!(matches!(
                parse_seq(&format!("[{code}u")),
                Event::Unsupported(_)
            ));
        }
    }
}
