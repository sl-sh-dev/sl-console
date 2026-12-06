use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::System::Console::GetConsoleMode;

/// Is this stream a TTY?
pub fn is_tty<T: AsRawHandle>(stream: &T) -> bool {
    let mut console_mode = 0;
    // This should fail if not a handle to CONIN$ or CONOUT$...
    // SAFETY: GetConsoleMode only reads the handle and writes console_mode.
    let rc = unsafe { GetConsoleMode(stream.as_raw_handle(), &mut console_mode) };
    rc != 0
}
