//! `lib/util.c`: the part `fusermount3` is built with.

use crate::sys;

/// `libfuse_strtol()`: a whole base-10 `long`, or `Err(-errno)` (`-EINVAL` if it isn't
/// one).
pub fn libfuse_strtol(s: &[u8]) -> Result<i64, i32> {
    let (val, used, e) = sys::strtol10(s);
    if e != 0 {
        return Err(-e);
    }
    // `*endptr != '\0'`: the string comes from an argument or the environment, so it
    // has no NUL inside and its end is its length.
    if used == 0 || used != s.len() {
        return Err(-libc::EINVAL);
    }
    Ok(val)
}
