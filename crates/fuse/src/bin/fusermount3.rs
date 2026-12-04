//! `util/fusermount.c`: mount and unmount FUSE file systems for unprivileged users.
//!
//! Installed setuid root. libfuse runs it with a socket in `_FUSE_COMMFD` (or
//! `--comm-fd`); it opens `/dev/fuse`, checks the mount point and the options against
//! what the caller may do and `/etc/fuse.conf`, mounts, and sends the descriptor back
//! over the socket. `-u` unmounts; `--auto-unmount` (or the `auto_unmount` option)
//! leaves it waiting for the file system process to go away, to unmount after it.

#![cfg_attr(not(test), no_main)]

use std::ffi::c_int;

use fuse::mount_util::{
    PATH_MOUNTED, fuse_mnt_add_mount, fuse_mnt_check_fuseblk, fuse_mnt_remove_mount, fuse_mnt_resolve_path,
};
use fuse::msg;
use fuse::out::{err, out, perror};
use fuse::sys::{self, LongOpt};
use fuse::util::libfuse_strtol;

const FUSE_COMMFD_ENV: &str = "_FUSE_COMMFD";
const FUSE_KERN_DEVICE_ENV: &str = "FUSE_KERN_DEVICE";
const FUSE_DEV: &[u8] = b"/dev/fuse";
/// `FUSE_CONF`, from meson's sysconfdir.
const FUSE_CONF: &str = "/etc/fuse.conf";
/// `PACKAGE_VERSION`.
const PACKAGE_VERSION: &str = "3.18.3";

const S_IFMT: u32 = libc::S_IFMT;

/// The program's state: C's globals.
#[derive(Debug)]
struct Fm {
    progname: Vec<u8>,
    user_allow_other: bool,
    mount_max: c_int,
    auto_unmount: bool,
    oldfsuid: sys::uid_t,
    oldfsgid: sys::gid_t,
}

/// `extract_x_options()`: split a comma-separated option string into the options that
/// don't start with `x-` and those that do, each list comma-separated again.
fn extract_x_options(original: &[u8]) -> Result<(Vec<u8>, Vec<u8>), c_int> {
    let orig_len = original.len() + 1;
    let mut non_x = Vec::new();
    let mut x = Vec::new();
    let mut non_x_len = orig_len;
    let mut x_len = orig_len;
    let pieces: Vec<&[u8]> = original.split(|&b| b == b',').collect();
    let n = pieces.len();
    for (i, opt) in pieces.into_iter().enumerate() {
        // The last piece runs to the terminating NUL, which C counts in its length.
        let opt_len = opt.len() + usize::from(i == n - 1);
        let is_x = opt.starts_with(b"x-");
        let (buf, buf_len) = if is_x { (&mut x, &mut x_len) } else { (&mut non_x, &mut non_x_len) };
        if *buf_len < orig_len {
            buf.push(b',');
            *buf_len -= 1;
        }
        if (*buf_len as isize) - (opt_len as isize) < 0 {
            err(&msg!("extract_x_options: no buf space left in copy, orig='", original, "'\n"));
            return Err(-libc::EIO);
        }
        buf.extend_from_slice(opt);
        *buf_len -= opt_len;
    }
    Ok((non_x, x))
}

impl Fm {
    /// `get_user_name()`.
    fn get_user_name(&self) -> Option<Vec<u8>> {
        let name = sys::getpwuid_name(sys::getuid());
        if name.is_none() {
            err(&msg!(self.progname, ": could not determine username\n"));
        }
        name
    }

    /// `drop_privs()`: file system access as the caller.
    fn drop_privs(&mut self) {
        if sys::getuid() != 0 {
            self.oldfsuid = sys::setfsuid(sys::getuid());
            self.oldfsgid = sys::setfsgid(sys::getgid());
        }
    }

    /// `restore_privs()`.
    fn restore_privs(&self) {
        if sys::getuid() != 0 {
            sys::setfsuid(self.oldfsuid);
            sys::setfsgid(self.oldfsgid);
        }
    }

    /// `lock_umount()`: lock `/etc/mtab.fuselock`, unless `/etc/mtab` is a symlink.
    fn lock_umount(&self) -> c_int {
        if sys::lstat_mode(PATH_MOUNTED).is_some_and(|m| m & S_IFMT == libc::S_IFLNK) {
            return -1;
        }
        let fd = sys::open(b"/etc/mtab.fuselock", libc::O_RDWR | libc::O_CREAT, 0o600);
        if fd == -1 {
            let e = sys::errno();
            err(&msg!(self.progname, ": unable to open fuse lock file: ", sys::strerror(e), "\n"));
            return -1;
        }
        if sys::lockf(fd, libc::F_LOCK) < 0 {
            let e = sys::errno();
            err(&msg!(self.progname, ": error getting lock: ", sys::strerror(e), "\n"));
            sys::close(fd);
            return -1;
        }
        fd
    }

    /// `unlock_umount()`.
    fn unlock_umount(&self, fd: c_int) {
        if fd >= 0 {
            if sys::lockf(fd, libc::F_ULOCK) < 0 {
                let e = sys::errno();
                err(&msg!(self.progname, ": error releasing lock: ", sys::strerror(e), "\n"));
            }
            sys::close(fd);
        }
    }

    /// `may_unmount()`: whether the mount table has a FUSE mount at `mnt` that the
    /// caller mounted (`user=<name>` or `user_id=<uid>` in its options).
    fn may_unmount(&self, mnt: &[u8], quiet: bool) -> c_int {
        let Some(user) = self.get_user_name() else { return -1 };
        let Some(mut fp) = sys::MntFile::open(PATH_MOUNTED) else {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to open /etc/mtab: ", sys::strerror(e), "\n"));
            return -1;
        };
        let uidstr = sys::getuid().to_string().into_bytes();
        let mut found = false;
        while let Some(e) = fp.next_entry() {
            let t = &e.type_[..];
            if e.dir == mnt
                && (t == b"fuse" || t == b"fuseblk" || t.starts_with(b"fuse.") || t.starts_with(b"fuseblk."))
            {
                let o = &e.opts[..];
                // strstr() finds the first occurrence only. QUIRK: and user= must be
                // the last option.
                if let Some(p) = find(o, b"user=")
                    && (p == 0 || o[p - 1] == b',')
                    && o[p + 5..] == user[..]
                {
                    found = true;
                    break;
                }
                // /etc/mtab is a link to /proc/mounts:
                if let Some(p) = find(o, b"user_id=") {
                    let rest = &o[p + 8..];
                    if (p == 0 || o[p - 1] == b',')
                        && rest.starts_with(&uidstr)
                        && matches!(rest.get(uidstr.len()), Some(b',') | None)
                    {
                        found = true;
                        break;
                    }
                }
            }
        }
        drop(fp);
        if !found {
            if !quiet {
                err(&msg!(self.progname, ": entry for ", mnt, " not found in /etc/mtab\n"));
            }
            return -1;
        }
        0
    }

    /// `check_is_mount_child()`: in a new mount namespace, with mounts made private and
    /// the parent directory (the current directory) bound onto `/`, whether a mount of
    /// `type` (any, if `None`) at `/<last>` appears after the bind. Its exit status.
    fn check_is_mount_child(&self, last: &[u8], mnt: &[u8], fstype: Option<&[u8]>) -> c_int {
        let procmounts: &[u8] = b"/proc/mounts";
        if sys::mount(b"", b"/", b"", libc::MS_PRIVATE | libc::MS_REC, None) == -1 {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to mark mounts private: ", sys::strerror(e), "\n"));
            return 1;
        }
        let Some(mut fp) = sys::MntFile::open(procmounts) else {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to open /proc/mounts: ", sys::strerror(e), "\n"));
            return 1;
        };
        let mut count = 0;
        while fp.next_entry().is_some() {
            count += 1;
        }
        drop(fp);
        let Some(mut fp) = sys::MntFile::open(procmounts) else {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to open /proc/mounts: ", sys::strerror(e), "\n"));
            return 1;
        };
        if sys::mount(b".", b"/", b"", libc::MS_BIND | libc::MS_REC, None) == -1 {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to bind parent to /: ", sys::strerror(e), "\n"));
            return 1;
        }
        let mut found = false;
        while let Some(e) = fp.next_entry() {
            if count > 0 {
                count -= 1;
                continue;
            }
            if e.dir.first() == Some(&b'/') && &e.dir[1..] == last && fstype.is_none_or(|t| e.type_ == t) {
                found = true;
                break;
            }
        }
        drop(fp);
        if !found {
            err(&msg!(self.progname, ": ", mnt, " not mounted\n"));
            return 1;
        }
        0
    }

    /// `check_is_mount()`: run [`Fm::check_is_mount_child`] in a clone with a new mount
    /// namespace.
    fn check_is_mount(&self, last: &[u8], mnt: &[u8], fstype: Option<&[u8]>) -> c_int {
        let pid = sys::clone_newns(&mut || self.check_is_mount_child(last, mnt, fstype));
        if pid == -1 {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to clone namespace: ", sys::strerror(e), "\n"));
            return -1;
        }
        let (p, status) = sys::waitpid(pid, libc::__WCLONE);
        if p == -1 {
            let e = sys::errno();
            err(&msg!(self.progname, ": waitpid failed: ", sys::strerror(e), "\n"));
            return -1;
        }
        if !libc::WIFEXITED(status) {
            err(&msg!(self.progname, ": child terminated abnormally (status ", status, ")\n"));
            return -1;
        }
        if libc::WEXITSTATUS(status) != 0 {
            return -1;
        }
        0
    }

    /// `chdir_to_parent()`: change to the mount point's parent and check that it is
    /// still where the path says. The last component, or `None` after a message.
    fn chdir_to_parent(&self, copy: &[u8]) -> Option<Vec<u8>> {
        let tmp = copy.iter().rposition(|&b| b == b'/');
        let Some(tmp) = tmp.filter(|&t| t + 1 < copy.len()) else {
            err(&msg!(self.progname, ": internal error: invalid abs path: <", copy, ">\n"));
            return None;
        };
        let (parent, last): (&[u8], &[u8]) =
            if tmp != 0 { (&copy[..tmp], &copy[tmp + 1..]) } else { (b"/", &copy[1..]) };
        if sys::chdir(parent) == -1 {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to chdir to ", parent, ": ", sys::strerror(e), "\n"));
            return None;
        }
        let Some(buf) = sys::getcwd(65536) else {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to obtain current directory: ", sys::strerror(e), "\n"));
            return None;
        };
        if buf != parent {
            err(&msg!(self.progname, ": mountpoint moved (", parent, " -> ", buf, ")\n"));
            return None;
        }
        Some(last.to_vec())
    }

    /// `unmount_fuse_locked()`.
    fn unmount_fuse_locked(&mut self, mnt: &[u8], quiet: bool, lazy: bool) -> c_int {
        let flags = if lazy { libc::MNT_DETACH } else { 0 } | libc::UMOUNT_NOFOLLOW;
        if sys::getuid() != 0 && self.may_unmount(mnt, quiet) == -1 {
            return -1;
        }
        self.drop_privs();
        let res = match self.chdir_to_parent(mnt) {
            None => {
                self.restore_privs();
                -1
            }
            Some(last) => {
                let res = sys::umount2(&last, flags);
                let e = sys::errno();
                self.restore_privs();
                if res == -1 && !quiet {
                    err(&msg!(self.progname, ": failed to unmount ", mnt, ": ", sys::strerror(e), "\n"));
                }
                res
            }
        };
        if res == -1 {
            return -1;
        }
        if sys::chdir(b"/") == -1 {
            err(&msg!(self.progname, ": failed to chdir to '/'\n"));
            return -1;
        }
        fuse_mnt_remove_mount(&self.progname, mnt)
    }

    /// `unmount_fuse()`. QUIRK: a lock that can't be taken is reported, and the
    /// unmount goes ahead without it.
    fn unmount_fuse(&mut self, mnt: &[u8], quiet: bool, lazy: bool) -> c_int {
        let lock = self.lock_umount();
        let res = self.unmount_fuse_locked(mnt, quiet, lazy);
        self.unlock_umount(lock);
        res
    }

    /// `count_fuse_fs_mtab()`.
    fn count_fuse_fs_mtab(&self) -> c_int {
        let Some(mut fp) = sys::MntFile::open(PATH_MOUNTED) else {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to open /etc/mtab: ", sys::strerror(e), "\n"));
            return -1;
        };
        let mut count = 0;
        while let Some(e) = fp.next_entry() {
            if e.type_ == b"fuse" || e.type_.starts_with(b"fuse.") {
                count += 1;
            }
        }
        count
    }

    /// `count_fuse_fs_ls_mnt()`: count the `fuse` mounts with `listmount()` and
    /// `statmount()`; -1 if they fail.
    fn count_fuse_fs_ls_mnt(&self) -> c_int {
        const SMBUF_SIZE: usize = 1024;
        const MNT_ID_LEN: usize = 128;
        let mut fuse_count = 0;
        let mut last: u64 = 0;
        loop {
            let ids = match sys::listmount(sys::LSMT_ROOT, last, MNT_ID_LEN) {
                Ok(ids) => ids,
                Err(e) => {
                    if e != libc::ENOSYS {
                        err(&msg!(self.progname, ": failed to list mounts: ", sys::strerror(e), "\n"));
                    }
                    return -1;
                }
            };
            for &id in &ids {
                match sys::statmount_fs_type(id, SMBUF_SIZE) {
                    Err(e) if e == libc::ENOENT => continue,
                    Err(e) => {
                        err(&msg!(self.progname, ": failed to stat mount ", id as i64, ": ", sys::strerror(e), "\n"));
                        return -1;
                    }
                    Ok(t) => {
                        if t.as_deref() == Some(b"fuse") {
                            fuse_count += 1;
                        }
                    }
                }
            }
            if ids.len() < MNT_ID_LEN {
                break;
            }
            last = ids[MNT_ID_LEN - 1];
        }
        fuse_count
    }

    /// `count_fuse_fs()`. QUIRK: every user's `fuse` mounts count, `fuseblk` ones don't.
    fn count_fuse_fs(&self) -> c_int {
        let count = self.count_fuse_fs_ls_mnt();
        if count >= 0 { count } else { self.count_fuse_fs_mtab() }
    }

    /// `parse_line()`: one line of `/etc/fuse.conf`, stripped.
    fn parse_line(&mut self, line: &[u8], linenum: c_int) {
        if line == b"user_allow_other" {
            self.user_allow_other = true;
        } else if let Some(tmp) = sys::sscanf_mount_max(line) {
            // QUIRK: sscanf() makes the blanks optional, takes hex and octal, and
            // ignores what follows the number.
            if tmp < -1 {
                err(&msg!(self.progname, ": invalid mount_max = ", tmp, " in ", FUSE_CONF, " at line ", linenum, "\n"));
            } else {
                self.mount_max = tmp;
            }
        } else if !line.is_empty() {
            err(&msg!(self.progname, ": unknown parameter in ", FUSE_CONF, " at line ", linenum, ": '", line, "'\n"));
        }
    }

    /// `read_conf()`: `/etc/fuse.conf`, in lines of up to 255 bytes.
    fn read_conf(&mut self) {
        let Some(mut fp) = sys::CFile::open(FUSE_CONF.as_bytes()) else {
            let e = sys::errno();
            if e != libc::ENOENT {
                let fatal =
                    !matches!(e, libc::EACCES | libc::ELOOP | libc::ENAMETOOLONG | libc::ENOTDIR | libc::EOVERFLOW);
                err(&msg!(self.progname, ": failed to open ", FUSE_CONF, ": ", sys::strerror(e), "\n"));
                if fatal {
                    sys::exit(1);
                }
            }
            return;
        };
        let mut linenum: c_int = 1;
        let mut isnewline = true;
        while let Some(line) = fp.gets(256) {
            // QUIRK: a line that starts with a NUL has strlen() 0, and C looks at the
            // byte before the buffer; it is taken as not a newline here.
            let ends_nl = line.last() == Some(&b'\n');
            if isnewline {
                if ends_nl {
                    let line = strip_line(&line);
                    self.parse_line(&line, linenum);
                } else {
                    isnewline = false;
                }
            } else if ends_nl {
                err(&msg!(self.progname, ": reading ", FUSE_CONF, ": line ", linenum, " too long\n"));
                isnewline = true;
            }
            if isnewline {
                linenum += 1;
            }
        }
        if !isnewline {
            err(&msg!(self.progname, ": reading ", FUSE_CONF, ": missing newline at end of file\n"));
        }
        if fp.error() {
            err(&msg!(self.progname, ": reading ", FUSE_CONF, ": read failed\n"));
            sys::exit(1);
        }
    }

    /// `find_mount_flag()`: the flag an option names and whether it sets it (`Some`), or
    /// `None` if it names none. An unsafe flag is ignored (flag 0) for anyone but root.
    fn find_mount_flag(&self, s: &[u8]) -> Option<(bool, c_int)> {
        for f in MOUNT_FLAGS {
            if f.opt.as_bytes() == s {
                let mut flag = f.flag as c_int;
                if !f.safe && sys::getuid() != 0 {
                    flag = 0;
                    err(&msg!(self.progname, ": unsafe option ", f.opt, " ignored\n"));
                }
                return Some((f.on, flag));
            }
        }
        None
    }

    /// `get_mnt_opts()`: the options for `/etc/mtab`.
    fn get_mnt_opts(&self, flags: c_int, opts: &[u8]) -> Option<Vec<u8>> {
        let mut mnt_opts: Option<Vec<u8>> = None;
        if flags & libc::MS_RDONLY as c_int == 0 {
            add_option(&mut mnt_opts, b"rw");
        }
        for f in MOUNT_FLAGS {
            if f.on && flags & (f.flag as c_int) != 0 {
                add_option(&mut mnt_opts, f.opt.as_bytes());
            }
        }
        add_option(&mut mnt_opts, opts);
        let mut m = mnt_opts.unwrap_or_default();
        // Remove a comma from the end of opts.
        if m.last() == Some(&b',') {
            m.pop();
        }
        if sys::getuid() != 0 {
            let user = self.get_user_name()?;
            let mut o = Some(m);
            add_option(&mut o, b"user=");
            m = o.unwrap_or_default();
            m.extend_from_slice(&user);
        }
        Some(m)
    }

    /// `do_mount()`: parse the options and mount. The source, the type and the options
    /// for `/etc/mtab`, or `None` after a message.
    fn do_mount(&mut self, mnt: &[u8], rootmode: u32, fd: c_int, opts: &[u8], dev: &[u8]) -> Option<MountResult> {
        let mut flags: c_int = (libc::MS_NOSUID | libc::MS_NODEV) as c_int;
        let mut optbuf: Vec<u8> = Vec::with_capacity(opts.len() + 128);
        let mut fsname: Option<Vec<u8>> = None;
        let mut subtype: Option<Vec<u8>> = None;
        let mut blkdev = false;
        let mut s = 0;
        while s < opts.len() {
            let rest = &opts[s..];
            let escape_ok = rest.starts_with(b"fsname=") || rest.starts_with(b"subtype=");
            let mut len = 0;
            while len < rest.len() {
                if escape_ok && rest[len] == b'\\' && len + 1 < rest.len() {
                    len += 1;
                } else if rest[len] == b',' {
                    break;
                }
                len += 1;
            }
            let o = &rest[..len];
            if rest.starts_with(b"fsname=") {
                fsname = Some(get_string_opt(o, 7));
            } else if rest.starts_with(b"subtype=") {
                subtype = Some(get_string_opt(o, 8));
            } else if o == b"blkdev" {
                if sys::getuid() != 0 {
                    err(&msg!(self.progname, ": option blkdev is privileged\n"));
                    return None;
                }
                blkdev = true;
            } else if o == b"auto_unmount" {
                self.auto_unmount = true;
            } else if o != b"nonempty"
                && !rest.starts_with(b"fd=")
                && !rest.starts_with(b"rootmode=")
                && !rest.starts_with(b"user_id=")
                && !rest.starts_with(b"group_id=")
            {
                let mut skip_option = false;
                if o == b"large_read"
                    && let Some((kmaj, kmin)) = sys::uname_release().and_then(|r| sys::sscanf_u_dot_u(&r))
                    && (kmaj > 2 || (kmaj == 2 && kmin > 4))
                {
                    err(&msg!(
                        self.progname,
                        ": note: 'large_read' mount option is deprecated for ",
                        kmaj as i32,
                        ".",
                        kmin as i32,
                        " kernels\n"
                    ));
                    skip_option = true;
                }
                // QUIRK: allow_root passes this check, then is refused below as an
                // unknown option.
                if sys::getuid() != 0 && !self.user_allow_other && (o == b"allow_other" || o == b"allow_root") {
                    err(&msg!(
                        self.progname,
                        ": option ",
                        o,
                        " only allowed if 'user_allow_other' is set in ",
                        FUSE_CONF,
                        "\n"
                    ));
                    return None;
                }
                if !skip_option {
                    if let Some((on, flag)) = self.find_mount_flag(o) {
                        if on {
                            flags |= flag;
                        } else {
                            flags &= !flag;
                        }
                    } else if o == b"default_permissions"
                        || o == b"allow_other"
                        || rest.starts_with(b"max_read=")
                        || rest.starts_with(b"blksize=")
                    {
                        optbuf.extend_from_slice(o);
                        optbuf.push(b',');
                    } else {
                        err(&msg!(self.progname, ": unknown option '", o, "'\n"));
                        sys::exit(1);
                    }
                }
            }
            s += len;
            if s < opts.len() {
                s += 1;
            }
        }
        let mnt_opts = self.get_mnt_opts(flags, &optbuf)?;
        let kept = optbuf.len();
        optbuf.extend_from_slice(
            format!("fd={},rootmode={:o},user_id={},group_id={}", fd, rootmode, sys::getuid(), sys::getgid())
                .as_bytes(),
        );
        let base: &[u8] = if blkdev { b"fuseblk" } else { b"fuse" };
        let mut fstype = match &subtype {
            Some(st) => msg!(base, ".", st),
            None => base.to_vec(),
        };
        let mut source = match (&fsname, &subtype) {
            (Some(f), _) => f.clone(),
            (None, Some(st)) => st.clone(),
            (None, None) => dev.to_vec(),
        };
        let mut res = self.mount_notrunc(&source, mnt, &fstype, flags, &optbuf);
        if res == -1 && sys::errno() == libc::ENODEV && subtype.is_some() {
            // Probably missing subtype support.
            fstype = base.to_vec();
            match &fsname {
                Some(f) => {
                    if !blkdev {
                        source = msg!(subtype.as_deref().unwrap_or_default(), "#", f);
                    }
                }
                None => source = fstype.clone(),
            }
            res = self.mount_notrunc(&source, mnt, &fstype, flags, &optbuf);
        }
        if res == -1 && sys::errno() == libc::EINVAL {
            // It could be an old version not supporting group_id. QUIRK: also after
            // "mount options too long", which sets EINVAL and is printed again.
            optbuf.truncate(kept);
            optbuf.extend_from_slice(format!("fd={},rootmode={:o},user_id={}", fd, rootmode, sys::getuid()).as_bytes());
            res = self.mount_notrunc(&source, mnt, &fstype, flags, &optbuf);
        }
        if res == -1 {
            let e = sys::errno();
            if blkdev && e == libc::ENODEV && !fuse_mnt_check_fuseblk() {
                err(&msg!(self.progname, ": 'fuseblk' support missing\n"));
            } else {
                err(&msg!(self.progname, ": mount failed: ", sys::strerror(e), "\n"));
            }
            return None;
        }
        Some(MountResult { source, fstype, mnt_opts })
    }

    /// `mount_notrunc()`: refuse options the kernel would cut at a page.
    fn mount_notrunc(&self, source: &[u8], target: &[u8], fstype: &[u8], flags: c_int, data: &[u8]) -> c_int {
        if data.len() as i64 > sys::sysconf(libc::_SC_PAGESIZE) - 1 {
            err(&msg!(self.progname, ": mount options too long\n"));
            sys::set_errno(libc::EINVAL);
            return -1;
        }
        sys::mount(source, target, fstype, flags as u32 as libc::c_ulong, Some(data))
    }

    /// `check_perm()`: open the mount point once and check, for anyone but root, that
    /// they may mount on it. The descriptor, the path to mount on (C's `*mntp`) and the
    /// file's mode, or `None` after a message.
    fn check_perm(&self, mnt: &[u8]) -> Option<(c_int, Vec<u8>, u32)> {
        let is_root = sys::getuid() == 0;
        // pin_mountpoint(): resolve the caller's path exactly once.
        let mut open_flags = libc::O_PATH | libc::O_CLOEXEC;
        if !is_root {
            open_flags |= libc::O_NOFOLLOW;
        }
        let mut fd = sys::open(mnt, open_flags, 0);
        if fd == -1 {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to access mountpoint ", mnt, ": ", sys::strerror(e), "\n"));
            return None;
        }
        let Some(st) = sys::fstat(fd) else {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to access mountpoint ", mnt, ": ", sys::strerror(e), "\n"));
            sys::close(fd);
            return None;
        };
        // No permission checking is done for root.
        if is_root {
            return Some((fd, mnt.to_vec(), st.mode));
        }
        let mntp: Vec<u8>;
        let kind = st.mode & S_IFMT;
        if kind == libc::S_IFDIR {
            if sys::fchdir(fd) == -1 {
                let e = sys::errno();
                err(&msg!(self.progname, ": failed to chdir to mountpoint: ", sys::strerror(e), "\n"));
                sys::close(fd);
                return None;
            }
            // The pinned directory is the current directory.
            mntp = b".".to_vec();
            if st.mode & libc::S_ISVTX != 0 && st.uid != sys::getuid() {
                err(&msg!(self.progname, ": mountpoint ", mnt, " not owned by user\n"));
                sys::close(fd);
                return None;
            }
            if sys::access(&mntp, libc::W_OK) == -1 {
                err(&msg!(self.progname, ": user has no write access to mountpoint ", mnt, "\n"));
                sys::close(fd);
                return None;
            }
        } else if kind == libc::S_IFREG {
            // Reopening the pinned inode through its magic link tests write access and
            // gives the descriptor mount(2) is pointed at.
            let procfile = format!("/proc/self/fd/{fd}").into_bytes();
            let wfd = sys::open(&procfile, libc::O_WRONLY, 0);
            if wfd == -1 {
                let e = sys::errno();
                err(&msg!(self.progname, ": failed to open ", mnt, ": ", sys::strerror(e), "\n"));
                sys::close(fd);
                return None;
            }
            sys::close(fd);
            fd = wfd;
            mntp = format!("/proc/self/fd/{fd}").into_bytes();
        } else {
            err(&msg!(self.progname, ": mountpoint ", mnt, " is not a directory or a regular file\n"));
            sys::close(fd);
            return None;
        }
        // Don't permit mounting over anything in procfs (or anything else not on the
        // list).
        let Some(f_type) = sys::statfs_type(&mntp) else {
            let e = sys::errno();
            err(&msg!(self.progname, ": failed to access mountpoint ", mnt, ": ", sys::strerror(e), "\n"));
            sys::close(fd);
            return None;
        };
        if F_TYPE_WHITELIST.contains(&f_type) {
            return Some((fd, mntp, st.mode));
        }
        err(&msg!(self.progname, ": mounting over filesystem type ", hash_010lx(f_type as u64), " is forbidden\n"));
        sys::close(fd);
        None
    }

    /// `open_fuse_device()`, as the caller.
    fn open_fuse_device(&mut self, dev: &[u8]) -> c_int {
        self.drop_privs();
        let fd = sys::open(dev, libc::O_RDWR, 0);
        if fd == -1 {
            let e = sys::errno();
            // ENOENT too, for the udev case.
            if e == libc::ENODEV || e == libc::ENOENT {
                err(&msg!(self.progname, ": fuse device ", dev, " not found. Kernel module not loaded?\n"));
            } else {
                err(&msg!(self.progname, ": failed to open ", dev, ": ", sys::strerror(e), "\n"));
            }
        }
        self.restore_privs();
        fd
    }

    /// `mount_fuse()`: the `/dev/fuse` descriptor of the new mount and its type, or -1.
    fn mount_fuse(&mut self, mnt: &[u8], opts: &[u8]) -> (c_int, Option<Vec<u8>>) {
        let dev = sys::getenv(FUSE_KERN_DEVICE_ENV).unwrap_or_else(|| FUSE_DEV.to_vec());
        let fd = self.open_fuse_device(&dev);
        if fd == -1 {
            return (-1, None);
        }
        self.drop_privs();
        self.read_conf();
        if sys::getuid() != 0 && self.mount_max != -1 {
            let mount_count = self.count_fuse_fs();
            if mount_count >= self.mount_max {
                err(&msg!(
                    self.progname,
                    ": too many FUSE filesystems mounted; mount_max=N can be set in ",
                    FUSE_CONF,
                    "\n"
                ));
                sys::close(fd);
                return (-1, None);
            }
        }
        // Extract any options starting with "x-".
        let Ok((do_mount_opts, x_opts)) = extract_x_options(opts) else {
            sys::close(fd);
            return (-1, None);
        };
        let perm = self.check_perm(mnt);
        self.restore_privs();
        let mut result = None;
        if let Some((mountpoint_fd, real_mnt, mode)) = perm {
            result = self.do_mount(&real_mnt, mode & S_IFMT, fd, &do_mount_opts, &dev);
            sys::close(mountpoint_fd);
        }
        let Some(MountResult { source, fstype, mut mnt_opts }) = result else {
            sys::close(fd);
            return (-1, None);
        };
        if sys::chdir(b"/") == -1 {
            err(&msg!(self.progname, ": failed to chdir to '/'\n"));
            sys::close(fd);
            return (-1, None);
        }
        if sys::geteuid() == 0 {
            if !x_opts.is_empty() {
                // Add back the options starting with "x-".
                if !mnt_opts.is_empty() {
                    mnt_opts.push(b',');
                }
                mnt_opts.extend_from_slice(&x_opts);
            }
            if fuse_mnt_add_mount(&self.progname, &source, mnt, &fstype, &mnt_opts) == -1 {
                // Can't clean up the mount in a non-racy way.
                sys::close(fd);
                return (-1, None);
            }
        }
        (fd, Some(fstype))
    }

    /// `check_ENOTCONN_as_owner()`: whether opening `mnt` as the caller fails with
    /// ENOTCONN or ECONNABORTED (the file system process is gone).
    fn check_enotconn_as_owner(&self, mnt: &[u8]) -> bool {
        let pid = sys::fork();
        if pid == -1 {
            perror("fuse: recheck_ENOTCONN_as_owner can't fork");
            sys::exit_now(libc::EXIT_FAILURE);
        } else if pid == 0 {
            let (uid, gid) = (sys::getuid(), sys::getgid());
            if sys::setresgid(gid) == -1 {
                perror("fuse: can't set resgid");
                sys::exit_now(libc::EXIT_FAILURE);
            }
            if sys::setresuid(uid) == -1 {
                perror("fuse: can't set resuid");
                sys::exit_now(libc::EXIT_FAILURE);
            }
            let fd = sys::open(mnt, libc::O_RDONLY, 0);
            if fd == -1 && matches!(sys::errno(), libc::ENOTCONN | libc::ECONNABORTED) {
                sys::exit_now(libc::EXIT_SUCCESS);
            } else {
                sys::exit_now(libc::EXIT_FAILURE);
            }
        }
        let (res, status) = sys::waitpid(pid, 0);
        if res == -1 {
            perror("fuse: waiting for child failed");
            sys::exit_now(libc::EXIT_FAILURE);
        }
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == libc::EXIT_SUCCESS
    }

    /// `should_auto_unmount()`: the file system process is gone; unmount only if the
    /// mount is still there and its connection is gone too.
    fn should_auto_unmount(&self, mnt: &[u8], fstype: Option<&[u8]>) -> bool {
        let Some(last) = self.chdir_to_parent(mnt) else { return false };
        if self.check_is_mount(&last, mnt, fstype) == -1 {
            return false;
        }
        self.check_enotconn_as_owner(mnt)
    }
}

/// What a successful [`Fm::do_mount`] gives back.
#[derive(Debug)]
struct MountResult {
    source: Vec<u8>,
    fstype: Vec<u8>,
    mnt_opts: Vec<u8>,
}

/// `strstr()`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// `isspace()` in the C locale.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `strip_line()`: cut a comment, and blanks at both ends.
fn strip_line(line: &[u8]) -> Vec<u8> {
    let line = match line.iter().position(|&b| b == b'#') {
        Some(p) => &line[..p],
        None => line,
    };
    let mut end = line.len();
    while end > 0 && is_space(line[end - 1]) {
        end -= 1;
    }
    let line = &line[..end];
    let start = line.iter().position(|&b| !is_space(b)).unwrap_or(line.len());
    line[start..].to_vec()
}

/// A mount flag option.
#[derive(Debug)]
struct MountFlag {
    opt: &'static str,
    flag: libc::c_ulong,
    on: bool,
    safe: bool,
}

const fn mf(opt: &'static str, flag: libc::c_ulong, on: bool, safe: bool) -> MountFlag {
    MountFlag { opt, flag, on, safe }
}

/// `mount_flags[]`.
const MOUNT_FLAGS: &[MountFlag] = &[
    mf("rw", libc::MS_RDONLY, false, true),
    mf("ro", libc::MS_RDONLY, true, true),
    mf("suid", libc::MS_NOSUID, false, false),
    mf("nosuid", libc::MS_NOSUID, true, true),
    mf("dev", libc::MS_NODEV, false, false),
    mf("nodev", libc::MS_NODEV, true, true),
    mf("exec", libc::MS_NOEXEC, false, true),
    mf("noexec", libc::MS_NOEXEC, true, true),
    mf("async", libc::MS_SYNCHRONOUS, false, true),
    mf("sync", libc::MS_SYNCHRONOUS, true, true),
    mf("atime", libc::MS_NOATIME, false, true),
    mf("noatime", libc::MS_NOATIME, true, true),
    mf("diratime", libc::MS_NODIRATIME, false, true),
    mf("nodiratime", libc::MS_NODIRATIME, true, true),
    mf("lazytime", libc::MS_LAZYTIME, true, true),
    mf("nolazytime", libc::MS_LAZYTIME, false, true),
    mf("relatime", libc::MS_RELATIME, true, true),
    mf("norelatime", libc::MS_RELATIME, false, true),
    mf("strictatime", libc::MS_STRICTATIME, true, true),
    mf("nostrictatime", libc::MS_STRICTATIME, false, true),
    mf("dirsync", libc::MS_DIRSYNC, true, true),
    mf("symfollow", MS_NOSYMFOLLOW, false, true),
    mf("nosymfollow", MS_NOSYMFOLLOW, true, true),
];

/// `MS_NOSYMFOLLOW` (glibc 2.34's `<sys/mount.h>`).
const MS_NOSYMFOLLOW: libc::c_ulong = 256;

/// `add_option()`: append `,opt`, or start the list with it.
fn add_option(optsp: &mut Option<Vec<u8>>, opt: &[u8]) {
    match optsp {
        None => *optsp = Some(opt.to_vec()),
        Some(v) => {
            v.push(b',');
            v.extend_from_slice(opt);
        }
    }
}

/// `get_string_opt()`: an option's value after its `name=` prefix (`opt_len` bytes),
/// with backslash escapes removed. QUIRK: a backslash at the end is kept.
fn get_string_opt(s: &[u8], opt_len: usize) -> Vec<u8> {
    let s = &s[opt_len..];
    let mut v = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'\\' && i + 1 < s.len() {
            i += 1;
        }
        v.push(s[i]);
        i += 1;
    }
    v
}

/// `printf("%#010lx", v)`.
fn hash_010lx(v: u64) -> String {
    if v == 0 { format!("{:010}", 0) } else { format!("0x{:08x}", v) }
}

/// The file systems a user may mount over: `f_type_whitelist[]`.
const F_TYPE_WHITELIST: &[i64] = &[
    0x61756673,         // AUFS_SUPER_MAGIC
    0x00000187,         // AUTOFS_SUPER_MAGIC
    0xCA451A4E,         // BCACHEFS_STATFS_MAGIC
    0x9123683E,         // BTRFS_SUPER_MAGIC
    0x00C36400,         // CEPH_SUPER_MAGIC
    0xFF534D42,         // CIFS_MAGIC_NUMBER
    0x0000F15F,         // ECRYPTFS_SUPER_MAGIC
    0x2011BAB0,         // EXFAT_SUPER_MAGIC
    0x0000EF53,         // EXT[234]_SUPER_MAGIC
    0xF2F52010,         // F2FS_SUPER_MAGIC
    0x65735546,         // FUSE_SUPER_MAGIC
    0x01161970,         // GFS2_MAGIC
    0x47504653,         // GPFS_SUPER_MAGIC
    0x0000482b,         // HFSPLUS_SUPER_MAGIC
    0x000072B6,         // JFFS2_SUPER_MAGIC
    0x3153464A,         // JFS_SUPER_MAGIC
    0x0BD00BD0,         // LL_SUPER_MAGIC
    0x00004D44,         // MSDOS_SUPER_MAGIC
    0x0000564C,         // NCP_SUPER_MAGIC
    0x00006969,         // NFS_SUPER_MAGIC
    0x00003434,         // NILFS_SUPER_MAGIC
    0x5346544E,         // NTFS_SB_MAGIC
    0x7366746E,         // NTFS3_SUPER_MAGIC
    0x5346414f,         // OPENAFS_SUPER_MAGIC
    0x794C7630,         // OVERLAYFS_SUPER_MAGIC
    0xAAD7AAEA,         // PANFS_SUPER_MAGIC
    0x52654973,         // REISERFS_SUPER_MAGIC
    0xFE534D42,         // SMB2_SUPER_MAGIC
    0x73717368,         // SQUASHFS_MAGIC
    0x01021994,         // TMPFS_MAGIC
    0x24051905,         // UBIFS_SUPER_MAGIC
    0x18031977,         // WEKAFS_SUPER_MAGIC
    0x736675005346544e, // UFSD
    0x58465342,         // XFS_SB_MAGIC
    0x2FC12FC1,         // ZFS_SUPER_MAGIC
    0x858458f6,         // RAMFS_MAGIC
];

/// `usage()`. QUIRK: exits 1, also for `-h`.
fn usage(progname: &[u8]) -> ! {
    out(&msg!(
        progname,
        ": [options] mountpoint\n",
        "Options:\n",
        " -h\t\t    print help\n",
        " -V\t\t    print version\n",
        " -o opt[,opt...]    mount options\n",
        " -u\t\t    unmount\n",
        " -q\t\t    quiet\n",
        " -z\t\t    lazy unmount\n"
    ));
    sys::exit(1);
}

/// `show_version()`.
fn show_version() -> ! {
    out(&msg!("fusermount3 version: ", PACKAGE_VERSION, "\n"));
    sys::exit(0);
}

/// `close_range_loop()`.
fn close_range_loop(min_fd: c_int, max_fd: c_int, cfd: c_int) {
    for fd in min_fd..=max_fd {
        if fd != cfd {
            sys::close(fd);
        }
    }
}

/// `close_inherited_fds()`: close everything but the standard descriptors and the
/// socket, and point the standard descriptors at `/dev/null`. 0, or a negative errno.
fn close_inherited_fds(cfd: c_int) -> c_int {
    // We can't even report an error. QUIRK: so the program exits 1 silently.
    if cfd <= 2 {
        return -libc::EINVAL;
    }
    let mut rc: c_int;
    if cfd < 4 {
        close_range_loop(3, cfd - 1, cfd);
        rc = 0;
    } else {
        rc = sys::close_range(3, (cfd - 1) as u32, 0);
    }
    if rc >= 0 {
        // Close the high range.
        rc = sys::close_range((cfd + 1) as u32, !0u32, 0);
    }
    if rc < 0 {
        let max_fd = sys::sysconf(libc::_SC_OPEN_MAX) as c_int - 1;
        close_range_loop(3, max_fd, cfd);
    }
    let nullfd = sys::open(b"/dev/null", libc::O_RDWR, 0);
    if nullfd < 0 {
        let e = sys::errno();
        perror("fusermount: cannot open /dev/null");
        return -e;
    }
    // Redirect stdin, stdout, stderr to /dev/null.
    sys::dup2(nullfd, 0);
    sys::dup2(nullfd, 1);
    sys::dup2(nullfd, 2);
    if nullfd > 2 {
        sys::close(nullfd);
    }
    0
}

fuse::c_main!(main);

fn main() {
    let argv = sys::args();
    let progname = argv.first().cloned().unwrap_or_else(|| b"fusermount".to_vec());
    let mut fm =
        Fm { progname, user_allow_other: false, mount_max: 1000, auto_unmount: false, oldfsuid: 0, oldfsgid: 0 };
    let mut unmount = false;
    let mut lazy = false;
    let mut quiet = false;
    let mut commfd: Option<Vec<u8>> = None;
    let mut opts: Vec<u8> = Vec::new();
    let mut setup_auto_unmount_only = false;

    let long = [
        LongOpt { name: "unmount", has_arg: false, val: b'u' },
        LongOpt { name: "lazy", has_arg: false, val: b'z' },
        LongOpt { name: "quiet", has_arg: false, val: b'q' },
        LongOpt { name: "help", has_arg: false, val: b'h' },
        LongOpt { name: "version", has_arg: false, val: b'V' },
        LongOpt { name: "options", has_arg: true, val: b'o' },
        // auto-unmount and comm-fd have no short versions: they're for libfuse.
        LongOpt { name: "auto-unmount", has_arg: false, val: b'U' },
        LongOpt { name: "comm-fd", has_arg: true, val: b'c' },
    ];
    let mut g = sys::Getopt::new(&argv, "hVo:uzq", &long);
    while let Some((ch, arg)) = g.next() {
        match u8::try_from(ch).unwrap_or(0) {
            b'h' => usage(&fm.progname),
            b'V' => show_version(),
            b'o' => opts = arg.unwrap_or_default(),
            b'u' => unmount = true,
            b'U' => {
                unmount = true;
                fm.auto_unmount = true;
                setup_auto_unmount_only = true;
            }
            b'c' => commfd = arg,
            b'z' => lazy = true,
            b'q' => quiet = true,
            _ => sys::exit(1),
        }
    }
    let progname = fm.progname.clone();
    if lazy && !unmount {
        err(&msg!(progname, ": -z can only be used with -u\n"));
        sys::exit(1);
    }
    let optind = g.optind();
    if optind >= argv.len() {
        err(&msg!(progname, ": missing mountpoint argument\n"));
        sys::exit(1);
    } else if argv.len() > optind + 1 {
        err(&msg!(progname, ": extra arguments after the mountpoint\n"));
        sys::exit(1);
    }
    let origmnt = g.arg(optind);

    fm.drop_privs();
    let mnt = fuse_mnt_resolve_path(&progname, &origmnt);
    if mnt.is_some() && sys::chdir(b"/") == -1 {
        err(&msg!(progname, ": failed to chdir to '/'\n"));
        sys::exit(1);
    }
    fm.restore_privs();
    let Some(mnt) = mnt else { sys::exit(1) };

    sys::umask(0o033);
    let mut fstype: Option<Vec<u8>> = None;
    let mut cfd: c_int = -1;
    let do_wait = if !setup_auto_unmount_only && unmount {
        false
    } else {
        let commfd = commfd.or_else(|| sys::getenv(FUSE_COMMFD_ENV));
        let Some(commfd) = commfd else {
            err(&msg!(progname, ": old style mounting not supported\n"));
            sys::exit(1);
        };
        let lcfd = match libfuse_strtol(&commfd) {
            Ok(v) => v,
            Err(_) => {
                err(&msg!(progname, ": invalid _FUSE_COMMFD: ", commfd, "\n"));
                sys::exit(1);
            }
        };
        // QUIRK: strtol() accepts leading blanks and a sign, and the long is passed to
        // functions that take an int, and truncated.
        cfd = lcfd as c_int;
        match sys::fstat(cfd) {
            None => {
                let e = sys::errno();
                err(&msg!(progname, ": fstat of comm fd ", lcfd, " failed: ", sys::strerror(e), "\n"));
                sys::exit(1);
            }
            Some(st) if st.mode & S_IFMT != libc::S_IFSOCK => {
                err(&msg!(progname, ": file descriptor ", lcfd, " is not a socket, can't send fuse fd\n"));
                sys::exit(1);
            }
            Some(_) => {}
        }
        if !setup_auto_unmount_only {
            let (fd, t) = fm.mount_fuse(&mnt, &opts);
            if fd == -1 {
                sys::exit(1);
            }
            fstype = t;
            // QUIRK: if the other end is gone, sendmsg() raises SIGPIPE and the
            // program dies here, with the mount in place.
            if sys::send_fd(cfd, fd) != 1 {
                perror("sending file descriptor");
                fm.unmount_fuse(&mnt, true, true); // lazy umount
                sys::exit(1);
            }
            sys::close(fd);
            if !fm.auto_unmount {
                sys::exit(0);
            }
        }
        true
    };

    if do_wait {
        // Become a daemon and wait for the parent to exit or die, that is for the
        // control socket to be closed. Not daemon(): it forks and changes the
        // descriptors.
        if close_inherited_fds(cfd) < 0 {
            sys::exit(libc::EXIT_FAILURE);
        }
        sys::setsid();
        if sys::chdir(b"/") == -1 {
            err(&msg!(progname, ": failed to chdir to '/'\n"));
            sys::exit(1);
        }
        sys::sigprocmask_noold(libc::SIG_BLOCK, &sys::SigSet::full());
        lazy = true;
        quiet = true;
        loop {
            let n = sys::recv16(cfd);
            if n == 0 {
                break;
            }
            if n < 0 {
                if sys::errno() == libc::EINTR {
                    continue;
                }
                break;
            }
        }
        if !fm.should_auto_unmount(&mnt, fstype.as_deref()) {
            sys::exit(0);
        }
    }

    // do_unmount:
    // QUIRK: root's unmount isn't limited to FUSE mounts.
    let res = if sys::geteuid() == 0 {
        fm.unmount_fuse(&mnt, quiet, lazy)
    } else {
        let flags = if lazy { libc::MNT_DETACH } else { 0 } | libc::UMOUNT_NOFOLLOW;
        let res = sys::umount2(&mnt, flags);
        if res == -1 && !quiet {
            let e = sys::errno();
            err(&msg!(progname, ": failed to unmount ", mnt, ": ", sys::strerror(e), "\n"));
        }
        res
    };
    if res == -1 {
        sys::exit(1);
    }
    sys::exit(0);
}
