# Changelog

## 0.11.0

Maintenance release: modernized the crate, trimmed dependencies and fixed a
number of input parsing bugs.  The public API is unchanged, but some behavior
changed where it was buggy (noted below).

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
  fast, key repeat, pasted input) is now reported as Esc.  Previously it was
  lost or blocked until the next key press and merged with it.
- Bytes after the first byte of an event are now read with a short (50ms)
  timeout, so a lone `ESC O` or `ESC [` is reported as Alt-O/Alt-[ instead of
  blocking until the next key press.
- rxvt mouse wheel down was reported as wheel up.
- Alt + a non-ASCII char (e.g. Alt-é) now reports the char, not its first
  UTF-8 byte as a Latin-1 char.
- A stray/invalid UTF-8 byte no longer consumes up to three following input
  bytes.
- `CSI u` (fixterms) keys with codepoints above 255 are now parsed (they were
  dropped), `CSI <code> u` without modifiers is supported and Enter is
  reported as `Char('\n')` (consistent with unmodified Enter).
- A modifier parameter of 1 (no modifiers), e.g. `ESC [ 3 ; 1 ~`, is now
  parsed as the unmodified key.
- `Event::Unsupported` now always contains the raw bytes of the sequence (some
  cases returned the parsed numbers instead).
- Private CSI sequences (e.g. device attribute replies) are consumed whole
  instead of turning their tail into key presses.
- rxvt shifted special keys (`ESC [ 3 $`) no longer swallow the next key and
  are reported as Shift+key, `ESC [ x @` is Ctrl+Shift+key.
- Cursor keys and Home/End in application mode (`ESC O A` etc.) are now
  recognized.
- SGR/rxvt/X10 mouse events with modifier keys held, and drags with any
  button, are now recognized (drag is `MouseEvent::Hold`, as SGR already
  reported).
- `style::NoBold` now emits SGR 22 (normal intensity).  SGR 21 is double
  underline on most modern terminals.
- Unix: a signal (e.g. SIGWINCH on resize) no longer makes a blocking read
  return a spurious `WouldBlock` error, and timeouts are resumed after a
  signal.  Uses `poll(2)` (no `FD_SETSIZE` limit) except on Apple platforms
  where `select(2)` is still required for ttys.
- Unix: `terminal_size()`/`terminal_size_pixels()` no longer leak a file
  descriptor when the ioctl fails.
- Windows: `terminal_size()` no longer leaks a console handle on every call.
- Windows: the input thread reads in blocks instead of a byte per syscall.
- `ConsoleIn` reads and polls now return a byte left over from parsing an
  event instead of skipping it.
- `cursor::cursor_pos()` could panic on a `Duration` underflow near its
  timeout.
- `MouseTerminal`, `HideCursor` and `AlternateScreen` no longer panic in
  `drop` on a write error (which would abort if already unwinding) and now
  flush.

### Other

- README examples fixed (they used APIs that no longer exist) and are now
  compiled as doc tests.
- Removed the stale Travis and GitLab CI configs, GitHub Actions now runs
  fmt, clippy, docs, an MSRV check and tests on Linux, macOS and Windows.
- Examples fixed for clippy, minesweeper now uses a real random seed.

## 0.10.1 and earlier

See the git history.  This crate was forked from
[termion](https://gitlab.redox-os.org/redox-os/termion).
