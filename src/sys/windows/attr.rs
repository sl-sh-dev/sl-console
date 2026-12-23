use std::io;

/// Get the result of a call to WinAPI (that returns a BOOL) as an [`io::Result`].
#[inline]
pub(crate) fn result(return_value: i32) -> io::Result<()> {
    if return_value != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
