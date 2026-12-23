# Changelog

## 0.11.0

Maintenance release: modernized the crate, trimmed dependencies and fixed a
number of input parsing bugs.  The public API is unchanged except for bracketed
paste support (new `Event` variants, see below), some behavior changed where it
was buggy (noted below).

### Toolchain and dependencies

- Rust edition 2024, MSRV (`rust-version`) is now 1.97.
- Removed `lazy_static` (now `std::sync::LazyLock`), `numtoa` (now `format!`),
  `scopeguard` and, on Windows, `crossbeam-channel` (now `std::sync::mpsc`).
- Replaced the unmaintained `winapi` with `windows-sys`.
- Updated `parking_lot` to 0.13 and `simple_logger` (dev only) to 5.
- Unparsable input is now logged at `debug` level instead of `error`.

### Bug fixes

- Input parsing no longer hangs (looping forever and allocating) on truncated
  mouse or numbered CSI sequences.
- X10 mouse events with a button byte of 128-159 no longer panic in debug
  builds (integer overflow), invalid button bytes (below 32) are now reported
  as unsupported.
- An Esc key press that arrives in the same read as the previous key (typing
  fast, pasted input) is now reported as Esc.  Previously it was lost or
  blocked until the next key press and merged with it.
- Several Esc presses that arrive together (fast or held down Esc) are now
  reported as that many Esc keys, they used to be merged into Alt-Esc.  Note
  that a terminal that encodes Alt + special key as ESC + sequence (rxvt
  Alt + arrow, `ESC ESC [ A`) is now reported as Esc then the key (it used to
  be Alt-Esc, `[` and `A`).
- Bytes after the first byte of an event are now read with a short (50ms)
  timeout, so a lone `ESC O` or `ESC [` is reported as Alt-O/Alt-[ instead of
  blocking until the next key press.
- rxvt mouse wheel down was reported as wheel up.
- Alt + Enter/Tab are now `Char('\n')`/`Char('\t')` with `KeyMod::Alt`, they
  were reported as Alt+Ctrl+M/I.
- Alt + a non-ASCII char (e.g. Alt-é) now reports the char, not its first
  UTF-8 byte as a Latin-1 char.
- A stray/invalid UTF-8 byte no longer consumes up to three following input
  bytes, and an invalid continuation byte is used for the next event.
- A truncated sequence followed by an Esc (or other control char) no longer
  swallows the next sequence: the Esc starts the next event (`ESC [ ESC [ A`
  is Alt-[ then Up).  CAN/SUB cancel a sequence (ECMA-48) and are not keys.
  The public `parse_event()` can not push a byte back so it still reports
  these as unsupported (including the interrupting byte).
- `CSI u` (fixterms) keys with codepoints above 255 are now parsed (they were
  dropped), `CSI <code> u` without modifiers is supported, Enter/Tab are
  reported as `Char('\n')`/`Char('\t')` (consistent with the unmodified keys)
  and codepoint 0 as `Null`.  Other control codepoints and the private use
  area (kitty functional keys, except the keypad) are unsupported instead of
  chars.
- A modifier parameter of 1 (no modifiers), e.g. `ESC [ 3 ; 1 ~`, is now
  parsed as the unmodified key.  Modified cursor/F1-F4 keys must have 1 as
  the first parameter (`ESC [ 1 ; 5 A`) and a cursor position report in
  column 1 (`ESC [ 24 ; 1 R`) is not mistaken for F3.
- Empty CSI parameters get their default (1) instead of being dropped, which
  shifted the following parameters.
- `Event::Unsupported` now always contains the raw bytes of the sequence (some
  cases returned the parsed numbers instead).
- Private CSI sequences and mode reports (e.g. device attribute replies,
  `ESC [ 4 ; 2 $ y`) are consumed whole instead of turning their tail into
  key presses.
- rxvt shifted special keys (`ESC [ 3 $`) no longer swallow the next key and
  are reported as Shift+key, `ESC [ x @` is Ctrl+Shift+key.
- Cursor keys and Home/End in application mode (`ESC O A` etc.) are now
  recognized, as are SS3 keys with a modifier digit (`ESC O 2 P` is
  Shift-F1, previously only `ESC O 5 P..S` and the final byte leaked out as a
  key press).  If the byte after the digit is not a key it is kept for the
  next event.
- SGR/rxvt/X10 mouse events with modifier keys held, and drags with any
  button, are now recognized (drag is `MouseEvent::Hold`, as SGR already
  reported).
- `style::NoBold` now emits SGR 22 (normal intensity).  SGR 21 is double
  underline on most modern terminals.
- Unix: a signal (e.g. SIGWINCH on resize) no longer makes a blocking read
  return a spurious `WouldBlock` error, and timeouts are resumed after a
  signal.  Uses `poll(2)` (no `FD_SETSIZE` limit) except on Apple platforms
  where `select(2)` is still required for ttys.
- Waiting with a huge timeout (e.g. `Duration::MAX`) waits (practically)
  forever.  Unix: long timeouts no longer return early (select rejected
  timeouts over 1e8 seconds, poll's are limited to about 24 days).
- `ConsoleIn` timed reads keep waiting for the rest of the timeout after a
  spurious wakeup instead of returning `WouldBlock` early.
- macOS: a tty fd above `FD_SETSIZE` (which select can not use) no longer
  makes timed reads return immediately in a busy loop, it falls back to
  checking every 10ms with a non-blocking read.  `poll` now reports whether
  input is really ready on such an fd (it always reported ready), the byte
  read to find out is returned by the next read.
- Unix: `terminal_size()`/`terminal_size_pixels()` no longer leak a file
  descriptor when the ioctl fails.
- Unix: leaving raw mode (and dropping the console) restores the terminal
  settings it had when raw mode was last entered, not the ones it had when
  the console was opened.  A program run between two raw mode sessions (a
  shell running `stty -echo` between prompts) used to have its changes
  undone.
- Windows: `terminal_size()` no longer leaks a console handle on every call.
- Windows: non-ASCII input is now UTF-8.  The input thread reads with
  `ReadConsoleW` and converts from UTF-16 (`ReadFile` returned bytes in the
  console code page, usually not UTF-8).  It also reads in blocks instead of
  a byte per syscall.
- Windows: the input thread no longer exits on an empty or aborted read
  (Ctrl-C/Ctrl-Z in cooked mode), which made all following reads EOF.  It
  backs off on read errors instead of spinning and gives up (EOF) after 100
  consecutive errors.  Its channel is bounded so it can not use unbounded
  memory.
- Windows: input bytes read just before a read error are no longer dropped.
- Windows: the console input handle used for raw mode is owned by the
  console (the input thread uses a duplicate).
- `ConsoleIn` reads and polls now return a byte left over from parsing an
  event instead of skipping it.
- `cursor::cursor_pos()` could panic on a `Duration` underflow near its
  timeout, returned wrong coordinates if non-ASCII input preceded the reply
  and stopped at any typed ahead 'R' (it now reads until a complete
  `ESC [ row ; col R` reply).
- `MouseTerminal`, `HideCursor` and `AlternateScreen` no longer panic in
  `drop` on a write error (which would abort if already unwinding) and now
  flush.

### Bracketed paste

- `input::EnableBracketedPaste` and `input::DisableBracketedPaste` turn
  bracketed paste on and off.  Pasted text is then reported between the new
  `Event::PasteStart` and `Event::PasteEnd` events (`ESC [ 200 ~` and
  `ESC [ 201 ~`, previously unsupported), so applications can tell pasted
  text from typed keys.  Adding `Event` variants breaks exhaustive matches on
  `Event`.

### Kitty keyboard protocol

- For programs that turn on its first flag (`CSI > 1 u`): keys pressed with Caps
  Lock or Num Lock on and the keypad keys are now parsed, they were
  unsupported.  Terminals only send these when the protocol is on.

### Escape timeout

- `Conin::set_escape_timeout()` waits a little after an Esc that arrives on its
  own, so that an escape sequence split right after its Esc is not read as an
  Esc key and typed characters.  Off by default (nothing changes), for programs
  that get a lot of input, with mouse support for instance.  With it the bytes
  after `ESC [` can also take 500ms each, not only 50ms.

### Other

- README examples fixed (they used APIs that no longer exist) and are now
  compiled as doc tests.
- Removed the stale Travis and GitLab CI configs, GitHub Actions now runs
  fmt, clippy, docs, an MSRV check and tests on Linux, macOS and Windows.
- Examples fixed for clippy, minesweeper now uses a real random seed, the
  password examples handle backspace over multi-byte chars.
- Escape sequence types derive `Debug`.
- Much larger test suite (a mock console for input/output and wrapper tests,
  exact output tests for every escape sequence), about 96% line coverage of
  the library on unix.

### Known limitations

- A lone Esc that arrives in its own read is reported immediately, so an
  escape sequence split over reads (rare, very slow links) is seen as Esc
  followed by its characters, unless `Conin::set_escape_timeout()` is used.
  Esc and a key arriving in the same read (or
  within 50ms when the Esc arrived together with the previous key) are
  Alt + key, as with most terminal libraries.
- Some sequences are ambiguous: `ESC [ 1 ; 2..8 R` is both a modified F3
  and a cursor position report (row 1, columns 2-8).  Input events report it
  as the key and `cursor_pos()` as the position, so a modified F3 typed
  right before a `cursor_pos()` call can be taken as its reply.

## 0.10.1 and earlier

See the git history.  This crate was forked from
[termion](https://gitlab.redox-os.org/redox-os/termion).
