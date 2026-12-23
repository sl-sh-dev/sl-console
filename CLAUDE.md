# sl-console: agent orientation

Terminal library (termion fork) used by sl-liner -> sl-sh. Library only, no binary.
In use downstream: **keep the public API stable** unless it is buggy.

## Layout

- `src/lib.rs` crate docs, re-exports (`con_init`, `conin`, `conout`, `ConsoleRead`,
  `ConsoleWrite`, `ConsoleReadExt`, `RawModeExt`, `terminal_size`, `is_tty`), README doctest.
- `src/console.rs` the core: `LazyLock` singletons `CONSOLE_IN`/`CONSOLE_OUT`, each a
  `parking_lot::ReentrantMutex<RefCell<ConsoleIn/Out>>`. `Conin`/`Conout` are unlocked
  handles (lock per call, like `Stdin`), `ConsoleInLock`/`ConsoleOutLock` hold the lock.
  `ConsoleIn.leftover` is a byte read but unused by the last event; reads/polls honor it.
  `set_raw_mode` needs conout locked and `try_lock`s conin (WouldBlock if it can't).
- `src/input.rs` `event_and_raw()` (reads first 1-2 bytes with the caller's timeout,
  then the rest of a sequence via `SequenceBytes` with `SEQUENCE_TIMEOUT` = 50ms,
  or `CSI_TIMEOUT` = 500ms after `ESC [` if an escape timeout is set),
  `ConsoleReadExt` (get_event/get_event_timeout/get_key + iterators), `MouseTerminal`.
- `src/event.rs` `Event`/`Key`/`KeyCode`/`KeyMod`/`MouseEvent` and the byte parser
  `parse_event()`. Parser never errors on bad input: it returns `Event::Unsupported(raw
  bytes)` (inner fns return `Err`, the wrapper converts). Iterator ending right after ESC
  = Esc key; after `ESC O` = Alt-O; after `ESC [` = Alt-[.
- `src/sys/unix/` `/dev/tty` opened O_NONBLOCK; `wait_readable()` uses poll(2), except
  select(2) on Apple (poll does not work on ttys there); EINTR is retried.
- `src/sys/windows/` `CONIN$` read by a background thread into a `std::sync::mpsc`
  channel; `SysConsoleIn.peeked` holds a value received by a poll. `windows-sys` bindings.
- `src/{color,style,cursor,clear,scroll,screen,raw}.rs` escape sequence types (`Display`)
  and RAII wrappers (`RawTerminal`, `HideCursor`, `AlternateScreen`). `macros.rs` has
  `csi!` and `derive_csi_sequence!`.

## Commands

- Tests need a tty (console tests open `/dev/tty`): `script -q /dev/null cargo test
  < /dev/null` on macOS (redirect stdin or script can fail when stdin is a socket), `script -e -c "cargo test" /dev/null` on Linux. Tests without a tty (what the
  Windows CI job runs): see the filter list in `.github/workflows/rust.yml`.
- `src/test_util.rs` (`#[cfg(test)]`) has `MockConsole`: scriptable input (`Input::Data`,
  `WouldBlock`, `Interrupted`, `Error`), captured output, raw mode flag, shared via `Rc` so
  wrappers can be inspected after moving it. Use it for anything not needing a real tty.
- Real-tty tests (console.rs, raw.rs) run in parallel threads: lock conin before conout.
- Coverage: `script -q /dev/null cargo llvm-cov --lib --summary-only` (cargo-llvm-cov).
  Pipe test output through `tr -d '\r'` before grepping (raw mode test writes CRs).
- Lint: `cargo fmt --check && cargo clippy --all-targets -- -D warnings`
- Windows type-check from macOS/Linux: `cargo clippy --all-targets --target
  x86_64-pc-windows-msvc -- -D warnings` (needs `rustup target add x86_64-pc-windows-msvc`).
- Docs: `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`. README code blocks are
  compiled as doctests (`ReadmeDoctests` in lib.rs), so keep them valid (`rust,no_run`).
- MSRV check: `cargo +<rust-version> check --all-targets` (also in CI). The local
  default `stable` toolchain may be older than the MSRV, use an explicit `+1.xx`.
- Interactive check: `cargo run --example debug_events` / `keys`. Input parsing can be
  smoke tested by driving an example through a pty (python `pty.fork`).

## Conventions

- MSRV policy: roughly the Rust release from ~6 months ago, latest edition (2024).
  Keep `rust-version`, the README and the CI msrv job in sync.
- Prefer std over small deps. `parking_lot` stays until std `ReentrantLock` is stable.
- Keep `CHANGELOG.md` updated for behavior changes.
- No Redox support (removed in the fork).
