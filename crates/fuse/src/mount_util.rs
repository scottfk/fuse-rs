//! `lib/mount_util.c`: the parts `fusermount3` and `mount.fuse3` use. `/etc/mtab`
//! bookkeeping through `/bin/mount` and `/bin/umount`, resolving the mount point, and
//! looking for `fuseblk` support.

use crate::msg;
use crate::out::err;
use crate::sys;

/// `_PATH_MOUNTED`.
pub const PATH_MOUNTED: &[u8] = b"/etc/mtab";

/// `mtab_needs_update()`: whether `/etc/mtab` is a file to record mounts in.
fn mtab_needs_update(mnt: &[u8]) -> bool {
    // If mtab is within the new mount, don't touch it.
    if PATH_MOUNTED.starts_with(mnt) && PATH_MOUNTED.get(mnt.len()) == Some(&b'/') {
        return false;
    }
    // Skip the update if /etc/mtab doesn't exist or is on a read-only file system.
    if sys::lstat_mode(PATH_MOUNTED).is_none() {
        if sys::errno() == libc::ENOENT {
            return false;
        }
    } else {
        let ruid = sys::getuid();
        if ruid != 0 {
            sys::setreuid_real(0);
        }
        let res = sys::access(PATH_MOUNTED, libc::W_OK);
        let e = if res == -1 { sys::errno() } else { 0 };
        if ruid != 0 {
            sys::setreuid_real(ruid);
        }
        if e == libc::EROFS {
            return false;
        }
        if sys::access(b"/run/mount/utab", libc::F_OK) == -1 {
            return false;
        }
    }
    true
}

/// `unsafe_operand()`: whether a value would be read as an option by `/bin/mount` or
/// `/bin/umount`.
fn unsafe_operand(value: &[u8]) -> bool {
    value.first() == Some(&b'-')
}

/// What `fork()`, `execle()` and `waitpid()` of a `/bin/mount` or `/bin/umount` give
/// `add_mount()` and `remove_mount()`: the waitpid result, or -1.
fn run_helper(progname: &[u8], path: &[u8], args: &[&[u8]]) -> i32 {
    let mut block = sys::SigSet::empty();
    block.add(libc::SIGCHLD);
    let Some(old) = sys::sigprocmask(libc::SIG_BLOCK, &block) else {
        let e = sys::errno();
        err(&msg!(progname, ": sigprocmask: ", sys::strerror(e), "\n"));
        return -1;
    };
    let mut res = sys::fork();
    if res == -1 {
        let e = sys::errno();
        err(&msg!(progname, ": fork: ", sys::strerror(e), "\n"));
    } else if res == 0 {
        sys::sigprocmask_noold(libc::SIG_SETMASK, &old);
        if sys::setuid(sys::geteuid()) == -1 {
            let e = sys::errno();
            err(&msg!(progname, ": setuid: ", sys::strerror(e), "\n"));
            // QUIRK: the child returns -1 to the caller (`goto out_restore`) and goes
            // on running the parent's code; see QUIRKS.md.
            res = -1;
        } else {
            sys::execle_noenv(path, args);
            let e = sys::errno();
            let name = if path == b"/bin/mount" { "/bin/mount" } else { "/bin/umount" };
            err(&msg!(progname, ": failed to execute ", name, ": ", sys::strerror(e), "\n"));
            sys::exit(1);
        }
    } else {
        let (r, status) = sys::waitpid(res, 0);
        res = r;
        if res == -1 {
            let e = sys::errno();
            err(&msg!(progname, ": waitpid: ", sys::strerror(e), "\n"));
        }
        if status != 0 {
            res = -1;
        }
    }
    sys::sigprocmask_noold(libc::SIG_SETMASK, &old);
    res
}

/// `add_mount()`: record a mount with `/bin/mount -f`.
fn add_mount(progname: &[u8], fsname: &[u8], mnt: &[u8], fstype: &[u8], opts: &[u8]) -> i32 {
    if unsafe_operand(fsname) || unsafe_operand(mnt) || unsafe_operand(fstype) || unsafe_operand(opts) {
        // QUIRK: fuse_log(FUSE_LOG_DEBUG, ...), which goes to stderr whatever the
        // level.
        err(&msg!(progname, ": option-like mount argument, skipping mtab update\n"));
        return 0;
    }
    let args: [&[u8]; 11] =
        [b"/bin/mount", b"--no-canonicalize", b"-i", b"-f", b"-t", fstype, b"-o", opts, b"--", fsname, mnt];
    run_helper(progname, b"/bin/mount", &args)
}

/// `fuse_mnt_add_mount()`.
pub fn fuse_mnt_add_mount(progname: &[u8], fsname: &[u8], mnt: &[u8], fstype: &[u8], opts: &[u8]) -> i32 {
    if !mtab_needs_update(mnt) {
        return 0;
    }
    add_mount(progname, fsname, mnt, fstype, opts)
}

/// `remove_mount()`: remove a mount's record with `/bin/umount --fake`.
fn remove_mount(progname: &[u8], mnt: &[u8]) -> i32 {
    if unsafe_operand(mnt) {
        return 0;
    }
    let args: [&[u8]; 6] = [b"/bin/umount", b"--no-canonicalize", b"-i", b"--fake", b"--", mnt];
    run_helper(progname, b"/bin/umount", &args)
}

/// `fuse_mnt_remove_mount()`.
pub fn fuse_mnt_remove_mount(progname: &[u8], mnt: &[u8]) -> i32 {
    if !mtab_needs_update(mnt) {
        return 0;
    }
    remove_mount(progname, mnt)
}

/// `fuse_mnt_resolve_path()`: the mount point as an absolute path, with every
/// component but the last resolved (so a symlink as the last component is kept, to be
/// refused later), or `None` after a message.
pub fn fuse_mnt_resolve_path(progname: &[u8], orig: &[u8]) -> Option<Vec<u8>> {
    if orig.is_empty() {
        err(&msg!(progname, ": invalid mountpoint '", orig, "'\n"));
        return None;
    }
    let mut copy = orig.to_vec();
    let mut toresolv: Vec<u8> = copy.clone();
    let mut lastcomp: Option<Vec<u8>> = None;
    // Back over trailing slashes, but not past the first byte.
    let mut end = copy.len() - 1;
    while end > 0 && copy[end] == b'/' {
        end -= 1;
    }
    if copy[end] != b'/' {
        copy.truncate(end + 1);
        match copy.iter().rposition(|&b| b == b'/') {
            None => {
                lastcomp = Some(copy.clone());
                toresolv = b".".to_vec();
            }
            Some(tmp) => {
                lastcomp = Some(copy[tmp + 1..].to_vec());
                toresolv = if tmp == 0 { b"/".to_vec() } else { copy[..tmp].to_vec() };
            }
        }
        if matches!(lastcomp.as_deref(), Some(b".") | Some(b"..")) {
            lastcomp = None;
            toresolv = copy.clone();
        }
    }
    let Some(buf) = sys::realpath(&toresolv) else {
        let e = sys::errno();
        err(&msg!(progname, ": bad mount point ", orig, ": ", sys::strerror(e), "\n"));
        return None;
    };
    Some(match lastcomp {
        None => buf,
        Some(last) => {
            if buf.last() == Some(&b'/') {
                msg!(buf, last)
            } else {
                msg!(buf, "/", last)
            }
        }
    })
}

/// `fuse_mnt_check_fuseblk()`: whether `/proc/filesystems` lists `fuseblk` (or can't be
/// read).
pub fn fuse_mnt_check_fuseblk() -> bool {
    let Some(mut f) = sys::CFile::open(b"/proc/filesystems") else {
        return true;
    };
    while let Some(line) = f.gets(256) {
        if line.windows(8).any(|w| w == b"fuseblk\n") {
            return true;
        }
    }
    false
}
