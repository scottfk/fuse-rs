//! `mount.fuse3`: `util/mount.fuse.c` from fuse 3.18.3, the helper `mount(8)` runs for
//! file systems of type `fuse` and `fuse.<type>`. It turns `mount`'s arguments into a
//! command line for the file system program and runs it through `/bin/sh -c`;
//! `setuid=<user>` runs it as that user, and `drop_privileges` opens and mounts
//! `/dev/fuse` itself (through libfuse's `fuse_open_channel()`, as C does) and runs the
//! program with no capabilities, on `/dev/fd/<n>`.
//!
//! Installed as `mount.fuse3`; `mount.fuse.<type>` and `mount.fuseblk.<type>` take the
//! type from their name.

#![cfg_attr(not(test), no_main)]

use fuse::msg;
use fuse::out::err;
use fuse::sys;
use std::ffi::{c_char, c_int};

fuse::c_main!(main);

#[link(name = "fuse3")]
unsafe extern "C" {
    /// libfuse's `fuse_open_channel()` (`FUSE_3.3`): open `/dev/fuse` and mount it
    /// with `options`; the descriptor, or -1 after reporting why.
    fn fuse_open_channel(mountpoint: *const c_char, options: *const c_char) -> c_int;
}

const CAP_SETPCAP: u32 = 8;
const CAP_SYS_ADMIN: u32 = 21;

/// `add_arg()`: append `opt` to the command, in single quotes (a quote in it becomes
/// `'\''`), after a space unless the command is empty.
fn add_arg(cmd: &mut Option<Vec<u8>>, opt: &[u8]) {
    let c = match cmd {
        Some(c) => {
            c.push(b' ');
            c
        }
        None => cmd.insert(Vec::new()),
    };
    c.push(b'\'');
    for &b in opt {
        if b == b'\'' {
            c.extend_from_slice(b"'\\''");
        } else {
            c.push(b);
        }
    }
    c.push(b'\'');
}

/// `add_option()`: append `opt` to a comma-separated list (a list that's empty so far
/// gets no comma).
fn add_option(opt: &[u8], options: &mut Option<Vec<u8>>) {
    let o = options.get_or_insert_with(Vec::new);
    if !o.is_empty() {
        o.push(b',');
    }
    o.extend_from_slice(opt);
}

struct Mf {
    progname: Vec<u8>,
}

impl Mf {
    fn fail(&self, m: &[u8]) -> ! {
        err(&msg!(self.progname, ": ", m, "\n"));
        sys::exit(1);
    }

    fn fail_errno(&self, what: &str, e: c_int) -> ! {
        err(&msg!(self.progname, ": ", what, sys::strerror(e), "\n"));
        sys::exit(1);
    }

    /// `prepare_fuse_fd()`: mount through libfuse, and leave the descriptor open
    /// across exec.
    fn prepare_fuse_fd(&self, mountpoint: &[u8], subtype: &[u8], options: &[u8]) -> c_int {
        let mut copy = Some(msg!("subtype=", subtype));
        add_option(options, &mut copy);
        let mp = sys::cstring(mountpoint);
        let opts = sys::cstring(&copy.unwrap());
        // SAFETY: two valid C strings; libfuse doesn't keep them.
        let fuse_fd = unsafe { fuse_open_channel(mp.as_ptr(), opts.as_ptr()) };
        if fuse_fd == -1 {
            sys::exit(1);
        }
        let flags = sys::fcntl_getfd(fuse_fd);
        if flags == -1 || sys::fcntl_setfd(fuse_fd, flags & !libc::FD_CLOEXEC) == -1 {
            self.fail_errno("Failed to clear CLOEXEC: ", sys::errno());
        }
        fuse_fd
    }

    /// `get_capabilities()`: the effective set.
    fn get_capabilities(&self) -> u64 {
        sys::capget_effective().unwrap_or_else(|e| self.fail_errno("Failed to get capabilities: ", e))
    }

    /// `set_capabilities()`: the effective and permitted sets.
    fn set_capabilities(&self, caps: u64) {
        if let Err(e) = sys::capset(caps) {
            self.fail_errno("Failed to set capabilities: ", e);
        }
    }

    /// `drop_and_lock_capabilities()`.
    fn drop_and_lock_capabilities(&self) {
        let bits = libc::SECBIT_KEEP_CAPS_LOCKED
            | libc::SECBIT_NO_SETUID_FIXUP
            | libc::SECBIT_NO_SETUID_FIXUP_LOCKED
            | libc::SECBIT_NOROOT
            | libc::SECBIT_NOROOT_LOCKED;
        if sys::prctl2(libc::PR_SET_SECUREBITS, bits as libc::c_ulong) == -1 {
            // QUIRK: no colon after "securebits".
            self.fail_errno("Failed to set securebits ", sys::errno());
        }
        // Clear the capability bounding set.
        let mut cap: u32 = 0;
        loop {
            let status = sys::prctl2(libc::PR_CAPBSET_READ, libc::c_ulong::from(cap));
            if status == 0 {
                cap += 1;
                continue;
            }
            if status == -1 && sys::errno() == libc::EINVAL {
                break;
            }
            if status != 1 {
                let e = sys::errno();
                err(&msg!(self.progname, ": Failed to get capability ", cap, ": ", sys::strerror(e), "\n"));
                sys::exit(1);
            }
            if sys::prctl2(libc::PR_CAPBSET_DROP, libc::c_ulong::from(cap)) == -1 {
                let e = sys::errno();
                err(&msg!(self.progname, ": Failed to drop capability ", cap, ": ", sys::strerror(e), "\n"));
            }
            cap += 1;
        }
        self.set_capabilities(0);
        if sys::prctl5(libc::PR_SET_NO_NEW_PRIVS, 1) == -1 {
            self.fail_errno("Failed to set no_new_privs: ", sys::errno());
        }
    }
}

fn main() {
    let argv = sys::args();
    let argc = argv.len();
    let mf = Mf { progname: argv[0].clone() };
    let basename = match argv[0].iter().rposition(|&b| b == b'/') {
        Some(p) => &argv[0][p + 1..],
        None => &argv[0][..],
    };
    let mut type_: Option<Vec<u8>> = None;
    if let Some(t) = basename.strip_prefix(b"mount.fuse.") {
        type_ = Some(t.to_vec());
    }
    if let Some(t) = basename.strip_prefix(b"mount.fuseblk.") {
        type_ = Some(t.to_vec());
    }
    if type_.as_ref().is_some_and(|t| t.is_empty()) {
        type_ = None;
    }

    if argc < 3 {
        let what: &str = if type_.is_some() { "source" } else { "type#[source]" };
        err(&msg!("usage: ", mf.progname, " ", what, " destination [-t type] [-o opt[,opts...]]\n"));
        sys::exit(1);
    }

    let mut source: Option<Vec<u8>> = Some(argv[1].clone()).filter(|s| !s.is_empty());
    let mut mountpoint = argv[2].clone();
    let mut options: Option<Vec<u8>> = None;
    let mut setuid_name: Option<Vec<u8>> = None;
    let mut dev = true;
    let mut suid = true;
    let mut pass_fuse_fd = false;
    let mut drop_privileges = false;

    let mut i = 3;
    while i < argc {
        if argv[i] == b"-v" {
        } else if argv[i] == b"-t" {
            i += 1;
            if i == argc {
                mf.fail(b"missing argument to option '-t'");
            }
            let t = &argv[i];
            let t = t.strip_prefix(b"fuse.").or_else(|| t.strip_prefix(b"fuseblk.")).unwrap_or(t);
            if t.is_empty() {
                mf.fail(b"empty type given as argument to option '-t'");
            }
            type_ = Some(t.to_vec());
        } else if argv[i] == b"-o" {
            i += 1;
            if i == argc {
                // QUIRK: silently; so are unknown arguments.
                break;
            }
            // QUIRK: strtok() skips empty options, so the "" in the list never matches.
            for opt in argv[i].split(|&b| b == b',').filter(|o| !o.is_empty()) {
                const IGNORE: [&[u8]; 8] =
                    [b"", b"user", b"nofail", b"nouser", b"users", b"auto", b"noauto", b"_netdev"];
                let mut ignore = false;
                if let Some(name) = opt.strip_prefix(b"setuid=") {
                    setuid_name = Some(name.to_vec());
                    ignore = true;
                } else if opt == b"drop_privileges" {
                    pass_fuse_fd = true;
                    drop_privileges = true;
                    ignore = true;
                }
                if IGNORE.contains(&opt) {
                    ignore = true;
                }
                if !ignore {
                    if opt == b"nodev" {
                        dev = false;
                    } else if opt == b"nosuid" {
                        suid = false;
                    }
                    add_option(opt, &mut options);
                }
            }
        }
        i += 1;
    }

    if drop_privileges {
        let required = (1u64 << CAP_SETPCAP) | (1u64 << CAP_SYS_ADMIN);
        if mf.get_capabilities() & required != required {
            err(&msg!(
                mf.progname,
                ": drop_privileges was requested, which launches the FUSE file system fully unprivileged. In order to do so ",
                mf.progname,
                " must be run with privileges, please invoke with CAP_SYS_ADMIN and CAP_SETPCAP (e.g. as root).\n"
            ));
            sys::exit(1);
        }
    }

    // QUIRK: even if they're there already.
    if dev {
        add_option(b"dev", &mut options);
    }
    if suid {
        add_option(b"suid", &mut options);
    }

    let type_ = match type_ {
        Some(t) => t,
        None => match source.take() {
            Some(s) => {
                // type#source. QUIRK: without a '#', the whole of it is the type and
                // there's no source.
                let (t, rest) = match s.iter().position(|&b| b == b'#') {
                    Some(p) => (s[..p].to_vec(), Some(s[p + 1..].to_vec())),
                    None => (s.clone(), None),
                };
                if t.is_empty() {
                    mf.fail(b"empty filesystem type");
                }
                source = rest;
                t
            }
            None => mf.fail(b"empty source"),
        },
    };

    if let Some(name) = setuid_name.as_ref().filter(|n| !n.is_empty()) {
        if drop_privileges {
            // Keep CAP_SETPCAP across setuid(), to drop everything before exec().
            let bits = libc::SECBIT_KEEP_CAPS | libc::SECBIT_NO_SETUID_FIXUP;
            if sys::prctl2(libc::PR_SET_SECUREBITS, bits as libc::c_ulong) == -1 {
                mf.fail_errno("Failed to set securebits ", sys::errno());
            }
        }
        let ok = match sys::getpwnam_ids(name) {
            Some((uid, gid)) => sys::setgid(gid) != -1 && sys::setuid(uid) != -1,
            None => false,
        };
        if !ok {
            // QUIRK: for an unknown user, errno is whatever getpwnam() left (0).
            let e = sys::errno();
            err(&msg!(mf.progname, ": Failed to setuid to ", name, ": ", sys::strerror(e), "\n"));
            sys::exit(1);
        }
    } else if sys::getenv("HOME").is_none() {
        // QUIRK: only without setuid=.
        // Hack to make file systems work in the boot environment.
        sys::setenv("HOME", "/root", false);
    }

    let mut fuse_fd: c_int = 0;
    if pass_fuse_fd {
        // `options` has at least "dev" or "nodev" in it by now.
        fuse_fd = mf.prepare_fuse_fd(&mountpoint, &type_, options.as_deref().unwrap_or_default());
        // snprintf(buf, 20, "/dev/fd/%u", fuse_fd)
        mountpoint = msg!("/dev/fd/", fuse_fd as u32);
        mountpoint.truncate(19);
    }

    if drop_privileges {
        mf.drop_and_lock_capabilities();
    }

    let mut command: Option<Vec<u8>> = None;
    add_arg(&mut command, &type_);
    if let Some(s) = &source {
        add_arg(&mut command, s);
    }
    add_arg(&mut command, &mountpoint);
    if let Some(o) = &options {
        add_arg(&mut command, b"-o");
        add_arg(&mut command, o);
    }

    sys::execl(b"/bin/sh", &[b"/bin/sh", b"-c", &command.unwrap_or_default()]);
    let e = sys::errno();
    err(&msg!(mf.progname, ": failed to execute /bin/sh: ", sys::strerror(e), "\n"));
    if pass_fuse_fd {
        sys::close(fuse_fd);
    }
    sys::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        let mut c = None;
        add_arg(&mut c, b"a'b");
        add_arg(&mut c, b"");
        assert_eq!(c.unwrap(), b"'a'\\''b' ''");
    }
}
