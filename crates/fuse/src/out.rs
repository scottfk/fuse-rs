//! Messages: C's `fprintf(stderr, ...)`, `perror()` and `printf()`, formatted in
//! Rust and written through glibc's own streams, so the system calls are C's too.

use crate::sys;

/// Concatenate the parts of a message (strings, byte strings and numbers) into bytes.
#[macro_export]
macro_rules! msg {
    ($($part:expr),* $(,)?) => {{
        let mut v: Vec<u8> = Vec::new();
        $( $crate::out::Part::put_into(&$part, &mut v); )*
        v
    }};
}

/// Something that goes into a [`msg!`].
pub trait Part {
    fn put_into(&self, v: &mut Vec<u8>);
}

impl Part for &str {
    fn put_into(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(self.as_bytes());
    }
}

impl Part for String {
    fn put_into(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(self.as_bytes());
    }
}

impl Part for &[u8] {
    fn put_into(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(self);
    }
}

impl Part for Vec<u8> {
    fn put_into(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(self);
    }
}

impl Part for &Vec<u8> {
    fn put_into(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(self);
    }
}

impl<const N: usize> Part for &[u8; N] {
    fn put_into(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(&self[..]);
    }
}

macro_rules! display_part {
    ($($t:ty),*) => {$(
        impl Part for $t {
            fn put_into(&self, v: &mut Vec<u8>) {
                v.extend_from_slice(self.to_string().as_bytes());
            }
        }
    )*};
}
display_part!(i32, u32, i64, u64, usize, isize);

/// `fprintf(stderr, ...)`: the message formatted here, written through glibc's
/// `stderr`.
pub fn err(m: &[u8]) {
    sys::fwrite_stderr(m);
}

/// glibc's `perror(s)`.
pub fn perror(s: &str) {
    sys::perror(s);
}

/// `printf(...)`: through glibc's `stdout`, which `exit()` flushes.
pub fn out(m: &[u8]) {
    sys::fwrite_stdout(m);
}
