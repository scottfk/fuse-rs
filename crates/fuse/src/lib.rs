//! fuse-rs: libfuse 3.18.3's mount helpers, `fusermount3` and `mount.fuse3`, ported
//! to Rust.
//!
//! [`mount_util`] and [`util`] follow upstream's `lib/mount_util.c` and `lib/util.c`
//! (the parts the helpers are built with), [`out`] is their `fprintf(stderr, ...)`,
//! and [`sys`] holds every call into C. The programs are in `src/bin/`.

/// The program's entry point, as C's: `main()` is called by glibc directly, without
/// the Rust runtime's start-up. That start-up sets SIGPIPE to ignored (which children
/// such as `/bin/mount` would inherit) and reopens closed standard descriptors on
/// `/dev/null` (which would change the descriptor numbers the program gets, and so the
/// `fd=` mount option); C does neither. Use with `#![cfg_attr(not(test), no_main)]`:
/// `fuse::c_main!(main);` (the unit-test build of a binary keeps the test harness's
/// own `main`).
#[macro_export]
macro_rules! c_main {
    ($f:path) => {
        #[cfg(not(test))]
        #[unsafe(export_name = "main")]
        extern "C" fn c_main(_argc: core::ffi::c_int, _argv: *const *const core::ffi::c_char) -> core::ffi::c_int {
            $f();
            0
        }
    };
}

pub mod mount_util;
pub mod out;
pub mod sys;
pub mod util;
