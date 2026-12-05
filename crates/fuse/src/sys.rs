//! Every call into C: glibc's functions where upstream calls them (so the program
//! makes the same system calls in the same order), and the system calls glibc has no
//! wrapper for. Safe wrappers over byte strings; `unsafe` is confined to this module.

use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};

pub use libc::{gid_t, mode_t, pid_t, uid_t};

/// A byte string as a C string, cut at the first NUL (as C sees it).
pub fn cstring(s: &[u8]) -> CString {
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    CString::new(&s[..end]).expect("no NUL before end")
}

/// The bytes of a C string, or `None` for a null pointer.
///
/// # Safety
///
/// `p` is null or points to a NUL-terminated string.
unsafe fn bytes(p: *const c_char) -> Option<Vec<u8>> {
    if p.is_null() {
        None
    } else {
        // SAFETY: per the contract.
        Some(unsafe { CStr::from_ptr(p) }.to_bytes().to_vec())
    }
}

// --- errno ---

pub fn errno() -> c_int {
    // SAFETY: __errno_location always returns a valid thread-local pointer.
    unsafe { *libc::__errno_location() }
}

pub fn set_errno(e: c_int) {
    // SAFETY: as above.
    unsafe { *libc::__errno_location() = e };
}

/// `strerror(e)`.
pub fn strerror(e: c_int) -> Vec<u8> {
    // SAFETY: strerror returns a valid string (a static or thread-local buffer), copied
    // before anything else can call it.
    unsafe { bytes(libc::strerror(e)) }.unwrap_or_default()
}

// --- Output ---

/// `write(fd, s)` once, as glibc's unbuffered `stderr` does for a short message.
/// Errors are ignored, as C ignores `fprintf()`'s.
pub fn write_fd(fd: c_int, s: &[u8]) {
    let e = errno();
    // SAFETY: s is a valid buffer of s.len() bytes.
    unsafe { libc::write(fd, s.as_ptr().cast(), s.len()) };
    set_errno(e);
}

unsafe extern "C" {
    static mut stdout: *mut libc::FILE;
    static mut stderr: *mut libc::FILE;
}

/// `fwrite(s, 1, len, stdout)`: through glibc's buffered `stdout`, flushed by `exit()`.
pub fn fwrite_stdout(s: &[u8]) {
    // SAFETY: stdout is glibc's stream; s is a valid buffer.
    unsafe { libc::fwrite(s.as_ptr().cast(), 1, s.len(), stdout) };
}

/// `fwrite(s, 1, len, stderr)`: through glibc's unbuffered `stderr`. errno is kept.
pub fn fwrite_stderr(s: &[u8]) {
    let e = errno();
    // SAFETY: stderr is glibc's stream; s is a valid buffer.
    unsafe { libc::fwrite(s.as_ptr().cast(), 1, s.len(), stderr) };
    set_errno(e);
}

/// glibc's `perror(s)`.
pub fn perror(s: &str) {
    let c = cstring(s.as_bytes());
    // SAFETY: c is a valid C string.
    unsafe { libc::perror(c.as_ptr()) };
}

/// `exit(code)`: glibc's exit, which runs the atexit handlers and flushes its streams.
pub fn exit(code: c_int) -> ! {
    // SAFETY: no preconditions.
    unsafe { libc::exit(code) }
}

/// `_exit(code)`.
pub fn exit_now(code: c_int) -> ! {
    // SAFETY: no preconditions.
    unsafe { libc::_exit(code) }
}

// --- Environment and arguments ---

/// `getenv(name)`.
pub fn getenv(name: &str) -> Option<Vec<u8>> {
    let n = cstring(name.as_bytes());
    // SAFETY: n is a valid C string; getenv's result is a NUL-terminated string in the
    // environment, copied at once.
    unsafe { bytes(libc::getenv(n.as_ptr())) }
}

/// The program's arguments.
pub fn args() -> Vec<Vec<u8>> {
    use std::os::unix::ffi::OsStringExt;
    std::env::args_os().map(|a| a.into_vec()).collect()
}

// --- Ids ---

pub fn getuid() -> uid_t {
    // SAFETY: no preconditions.
    unsafe { libc::getuid() }
}

pub fn geteuid() -> uid_t {
    // SAFETY: no preconditions.
    unsafe { libc::geteuid() }
}

pub fn getgid() -> gid_t {
    // SAFETY: no preconditions.
    unsafe { libc::getgid() }
}

/// `setfsuid(uid)`: the previous fsuid.
pub fn setfsuid(uid: uid_t) -> uid_t {
    // SAFETY: no preconditions.
    unsafe { libc::setfsuid(uid) as uid_t }
}

/// `setfsgid(gid)`: the previous fsgid.
pub fn setfsgid(gid: gid_t) -> gid_t {
    // SAFETY: no preconditions.
    unsafe { libc::setfsgid(gid) as gid_t }
}

/// `setreuid(ruid, -1)`.
pub fn setreuid_real(ruid: uid_t) -> c_int {
    // SAFETY: no preconditions.
    unsafe { libc::setreuid(ruid, uid_t::MAX) }
}

pub fn setuid(uid: uid_t) -> c_int {
    // SAFETY: no preconditions.
    unsafe { libc::setuid(uid) }
}

pub fn setresuid(uid: uid_t) -> c_int {
    // SAFETY: no preconditions.
    unsafe { libc::setresuid(uid, uid, uid) }
}

pub fn setresgid(gid: gid_t) -> c_int {
    // SAFETY: no preconditions.
    unsafe { libc::setresgid(gid, gid, gid) }
}

pub fn setsid() -> pid_t {
    // SAFETY: no preconditions.
    unsafe { libc::setsid() }
}

/// `getpwuid(uid)->pw_name`, if there is an entry with a name.
pub fn getpwuid_name(uid: uid_t) -> Option<Vec<u8>> {
    // SAFETY: getpwuid returns null or a pointer to a static entry, read at once.
    unsafe {
        let pw = libc::getpwuid(uid);
        if pw.is_null() { None } else { bytes((*pw).pw_name) }
    }
}

/// `getpwnam(name)`: the entry's uid and gid, or `None` (with errno as glibc left it).
pub fn getpwnam_ids(name: &[u8]) -> Option<(uid_t, gid_t)> {
    let n = cstring(name);
    // SAFETY: n is a valid C string; getpwnam returns null or a pointer to a static
    // entry, read at once.
    unsafe {
        let pw = libc::getpwnam(n.as_ptr());
        if pw.is_null() { None } else { Some(((*pw).pw_uid, (*pw).pw_gid)) }
    }
}

pub fn setgid(gid: gid_t) -> c_int {
    // SAFETY: no preconditions.
    unsafe { libc::setgid(gid) }
}

/// `setenv(name, value, overwrite)`.
pub fn setenv(name: &str, value: &str, overwrite: bool) -> c_int {
    let n = cstring(name.as_bytes());
    let v = cstring(value.as_bytes());
    // SAFETY: valid C strings; the program has a single thread.
    unsafe { libc::setenv(n.as_ptr(), v.as_ptr(), c_int::from(overwrite)) }
}

// --- Capabilities ---

/// `prctl(option, arg2)`, as C calls it with two arguments.
pub fn prctl2(option: c_int, arg2: c_ulong) -> c_int {
    // SAFETY: the options used take integer arguments only.
    unsafe { libc::prctl(option, arg2) }
}

/// `prctl(option, arg2, 0, 0, 0)`.
pub fn prctl5(option: c_int, arg2: c_ulong) -> c_int {
    // SAFETY: the options used take integer arguments only.
    unsafe { libc::prctl(option, arg2, 0 as c_ulong, 0 as c_ulong, 0 as c_ulong) }
}

#[repr(C)]
struct CapHeader {
    version: u32,
    pid: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CapData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;

/// `syscall(SYS_capget, ...)` for this process: the effective set, or `Err(errno)`.
pub fn capget_effective() -> Result<u64, c_int> {
    let mut header = CapHeader { version: LINUX_CAPABILITY_VERSION_3, pid: 0 };
    let mut data = [CapData::default(); 2];
    // SAFETY: header and data are what capget(2) takes for version 3.
    if unsafe { libc::syscall(libc::SYS_capget, &mut header, data.as_mut_ptr()) } == -1 {
        return Err(errno());
    }
    Ok(u64::from(data[0].effective) | (u64::from(data[1].effective) << 32))
}

/// `syscall(SYS_capset, ...)`: the effective and permitted sets to `caps`, the
/// inheritable set empty; `Err(errno)` on failure.
pub fn capset(caps: u64) -> Result<(), c_int> {
    let mut header = CapHeader { version: LINUX_CAPABILITY_VERSION_3, pid: 0 };
    let mut data = [CapData::default(); 2];
    data[0].effective = caps as u32;
    data[0].permitted = caps as u32;
    data[1].effective = (caps >> 32) as u32;
    data[1].permitted = (caps >> 32) as u32;
    // SAFETY: header and data are what capset(2) takes for version 3.
    if unsafe { libc::syscall(libc::SYS_capset, &mut header, data.as_ptr()) } == -1 {
        return Err(errno());
    }
    Ok(())
}

/// `fcntl(fd, F_GETFD)`.
pub fn fcntl_getfd(fd: c_int) -> c_int {
    // SAFETY: no preconditions.
    unsafe { libc::fcntl(fd, libc::F_GETFD) }
}

/// `fcntl(fd, F_SETFD, flags)`.
pub fn fcntl_setfd(fd: c_int, flags: c_int) -> c_int {
    // SAFETY: no preconditions.
    unsafe { libc::fcntl(fd, libc::F_SETFD, flags) }
}

// --- Files and directories ---

pub fn umask(mask: mode_t) -> mode_t {
    // SAFETY: no preconditions.
    unsafe { libc::umask(mask) }
}

/// `chdir(path)`: 0, or -1 with errno set.
pub fn chdir(path: &[u8]) -> c_int {
    let p = cstring(path);
    // SAFETY: p is a valid C string.
    unsafe { libc::chdir(p.as_ptr()) }
}

pub fn fchdir(fd: c_int) -> c_int {
    // SAFETY: no memory is passed.
    unsafe { libc::fchdir(fd) }
}

/// `getcwd(buf, size)` into a buffer of `size` bytes: `None` (errno set) if it fails.
pub fn getcwd(size: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; size];
    // SAFETY: buf has size bytes; on success getcwd writes a NUL-terminated string.
    unsafe { if libc::getcwd(buf.as_mut_ptr().cast(), size).is_null() { None } else { bytes(buf.as_ptr().cast()) } }
}

/// `access(path, mode)`.
pub fn access(path: &[u8], mode: c_int) -> c_int {
    let p = cstring(path);
    // SAFETY: p is a valid C string.
    unsafe { libc::access(p.as_ptr(), mode) }
}

/// `lstat(path)`: the mode, or `None` with errno set.
pub fn lstat_mode(path: &[u8]) -> Option<mode_t> {
    let p = cstring(path);
    // SAFETY: st is written by lstat; p is a valid C string.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::lstat(p.as_ptr(), &mut st) == 0 { Some(st.st_mode) } else { None }
    }
}

/// What `fstat()` says, the fields the programs look at.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stat {
    pub mode: mode_t,
    pub uid: uid_t,
}

/// `fstat(fd)`: `None` with errno set if it fails.
pub fn fstat(fd: c_int) -> Option<Stat> {
    // SAFETY: st is written by fstat.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::fstat(fd, &mut st) == 0 { Some(Stat { mode: st.st_mode, uid: st.st_uid }) } else { None }
    }
}

/// `statfs(path)->f_type`: `None` with errno set if it fails.
pub fn statfs_type(path: &[u8]) -> Option<i64> {
    let p = cstring(path);
    // SAFETY: buf is written by statfs; p is a valid C string.
    unsafe {
        let mut buf: libc::statfs = std::mem::zeroed();
        if libc::statfs(p.as_ptr(), &mut buf) == 0 { Some(buf.f_type as i64) } else { None }
    }
}

/// `open(path, flags, mode)`: the descriptor, or -1 with errno set.
pub fn open(path: &[u8], flags: c_int, mode: mode_t) -> c_int {
    let p = cstring(path);
    // SAFETY: p is a valid C string; the mode is passed as open's variadic argument.
    unsafe { libc::open(p.as_ptr(), flags, mode as c_uint) }
}

pub fn close(fd: c_int) -> c_int {
    // SAFETY: closing a descriptor number; no memory is involved.
    unsafe { libc::close(fd) }
}

pub fn dup2(fd: c_int, to: c_int) -> c_int {
    // SAFETY: no memory is involved.
    unsafe { libc::dup2(fd, to) }
}

/// glibc's `close_range(first, last, flags)`.
pub fn close_range(first: c_uint, last: c_uint, flags: c_int) -> c_int {
    // SAFETY: no memory is involved.
    unsafe { libc::close_range(first, last, flags) }
}

/// `lockf(fd, cmd, 0)`.
pub fn lockf(fd: c_int, cmd: c_int) -> c_int {
    // SAFETY: no memory is involved.
    unsafe { libc::lockf(fd, cmd, 0) }
}

/// glibc's `realpath(path, buf)` with a `PATH_MAX` buffer: `None` with errno set if it
/// fails.
pub fn realpath(path: &[u8]) -> Option<Vec<u8>> {
    let p = cstring(path);
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: buf has PATH_MAX bytes, as realpath requires; it writes a NUL-terminated
    // string on success.
    unsafe {
        if libc::realpath(p.as_ptr(), buf.as_mut_ptr().cast()).is_null() { None } else { bytes(buf.as_ptr().cast()) }
    }
}

/// `sysconf(name)`.
pub fn sysconf(name: c_int) -> c_long {
    // SAFETY: no memory is involved.
    unsafe { libc::sysconf(name) }
}

/// `uname()`'s release, or `None` if it fails.
pub fn uname_release() -> Option<Vec<u8>> {
    // SAFETY: u is written by uname; release is NUL-terminated within it.
    unsafe {
        let mut u: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut u) == 0 { bytes(u.release.as_ptr()) } else { None }
    }
}

// --- stdio streams ---

/// A glibc `FILE *` opened for reading.
#[derive(Debug)]
pub struct CFile(*mut libc::FILE);

impl CFile {
    /// `fopen(path, "r")`: errno is set if it fails.
    pub fn open(path: &[u8]) -> Option<CFile> {
        let p = cstring(path);
        // SAFETY: both arguments are valid C strings.
        let f = unsafe { libc::fopen(p.as_ptr(), c"r".as_ptr()) };
        if f.is_null() { None } else { Some(CFile(f)) }
    }

    /// `fgets(buf, size, f)` into a buffer of `size` bytes: what it read, up to the first
    /// NUL (what `strlen()` would see), or `None` at the end or on an error.
    pub fn gets(&mut self, size: usize) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; size];
        // SAFETY: buf has size bytes; fgets NUL-terminates what it writes.
        unsafe {
            if libc::fgets(buf.as_mut_ptr().cast(), size as c_int, self.0).is_null() {
                None
            } else {
                bytes(buf.as_ptr().cast())
            }
        }
    }

    /// `ferror(f)`.
    pub fn error(&self) -> bool {
        // SAFETY: self.0 is an open stream.
        unsafe { libc::ferror(self.0) != 0 }
    }
}

impl Drop for CFile {
    fn drop(&mut self) {
        // SAFETY: self.0 is an open stream, closed once.
        unsafe { libc::fclose(self.0) };
    }
}

// --- Mount tables ---

/// One `getmntent()` entry.
#[derive(Debug, Clone)]
pub struct MntEnt {
    pub fsname: Vec<u8>,
    pub dir: Vec<u8>,
    pub type_: Vec<u8>,
    pub opts: Vec<u8>,
}

/// A mount table opened with `setmntent(path, "r")`, read with `getmntent()` and closed
/// with `endmntent()`.
#[derive(Debug)]
pub struct MntFile(*mut libc::FILE);

impl MntFile {
    /// `setmntent(path, "r")`: errno is set if it fails.
    pub fn open(path: &[u8]) -> Option<MntFile> {
        let p = cstring(path);
        // SAFETY: both arguments are valid C strings.
        let f = unsafe { libc::setmntent(p.as_ptr(), c"r".as_ptr()) };
        if f.is_null() { None } else { Some(MntFile(f)) }
    }

    /// `getmntent(f)`.
    pub fn next_entry(&mut self) -> Option<MntEnt> {
        // SAFETY: self.0 is an open stream; the entry's strings are in glibc's static
        // buffer, copied at once.
        unsafe {
            let e = libc::getmntent(self.0);
            if e.is_null() {
                return None;
            }
            Some(MntEnt {
                fsname: bytes((*e).mnt_fsname).unwrap_or_default(),
                dir: bytes((*e).mnt_dir).unwrap_or_default(),
                type_: bytes((*e).mnt_type).unwrap_or_default(),
                opts: bytes((*e).mnt_opts).unwrap_or_default(),
            })
        }
    }
}

impl Drop for MntFile {
    fn drop(&mut self) {
        // SAFETY: self.0 is an open stream, closed once.
        unsafe { libc::endmntent(self.0) };
    }
}

/// `struct mnt_id_req` of the kernel headers hydra builds with (`MNT_ID_REQ_SIZE_VER1`).
#[repr(C)]
#[derive(Debug, Default)]
struct MntIdReq {
    size: u32,
    spare: u32,
    mnt_id: u64,
    param: u64,
    mnt_ns_id: u64,
}

const SYS_LISTMOUNT: c_long = 458;
const SYS_STATMOUNT: c_long = 457;
pub const LSMT_ROOT: u64 = u64::MAX;
pub const STATMOUNT_FS_TYPE: u64 = 0x20;
/// `sizeof(struct statmount)`: where its strings start.
const STATMOUNT_STR: usize = 512;

/// `listmount(&req, ids, max, 0)` with `req.mnt_id` and `req.param` as given: the ids,
/// or `Err(errno)`.
pub fn listmount(mnt_id: u64, last: u64, max: usize) -> Result<Vec<u64>, c_int> {
    let req = MntIdReq { size: size_of::<MntIdReq>() as u32, mnt_id, param: last, ..Default::default() };
    let mut ids = vec![0u64; max];
    // SAFETY: req is a valid request; ids has room for max ids.
    let n = unsafe { libc::syscall(SYS_LISTMOUNT, &req as *const MntIdReq, ids.as_mut_ptr(), max, 0) };
    if n == -1 {
        return Err(errno());
    }
    ids.truncate(n as usize);
    Ok(ids)
}

/// `statmount(&req, buf, bufsize, 0)` for `STATMOUNT_FS_TYPE`: the file system type if
/// the result has one (`Ok(None)` if not), or `Err(errno)`.
pub fn statmount_fs_type(mnt_id: u64, bufsize: usize) -> Result<Option<Vec<u8>>, c_int> {
    let req = MntIdReq { size: size_of::<MntIdReq>() as u32, mnt_id, param: STATMOUNT_FS_TYPE, ..Default::default() };
    let mut buf = vec![0u8; bufsize];
    // SAFETY: req is a valid request; buf has bufsize bytes.
    let r = unsafe { libc::syscall(SYS_STATMOUNT, &req as *const MntIdReq, buf.as_mut_ptr(), bufsize, 0) };
    if r != 0 {
        return Err(errno());
    }
    let mask = u64::from_ne_bytes(buf[8..16].try_into().expect("8 bytes"));
    if mask & STATMOUNT_FS_TYPE == 0 {
        return Ok(None);
    }
    let off = STATMOUNT_STR + u32::from_ne_bytes(buf[36..40].try_into().expect("4 bytes")) as usize;
    let s = buf.get(off..).unwrap_or_default();
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    Ok(Some(s[..end].to_vec()))
}

// --- Mounting ---

/// `mount(source, target, type, flags, data)`.
pub fn mount(source: &[u8], target: &[u8], fstype: &[u8], flags: c_ulong, data: Option<&[u8]>) -> c_int {
    let (s, t, f) = (cstring(source), cstring(target), cstring(fstype));
    let d = data.map(cstring);
    // SAFETY: all strings are valid C strings; data is null or one.
    unsafe {
        libc::mount(
            s.as_ptr(),
            t.as_ptr(),
            f.as_ptr(),
            flags,
            d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr().cast::<c_void>()),
        )
    }
}

/// `umount2(target, flags)`.
pub fn umount2(target: &[u8], flags: c_int) -> c_int {
    let t = cstring(target);
    // SAFETY: t is a valid C string.
    unsafe { libc::umount2(t.as_ptr(), flags) }
}

// --- Processes and signals ---

/// `fork()`.
pub fn fork() -> pid_t {
    // SAFETY: the programs are single-threaded; the child only runs code that is safe
    // after fork in a single-threaded process.
    unsafe { libc::fork() }
}

/// `waitpid(pid, &status, options)`: the result and the status.
pub fn waitpid(pid: pid_t, options: c_int) -> (pid_t, c_int) {
    let mut st: c_int = 0;
    // SAFETY: st is a valid out-pointer.
    let r = unsafe { libc::waitpid(pid, &mut st, options) };
    (r, st)
}

/// `execle(path, args..., NULL, envp)` with an empty environment (`{ NULL }`): returns
/// only if it fails.
pub fn execle_noenv(path: &[u8], args: &[&[u8]]) {
    let p = cstring(path);
    let a: Vec<CString> = args.iter().map(|a| cstring(a)).collect();
    let mut argv: Vec<*const c_char> = a.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    let envp: [*const c_char; 1] = [std::ptr::null()];
    // SAFETY: argv and envp are NULL-terminated arrays of valid C strings. execle with
    // its arguments spread is execve with these arrays.
    unsafe { libc::execve(p.as_ptr(), argv.as_ptr(), envp.as_ptr()) };
}

/// `execl(path, args..., NULL)`: with the current environment; returns only if it
/// fails.
pub fn execl(path: &[u8], args: &[&[u8]]) {
    let p = cstring(path);
    let a: Vec<CString> = args.iter().map(|a| cstring(a)).collect();
    let mut argv: Vec<*const c_char> = a.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    // SAFETY: argv is a NULL-terminated array of valid C strings. execl with its
    // arguments spread is execv with this array.
    unsafe { libc::execv(p.as_ptr(), argv.as_ptr()) };
}

/// A signal set.
#[derive(Clone, Copy)]
pub struct SigSet(libc::sigset_t);

impl std::fmt::Debug for SigSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigSet")
    }
}

impl SigSet {
    /// `sigemptyset()`.
    pub fn empty() -> SigSet {
        // SAFETY: s is initialized by sigemptyset.
        unsafe {
            let mut s: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut s);
            SigSet(s)
        }
    }

    /// `sigfillset()`.
    pub fn full() -> SigSet {
        // SAFETY: s is initialized by sigfillset.
        unsafe {
            let mut s: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut s);
            SigSet(s)
        }
    }

    /// `sigaddset()`.
    pub fn add(&mut self, sig: c_int) {
        // SAFETY: self.0 is an initialized set.
        unsafe { libc::sigaddset(&mut self.0, sig) };
    }
}

/// `sigprocmask(how, set, &old)`: the old mask, or `None` with errno set.
pub fn sigprocmask(how: c_int, set: &SigSet) -> Option<SigSet> {
    // SAFETY: both sets are valid; old is written by sigprocmask.
    unsafe {
        let mut old: libc::sigset_t = std::mem::zeroed();
        if libc::sigprocmask(how, &set.0, &mut old) == 0 { Some(SigSet(old)) } else { None }
    }
}

/// `sigprocmask(how, set, NULL)`.
pub fn sigprocmask_noold(how: c_int, set: &SigSet) -> c_int {
    // SAFETY: set is a valid set; no old set is asked for.
    unsafe { libc::sigprocmask(how, &set.0, std::ptr::null_mut()) }
}

/// `clone(fn, stack, CLONE_NEWNS, arg)` with a 64 KiB stack (half of C's 128 KiB
/// buffer, as it uses), running `f` in the child; the child exits with what `f`
/// returns. -1 with errno set if it fails.
pub fn clone_newns(f: &mut dyn FnMut() -> c_int) -> pid_t {
    extern "C" fn trampoline(arg: *mut c_void) -> c_int {
        // SAFETY: arg is the &mut &mut dyn FnMut passed below, valid in the child's
        // copy of the parent's memory.
        let f = unsafe { &mut *(arg as *mut &mut dyn FnMut() -> c_int) };
        f()
    }
    let mut stack = vec![0u8; 131072];
    let top = (stack.as_mut_ptr() as usize + stack.len() / 2) & !15;
    let mut f: &mut dyn FnMut() -> c_int = f;
    // SAFETY: the stack is valid memory the child (a copy of this process, without
    // CLONE_VM) runs on; the argument is a pointer to f, which outlives the call.
    unsafe {
        libc::clone(
            trampoline,
            top as *mut c_void,
            libc::CLONE_NEWNS,
            (&mut f as *mut &mut dyn FnMut() -> c_int).cast(),
        )
    }
}

// --- Sockets ---

/// `sendmsg(sock, msg, 0)` of one zero byte carrying `fd` (`SCM_RIGHTS`), retried on
/// EINTR as C does: what sendmsg returned (errno set if -1).
pub fn send_fd(sock: c_int, fd: c_int) -> isize {
    // SAFETY: the message and its control buffer are built here, sized with CMSG_SPACE;
    // all pointers are to locals that outlive the call.
    unsafe {
        let space = libc::CMSG_SPACE(size_of::<c_int>() as u32) as usize;
        let mut cbuf = vec![0usize; space / size_of::<usize>()];
        let mut sendchar: u8 = 0;
        let mut vec = libc::iovec { iov_base: (&mut sendchar as *mut u8).cast(), iov_len: 1 };
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_control = cbuf.as_mut_ptr().cast();
        msg.msg_controllen = space;
        let c = libc::CMSG_FIRSTHDR(&msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(size_of::<c_int>() as u32) as usize;
        *(libc::CMSG_DATA(c) as *mut c_int) = fd;
        msg.msg_controllen = (*c).cmsg_len;
        msg.msg_name = std::ptr::null_mut();
        msg.msg_namelen = 0;
        msg.msg_iov = &mut vec;
        msg.msg_iovlen = 1;
        msg.msg_flags = 0;
        loop {
            let r = libc::sendmsg(sock, &msg, 0);
            if r == -1 && errno() == libc::EINTR {
                continue;
            }
            return r;
        }
    }
}

/// `recv(sock, buf, 16, 0)`.
pub fn recv16(sock: c_int) -> isize {
    let mut buf = [0u8; 16];
    // SAFETY: buf has 16 bytes.
    unsafe { libc::recv(sock, buf.as_mut_ptr().cast(), buf.len(), 0) }
}

// --- Parsing, with glibc's own functions ---

/// `sscanf(s, "mount_max = %i", &n) == 1`: `n`.
pub fn sscanf_mount_max(s: &[u8]) -> Option<c_int> {
    let c = cstring(s);
    let mut n: c_int = 0;
    // SAFETY: the format takes one int pointer, given.
    let r = unsafe { libc::sscanf(c.as_ptr(), c"mount_max = %i".as_ptr(), &mut n as *mut c_int) };
    if r == 1 { Some(n) } else { None }
}

/// `sscanf(s, "%u.%u", &a, &b) == 2`: `(a, b)`.
pub fn sscanf_u_dot_u(s: &[u8]) -> Option<(c_uint, c_uint)> {
    let c = cstring(s);
    let (mut a, mut b): (c_uint, c_uint) = (0, 0);
    // SAFETY: the format takes two unsigned pointers, given.
    let r = unsafe { libc::sscanf(c.as_ptr(), c"%u.%u".as_ptr(), &mut a as *mut c_uint, &mut b as *mut c_uint) };
    if r == 2 { Some((a, b)) } else { None }
}

/// `strtol(s, &end, 10)` with errno cleared first: the value, the number of bytes
/// parsed, and errno afterward.
pub fn strtol10(s: &[u8]) -> (c_long, usize, c_int) {
    let c = cstring(s);
    let mut end: *mut c_char = std::ptr::null_mut();
    set_errno(0);
    // SAFETY: c is a valid C string; end is set to a pointer into it.
    let v = unsafe { libc::strtol(c.as_ptr(), &mut end, 10) };
    let e = errno();
    (v, end as usize - c.as_ptr() as usize, e)
}

// --- Option parsing ---

#[repr(C)]
struct COption {
    name: *const c_char,
    has_arg: c_int,
    flag: *mut c_int,
    val: c_int,
}

unsafe extern "C" {
    fn getopt_long(
        argc: c_int,
        argv: *const *mut c_char,
        optstring: *const c_char,
        longopts: *const COption,
        longindex: *mut c_int,
    ) -> c_int;
    static mut optarg: *mut c_char;
    static mut optind: c_int;
}

/// A long option: name, whether it takes an argument, and the value it returns.
#[derive(Debug, Clone, Copy)]
pub struct LongOpt {
    pub name: &'static str,
    pub has_arg: bool,
    pub val: u8,
}

/// glibc's `getopt_long()` over a copy of `argv` (which it permutes, as in C).
pub struct Getopt {
    _args: Vec<CString>,
    argv: Vec<*mut c_char>,
    opts: CString,
    _names: Vec<CString>,
    longopts: Vec<COption>,
}

impl std::fmt::Debug for Getopt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Getopt")
    }
}

impl Getopt {
    pub fn new(args: &[Vec<u8>], opts: &str, long: &[LongOpt]) -> Getopt {
        let args: Vec<CString> = args.iter().map(|a| cstring(a)).collect();
        let mut argv: Vec<*mut c_char> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
        argv.push(std::ptr::null_mut());
        let names: Vec<CString> = long.iter().map(|l| cstring(l.name.as_bytes())).collect();
        let mut longopts: Vec<COption> = long
            .iter()
            .zip(&names)
            .map(|(l, n)| COption {
                name: n.as_ptr(),
                has_arg: c_int::from(l.has_arg),
                flag: std::ptr::null_mut(),
                val: c_int::from(l.val),
            })
            .collect();
        longopts.push(COption { name: std::ptr::null(), has_arg: 0, flag: std::ptr::null_mut(), val: 0 });
        Getopt { _args: args, argv, opts: cstring(opts.as_bytes()), _names: names, longopts }
    }

    /// The next option and its argument, or `None` at the end (`-1`).
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<(c_int, Option<Vec<u8>>)> {
        let argc = (self.argv.len() - 1) as c_int;
        // SAFETY: argv is a NULL-terminated array of pointers to strings owned by self
        // (getopt_long only permutes the pointers); opts and longopts are valid and
        // terminated. optarg points into one of those strings.
        unsafe {
            let c =
                getopt_long(argc, self.argv.as_ptr(), self.opts.as_ptr(), self.longopts.as_ptr(), std::ptr::null_mut());
            if c == -1 {
                return None;
            }
            Some((c, bytes(optarg)))
        }
    }

    /// `optind`.
    pub fn optind(&self) -> usize {
        // SAFETY: reading glibc's global; single-threaded.
        unsafe { optind as usize }
    }

    /// `argv[i]` as permuted.
    pub fn arg(&self, i: usize) -> Vec<u8> {
        // SAFETY: i < argc; the pointer is to a string owned by self.
        unsafe { bytes(self.argv[i]) }.unwrap_or_default()
    }
}
