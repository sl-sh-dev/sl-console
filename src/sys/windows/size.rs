use std::fs::OpenOptions;
use std::io;
use std::mem::zeroed;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::System::Console::GetConsoleScreenBufferInfo;

use crate::sys::attr::result;

/// Get the size of the terminal as (columns, rows).
pub fn terminal_size() -> io::Result<(u16, u16)> {
    // Open (and automatically close) the console so this works even if
    // stdout is redirected.
    let conout = OpenOptions::new().read(true).write(true).open("CONOUT$")?;
    // SAFETY: CONSOLE_SCREEN_BUFFER_INFO is a plain C struct (zeroed is
    // valid) and the handle is open for the duration of the call.
    let mut csbi = unsafe { zeroed() };
    result(unsafe { GetConsoleScreenBufferInfo(conout.as_raw_handle(), &mut csbi) })?;
    let width = csbi.srWindow.Right - csbi.srWindow.Left;
    let height = csbi.srWindow.Bottom - csbi.srWindow.Top;
    // windows starts counting at 0, unix at 1, add one to replicate unix behaviour.
    Ok(((width + 1) as u16, (height + 1) as u16))
}
