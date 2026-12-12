# sl-console ![Rust](https://github.com/sl-sh-dev/sl-console/workflows/Rust/badge.svg?branch=master)

**sl-console** is a pure Rust, bindless library for low-level handling,
manipulating and reading information about terminals.  It is the terminal
layer used by [sl-liner](https://github.com/sl-sh-dev/sl-liner) (and so
[sl-sh](https://github.com/sl-sh-dev/sl-sh)).

It is a fork of [termion](https://gitlab.redox-os.org/redox-os/termion) that:

- Adds Windows support (Windows 10 or later, any console that supports ANSI
  escape codes), based on
  [Jezza's MR](https://gitlab.redox-os.org/redox-os/termion/-/merge_requests/151).
- Treats the console/tty as a thread safe singleton (`conin()`/`conout()`)
  which fixes termion's async input issues.
- Supports non-blocking reads, polling and reads with a timeout.
- Parses modified special keys (Ctrl/Alt/Shift + arrows, F-keys, etc.)
  including the [fixterms](http://www.leonerd.org.uk/hacks/fixterms/) `CSI u`
  encoding.
- Drops Redox support (no maintainer, see below).

Sl-console is bindless, meaning that it is not a front-end to some other
library (e.g., ncurses or termbox), but a standalone library directly talking
to the TTY.  It generates escapes and API calls for the user, which makes it a
whole lot cleaner to use escapes.

Supports macOS, Linux, the BSDs and Windows (in general, ANSI terminals).

## Features

- Raw mode.
- TrueColor and 256-color mode.
- Cursor movement and querying the cursor position.
- Text formatting.
- Console size.
- TTY-only streams (read/write the tty even if stdin/stdout are redirected).
- Termios control.
- Password input.
- Safe `isatty` wrapper.
- Special key events (modifiers, function keys, etc.).
- Non-blocking/timeout input events.
- Mouse input.
- Alternate screen.

## Cargo.toml

```toml
[dependencies]
sl-console = { git = "https://github.com/sl-sh-dev/sl-console.git" }
```

The minimum supported Rust version (MSRV) is 1.97 (edition 2024).  The MSRV
tracks Rust releases from about the last six months and bumping it is not
considered a breaking change.

## The console

- Call `con_init()` once at startup.  If it returns an error there is no
  tty/console to attach to, do not call `conin()`/`conout()` in that case (they
  will panic).  `conin_r()`/`conout_r()` return a `Result` instead.
- `conin()`/`conout()` are the read and write sides of the tty (`/dev/tty` on
  unix, `CONIN$`/`CONOUT$` on Windows).  They work like `stdin()`/`stdout()`:
  each operation locks, or call `lock()` to hold the lock.  They bypass
  stdin/stdout so they reach the terminal even if those are redirected.
- Raw mode: `conout().raw_mode_on()`/`raw_mode_off()`, or `into_raw_mode()`
  for an RAII guard that restores the previous mode when dropped.
- Input: `ConsoleReadExt` provides `get_event()`, `get_event_timeout()`,
  `get_key()` and the `events()`/`keys()`/`events_and_raw()` iterators.
  `ConsoleRead::poll()` and `read_timeout()` give lower level access.  A read
  that times out returns an error of kind `WouldBlock`.

## Notes on threading

Sl-console is thread safe.  Conin/conout are singletons that are protected by
a reentrant mutex (from parking_lot, std's `ReentrantLock` is not stable yet).
The unix version will not start any threads on its own, it uses non-blocking
io and poll/select for non-blocking conin.  The Windows version will start a
thread when conin is initialized (usually when `con_init()` is called but
possibly when `conin()`/`conin_r()` is called if that happens first).  This
thread lasts for the life of the program and reads the input console
(`CONIN$`).

Entering raw mode requires locks on both conin and conout.  It will not
deadlock (uses `try_lock()` not `lock()`) so may return a `WouldBlock` error
if it can not get both locks.  In general you probably want to access the
console from a single thread to avoid issues but it is thread safe.  It just
may be hard to keep input and output straight and entering raw mode once
multiple threads are accessing the console might be tricky (entering raw mode
first would be best).

## A note on stability

This forked crate is not yet stable (pre 1.0), but it is in use so the API
changes as little as possible.  See the [CHANGELOG](CHANGELOG.md).

## Examples

### Style and colors.

```rust,no_run
use sl_console::*;
use sl_console::{color, style};

use std::io::{stdout, Write};

fn main() {
    // If stdout is the tty/console this will work.
    // Check to make sure stdout is a tty (skipping this will leave escape
    // codes in your output if not a tty/console).
    println!("Direct to stdout:");
    if is_tty(&stdout()) {
        println!("{}Red", color::Fg(color::Red));
        println!("{}Blue", color::Fg(color::Blue));
        println!("{}Blue'n'Bold{}", style::Bold, style::Reset);
        println!("{}Just plain italic{}", style::Italic, style::Reset);
    } else {
        println!("stdout not a tty!");
    }

    // Alternatively use the console directly.
    // This skips stdout and opens the tty/console directly.
    println!("\nDirect to console:");
    // If con_init() returns an error then there is no tty/console to attach
    // to.  DO NOT call conin()/conout() in this case, they will panic if there
    // is no console.
    con_init().unwrap();
    // The lock below is optional, works like lock() for stdout() and saves
    // each access to conout from needing to lock.  Note the locks in
    // conin/conout are reentrant so it is safe to lock multiple times in the
    // same thread (it won't deadlock).
    let mut conout = conout().lock();
    write!(conout, "{}Red\n", color::Fg(color::Red)).unwrap();
    write!(conout, "{}Blue\n", color::Fg(color::Blue)).unwrap();
    write!(conout, "{}Blue'n'Bold{}\n", style::Bold, style::Reset).unwrap();
    write!(conout, "{}Just plain italic{}\n", style::Italic, style::Reset).unwrap();
}
```

### Moving the cursor

```rust,no_run
use sl_console::*;

use std::io::{stdout, Write};

fn main() {
    // If stdout is the tty/console this will work.
    // Check to make sure stdout is a tty (skipping this will leave escape
    // codes in your output if not a tty/console) and won't clear or goto (1, 1).
    if is_tty(&stdout()) {
        print!("{}{}Stdout Stuff", clear::All, cursor::Goto(1, 1));
    }
    stdout().flush().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5000));

    // Alternatively use the console directly.
    // This skips stdout and opens the tty/console directly.
    con_init().unwrap();
    let mut conout = conout();
    write!(conout, "{}{}Console Stuff", clear::All, cursor::Goto(1, 1)).unwrap();
    conout.flush().unwrap();
}
```

### Keys with a timeout

```rust,no_run
use sl_console::*;
use sl_console::event::{Event, KeyCode};
use std::io::{self, Write};
use std::time::Duration;

fn main() {
    con_init().unwrap();
    let mut conin = conin();
    let mut conout = conout().into_raw_mode().unwrap();
    write!(conout, "Press keys, q to quit.\r\n").unwrap();
    conout.flush().unwrap();

    loop {
        match conin.get_event_timeout(Duration::from_millis(500)) {
            Some(Ok(Event::Key(key))) if key.code == KeyCode::Char('q') => break,
            Some(Ok(event)) => write!(conout, "{event:?}\r\n").unwrap(),
            // Nothing was pressed in the last 500ms.
            Some(Err(err)) if err.kind() == io::ErrorKind::WouldBlock => {}
            Some(Err(err)) => panic!("Read error: {err}"),
            // EOF
            None => break,
        }
        conout.flush().unwrap();
    }
}
```

### Mouse

```rust,no_run
use sl_console::*;
use sl_console::event::{Event, KeyCode, MouseEvent};
use sl_console::input::MouseTerminal;
use std::io::Write;

fn main() {
    con_init().unwrap();
    let conout = conout().into_raw_mode().unwrap();
    let mut conout = MouseTerminal::from(conout);

    write!(conout, "{}{}q to exit. Click, click, click!", clear::All, cursor::Goto(1, 1)).unwrap();
    conout.flush().unwrap();

    for evt in conin().events() {
        match evt.unwrap() {
            Event::Key(key) if key.code == KeyCode::Char('q') => break,
            Event::Mouse(MouseEvent::Press(_, x, y)) => {
                write!(conout, "{}x", cursor::Goto(x, y)).unwrap();
            }
            _ => {}
        }
        conout.flush().unwrap();
    }
}
```

### Read a password

```rust,no_run
use sl_console::*;
use std::io::{self, Read, Write};

/// Read a line without echo (raw mode is on).  Ctrl-C/Ctrl-D abort.
fn read_line(conin: &mut impl Read) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut byte = [0_u8];
    loop {
        if conin.read(&mut byte)? == 0 {
            return Ok(None);
        }
        match byte[0] {
            3 | 4 => return Ok(None),
            // Backspace, remove the last (possibly multi-byte) char.
            0x7f => {
                while let Some(b) = buf.pop() {
                    if b & 0xC0 != 0x80 {
                        break;
                    }
                }
            }
            b'\n' | b'\r' => break,
            c => buf.push(c),
        }
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn main() {
    con_init().unwrap();
    let mut conin = conin().lock();
    // Raw mode so entered text is not echoed back.
    let mut conout = conout().lock().into_raw_mode().unwrap();

    conout.write_all(b"password: ").unwrap();
    conout.flush().unwrap();

    if let Ok(Some(pass)) = read_line(&mut conin) {
        write!(conout, "\r\nYou typed {} chars.\r\n", pass.chars().count()).unwrap();
    } else {
        conout.write_all(b"\r\nError\r\n").unwrap();
    }
}
```

## Usage

See `examples/`, and the documentation, which can be rendered using
`cargo doc --open`.  Run an example with `cargo run --example keys`
(`debug_events` is useful to see exactly what your terminal sends).

For a more complete example, see
[a minesweeper implementation](https://github.com/sl-sh-dev/sl-console/blob/master/examples/minesweeper.rs).
This was ported from
[redox games minesweeper](https://gitlab.redox-os.org/redox-os/games/-/tree/master/src/minesweeper).

<img src="image.png" width="200">

## Note on Redox support

It is removed in this fork.  Without someone to maintain it it is not viable.
If someone wants to re-add and maintain it (should not be hard, start with
termion sys/redox and look at the changes in sys/unix) that would be cool.

## License

MIT/X11.
