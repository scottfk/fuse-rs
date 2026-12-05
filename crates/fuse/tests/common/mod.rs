//! Differential test harness: run the C program and the port in identical sandboxes
//! and compare everything observable, real FUSE mounts included.
//!
//! # The sandbox
//!
//! Each run gets a fresh directory `T` under `target/difftest/<case>/<impl>`, bound onto
//! `target/difftest/.root` inside the sandbox so both implementations see the same paths
//! (`@T@` in a case stands for it). The sandbox has new user, mount, network, pid, UTS
//! and IPC namespaces. Ids are mapped with `newuidmap`/`newgidmap` and the invoking
//! user's subordinate ranges: id 0 is the invoking user and ids 1-65536 the first
//! subordinate ids, so there is a real root, and other users (alice is 1000, bob 1001)
//! to run the programs as. A user namespace may mount FUSE file systems, so the
//! programs make real mounts.
//!
//! Inside, a shell runs as pid 1, with SIGPIPE at its default (the test runner ignores
//! it). It mounts `/proc` and a tmpfs on `/run` with an empty `/run/mount/utab` (hydra
//! has one, and with it `fusermount3` records its mounts through `/bin/mount -f`), and
//! makes `/etc` a tmpfs of links to the host's files, with `passwd`, `group` and
//! `fuse.conf` real files: the fixtures in `tests/fixtures/`, or the case's own.
//! `/etc/mtab` is the host's link to `/proc/self/mounts` unless the case replaces it.
//!
//! The program is copied to `T/x/fusermount3` with the case's owner and mode (setuid
//! works: the file system isn't `nosuid`, and the owner is mapped) and bound onto
//! `/usr/bin/fusermount3`, where libfuse looks for it. A case runs it through
//! `fusedrv`, which stands in for libfuse (the socket in `_FUSE_COMMFD`, and receiving
//! the descriptor), as root or through `runas` as another user, under `strace -ff`
//! (strace runs as root in the namespace, so a setuid program keeps its privileges).
//!
//! What's compared: the exit status, stdout, stderr, what came back over the socket,
//! the mounts that appeared or went away, the mount bookkeeping files (`/etc/mtab` if
//! it's a file, `/run/mount/utab`, `/etc/mtab.fuselock`), the output of the case's
//! `post` commands, and the system calls (normalized; `/bin/mount` and `/bin/umount`
//! are followed only to their exec).
//!
//! The C programs come from `$FUSE_REFERENCE` (a source tree with a meson build in
//! `build/`), by default `../fuse` (tools/build-reference.sh builds it there).

#![allow(dead_code)]

use std::ffi::{CString, c_char, c_int};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn workspace_dir() -> PathBuf {
    manifest_dir().join("../..").canonicalize().unwrap()
}

/// The C reference tree.
pub fn reference_dir() -> PathBuf {
    std::env::var_os("FUSE_REFERENCE").map_or_else(|| workspace_dir().join("../fuse"), PathBuf::from)
}

/// A program of the reference's build.
pub fn reference_binary(prog: &str) -> PathBuf {
    let p = reference_dir().join("build/util").join(prog);
    assert!(p.exists(), "no C reference at {} (run tools/build-reference.sh)", p.display());
    p
}

/// The port's program.
pub fn rust_binary(prog: &str) -> PathBuf {
    let p = match prog {
        "fusermount3" => env!("CARGO_BIN_EXE_fusermount3"),
        "mount.fuse3" => env!("CARGO_BIN_EXE_mount_fuse3"),
        p => panic!("unknown program {p}"),
    };
    PathBuf::from(p)
}

/// Build a C helper once into target/difftest/.tools, from `src` (relative to the
/// crate).
fn build_tool(name: &str, src: &str, flags: &[&str]) -> PathBuf {
    let dir = workspace_dir().join("target/difftest/.tools");
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(name);
    let tmp = dir.join(format!("{name}.{}", std::process::id()));
    let st = Command::new("cc")
        .args(["-O2", "-Wall"])
        .args(flags)
        .arg("-o")
        .arg(&tmp)
        .arg(manifest_dir().join(src))
        .status()
        .expect("cc");
    assert!(st.success(), "building {name} failed");
    std::fs::rename(&tmp, &out).unwrap();
    out
}

/// tests/tools/runas.c.
pub fn runas() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| build_tool("runas", "tests/tools/runas.c", &[])).clone()
}

/// `tests/tools/secbits.c`.
pub fn secbits() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| build_tool("secbits", "tests/tools/secbits.c", &[])).clone()
}

/// `tests/tools/argv0.c`.
pub fn argv0() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| build_tool("argv0", "tests/tools/argv0.c", &[])).clone()
}

/// `tests/tools/sigign.c`.
pub fn sigign() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| build_tool("sigign", "tests/tools/sigign.c", &[])).clone()
}

/// `tests/tools/rlimit.c`.
pub fn rlimit() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| build_tool("rlimit", "tests/tools/rlimit.c", &[])).clone()
}

/// `tests/tools/dropbnd.c`.
pub fn dropbnd() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| build_tool("dropbnd", "tests/tools/dropbnd.c", &[])).clone()
}

/// `tests/tools/fusedrv.c`.
pub fn fusedrv() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| build_tool("fusedrv", "tests/tools/fusedrv.c", &[])).clone()
}

/// Where every run's `T` appears inside its sandbox.
pub fn fixed_root() -> PathBuf {
    let p = workspace_dir().join("target/difftest/.root");
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// A fixture from tests/fixtures.
pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(manifest_dir().join("tests/fixtures").join(name)).unwrap()
}

/// The files of `/etc` a case starts from.
pub const ETC_FILES: &[&str] = &["passwd", "group", "fuse.conf"];

/// Who runs the program.
#[derive(Debug, Clone)]
pub struct User {
    pub uid: u32,
    pub gid: u32,
    pub groups: Vec<u32>,
}

/// One test case.
#[derive(Debug, Clone)]
pub struct Case {
    pub name: String,
    /// `fusermount3` or `mount.fuse3`.
    pub prog: String,
    /// The name it's installed (and run) as: `prog`, or for `mount.fuse3` a
    /// `mount.fuse.<type>` name.
    pub installed_as: String,
    /// Run through `fusedrv` (`fusermount3`'s cases).
    pub use_drv: bool,
    pub args: Vec<String>,
    /// `/etc` files that replace the fixtures (`None` removes one).
    pub etc: Vec<(String, Option<Vec<u8>>)>,
    /// Shell lines run before the program starts (as root, in the sandbox).
    pub setup: Vec<String>,
    /// Shell lines run after it; their output is compared.
    pub post: Vec<String>,
    /// The program's owner and mode (`0:0 755`, `0:0 4755`).
    pub owner: String,
    pub mode: String,
    /// Run as this user (through `runas`), or as root.
    pub user: Option<User>,
    pub stdin: Vec<u8>,
    /// The program's environment (`NAME=value`); `PATH` and `LANG` are set otherwise.
    pub env: Vec<String>,
    /// `fusedrv` options (`-n`, `-e VALUE`, `-c FD`, `-C FDS`).
    pub drv: Vec<String>,
    /// Files under `T` (relative path, contents), written before the run.
    pub files: Vec<(String, Vec<u8>)>,
    /// Shell commands run in the program's subshell just before it (`ulimit -n 10`).
    pub pre: Vec<String>,
    /// Run without strace.
    pub no_trace: bool,
    /// Signals ignored just before the program, through `sigign`.
    pub sig_ignore: Vec<i32>,
    /// Resource limits set just before the program (`nofile=5,fsize=0`), through
    /// `rlimit`, so they don't apply to the tools around it.
    pub rlimits: Option<String>,
    /// Run the program with this `argv[0]` (`--none`: with an empty `argv`), through
    /// `argv0`.
    pub argv0: Option<String>,
    /// Capabilities (numbers) dropped from the bounding set first, through `dropbnd`.
    pub drop_bounding: Vec<u32>,
    /// Run this command (as the case's user, without `fusedrv`) instead of the
    /// program; `@REF@` is the reference tree. For real libfuse file systems, which
    /// run `/usr/bin/fusermount3` themselves.
    pub command: Option<Vec<String>>,
}

impl Case {
    pub fn new(name: &str, args: &[&str]) -> Case {
        Case {
            name: name.to_string(),
            prog: "fusermount3".into(),
            installed_as: "fusermount3".into(),
            use_drv: true,
            args: args.iter().map(|s| s.to_string()).collect(),
            etc: Vec::new(),
            setup: vec!["mkdir -p @T@/mnt".into()],
            post: Vec::new(),
            owner: "0:0".into(),
            mode: "755".into(),
            user: None,
            stdin: Vec::new(),
            env: Vec::new(),
            drv: Vec::new(),
            files: Vec::new(),
            pre: Vec::new(),
            no_trace: false,
            drop_bounding: Vec::new(),
            argv0: None,
            rlimits: None,
            sig_ignore: Vec::new(),
            command: None,
        }
    }

    /// A `mount.fuse3` case: run directly (not through `fusedrv`), as root, with
    /// `T/fs` (tests/fixtures/fakefs) to stand in for a file system program.
    pub fn mount_fuse(name: &str, args: &[&str]) -> Case {
        let mut c = Case::new(name, args);
        c.prog = "mount.fuse3".into();
        c.installed_as = "mount.fuse3".into();
        c.use_drv = false;
        // Copied in the sandbox: a file written by the test process may be open for
        // writing in a parallel test's fork() for a moment, and exec fails with ETXTBSY.
        c.files.push(("fs.in".into(), fixture("fakefs")));
        c.setup.push("cp @T@/fs.in @T@/fs && chmod 755 @T@/fs".into());
        // The shell finds the file system program, `fs` here, on PATH.
        c.env("PATH=@T@:/usr/sbin:/usr/bin:/sbin:/bin")
    }

    /// Ignore these signals just before the program.
    pub fn sig_ignore(mut self, sigs: &[i32]) -> Case {
        self.sig_ignore = sigs.to_vec();
        self
    }

    /// Limit resources just before the program (`nofile=5,fsize=0`).
    pub fn rlimit(mut self, limits: &str) -> Case {
        self.rlimits = Some(limits.to_string());
        self
    }

    /// Run with this `argv[0]`, or `--none` for an empty `argv`.
    pub fn argv0(mut self, name: &str) -> Case {
        self.argv0 = Some(name.to_string());
        self
    }

    /// Drop these capabilities from the bounding set before running.
    pub fn drop_bounding(mut self, caps: &[u32]) -> Case {
        self.drop_bounding = caps.to_vec();
        self
    }

    /// Install the program as `name` (`mount.fuse.<type>`).
    pub fn installed_as(mut self, name: &str) -> Case {
        self.installed_as = name.to_string();
        self
    }

    /// Run `cmd` (a libfuse file system) instead of the program, untraced.
    pub fn command(mut self, cmd: &[&str]) -> Case {
        self.command = Some(cmd.iter().map(|s| s.to_string()).collect());
        self.no_trace = true;
        self
    }

    /// Installed setuid root and run as `uid:gid`, as a user runs it on hydra.
    pub fn setuid_user(self, uid: u32, gid: u32) -> Case {
        self.installed("0:0", "4755").user(uid, gid, &[])
    }

    /// Run as alice (1000), setuid; `@T@/mnt` is hers.
    pub fn alice(self) -> Case {
        self.setuid_user(1000, 1000).setup("chown 1000:1000 @T@/mnt")
    }

    pub fn pre(mut self, cmd: &str) -> Case {
        self.pre.push(cmd.to_string());
        self
    }

    /// Replace an `/etc` file.
    pub fn etc(mut self, path: &str, contents: &[u8]) -> Case {
        self.etc.push((path.to_string(), Some(contents.to_vec())));
        self
    }

    /// Remove an `/etc` file.
    pub fn no_etc(mut self, path: &str) -> Case {
        self.etc.push((path.to_string(), None));
        self
    }

    pub fn setup(mut self, line: &str) -> Case {
        self.setup.push(line.to_string());
        self
    }

    pub fn post(mut self, line: &str) -> Case {
        self.post.push(line.to_string());
        self
    }

    /// Install the program with this owner and mode.
    pub fn installed(mut self, owner: &str, mode: &str) -> Case {
        self.owner = owner.to_string();
        self.mode = mode.to_string();
        self
    }

    /// Run as `uid:gid`, with supplementary groups.
    pub fn user(mut self, uid: u32, gid: u32, groups: &[u32]) -> Case {
        self.user = Some(User { uid, gid, groups: groups.to_vec() });
        self
    }

    pub fn stdin(mut self, s: &[u8]) -> Case {
        self.stdin = s.to_vec();
        self
    }

    pub fn env(mut self, kv: &str) -> Case {
        self.env.push(kv.to_string());
        self
    }

    /// A `fusedrv` option.
    pub fn drv(mut self, opts: &[&str]) -> Case {
        self.drv.extend(opts.iter().map(|s| s.to_string()));
        self
    }

    /// A file at `T/path` (`@T@/path` in the sandbox).
    pub fn file(mut self, path: &str, contents: &[u8]) -> Case {
        self.files.push((path.to_string(), contents.to_vec()));
        self
    }

    pub fn no_trace(mut self) -> Case {
        self.no_trace = true;
        self
    }

    /// Mount `@T@/<dir>` before the run, as `uid` (through the C reference, setuid),
    /// with these options; the file system process is gone (the connection is
    /// aborted), as after a crash.
    pub fn mounted(self, uid: u32, dir: &str, opts: &str) -> Case {
        let who = if uid == 0 { String::new() } else { format!("\"$R/bin/runas\" {uid} {uid} - ") };
        self.setup(&format!("mkdir -p @T@/{dir} && chown {uid}:{uid} @T@/{dir}")).setup(&format!(
            "\"$R/bin/fusedrv\" /dev/null -- {who}\"$R/x/ref-fusermount3\" -o {} @T@/{dir} || echo setup-mount-failed",
            q(opts)
        ))
    }
}

/// Everything a run produced, normalized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub status: String,
    pub stdout: String,
    pub stderr: String,
    /// What came back over the socket.
    pub report: String,
    /// The mounts that appeared (`+`) or went away (`-`).
    pub mounts: String,
    /// The bookkeeping files afterward.
    pub files: String,
    /// What the `post` commands printed.
    pub post: String,
    /// The system calls, per process.
    pub ops: String,
}

fn cstr(s: impl AsRef<[u8]>) -> CString {
    CString::new(s.as_ref().to_vec()).unwrap()
}

fn path_c(p: &Path) -> CString {
    cstr(p.to_str().unwrap())
}

/// The invoking user's first subordinate id, from /etc/subuid or /etc/subgid.
fn subordinate(file: &str, name: &str, id: u32) -> u32 {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    for line in text.lines() {
        let f: Vec<&str> = line.split(':').collect();
        if f.len() == 3 && (f[0] == name || f[0] == id.to_string()) && f[2].parse::<u32>().unwrap_or(0) >= 65536 {
            return f[1].parse().unwrap();
        }
    }
    panic!("no subordinate range of 65536 ids for {name} in {file}: the sandbox needs one");
}

fn pipe() -> (c_int, c_int) {
    let mut fds = [0 as c_int; 2];
    // SAFETY: fds has room for two ints.
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    (fds[0], fds[1])
}

/// fork(); the child enters new user, mount, network, pid, UTS and IPC namespaces,
/// makes the binds, and forks pid 1 of the new pid namespace, which execs
/// `sh -c script`. The child exits with pid 1's status. Returns the child's pid.
///
/// Both the child and pid 1 have a parent-death signal of SIGKILL, so the sandbox
/// can't outlive the test.
fn spawn_in_sandbox(binds: &[(CString, CString)], script: &str, stdio: [c_int; 3]) -> u32 {
    // SAFETY: getuid/getgid have no preconditions.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let name = std::env::var("USER").unwrap_or_default();
    let subuid = subordinate("/etc/subuid", &name, uid);
    let subgid = subordinate("/etc/subgid", &name, gid);

    let sh = cstr("/bin/sh");
    let argv_s = [cstr("sh"), cstr("-c"), cstr(script)];
    let mut argv: Vec<*const c_char> = argv_s.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    let envp_s = [cstr("PATH=/usr/sbin:/usr/bin:/sbin:/bin"), cstr("LC_ALL=C")];
    let mut envp: Vec<*const c_char> = envp_s.iter().map(|a| a.as_ptr()).collect();
    envp.push(std::ptr::null());
    let (up_r, up_w) = pipe();
    let (go_r, go_w) = pipe();
    let root = cstr("/");
    let host = b"fusetest";
    // SAFETY: getpid has no preconditions.
    let parent = unsafe { libc::getpid() };

    // SAFETY: between fork and exec the child only makes async-signal-safe system calls
    // on memory prepared above, then execs or _exits.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork failed");
    if pid == 0 {
        // SAFETY: as above.
        unsafe {
            libc::close(go_w);
            libc::close(up_r);
            let flags = libc::CLONE_NEWUSER
                | libc::CLONE_NEWNS
                | libc::CLONE_NEWNET
                | libc::CLONE_NEWPID
                | libc::CLONE_NEWUTS
                | libc::CLONE_NEWIPC;
            if libc::unshare(flags) != 0 {
                libc::_exit(120);
            }
            libc::write(up_w, b"u".as_ptr().cast(), 1);
            let mut b = [0u8; 1];
            if libc::read(go_r, b.as_mut_ptr().cast(), 1) != 1 {
                libc::_exit(121);
            }
            let none = std::ptr::null::<c_char>();
            if libc::mount(none, root.as_ptr(), none, libc::MS_REC | libc::MS_PRIVATE, std::ptr::null()) != 0 {
                libc::_exit(122);
            }
            for (src, dst) in binds {
                if libc::mount(src.as_ptr(), dst.as_ptr(), none, libc::MS_BIND | libc::MS_REC, std::ptr::null()) != 0 {
                    libc::_exit(123);
                }
            }
            if libc::setgid(0) != 0 || libc::setuid(0) != 0 {
                libc::_exit(124);
            }
            if libc::sethostname(host.as_ptr().cast(), host.len()) != 0 {
                libc::_exit(130);
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 || libc::getppid() != parent {
                libc::_exit(128);
            }
            let init = libc::fork();
            if init < 0 {
                libc::_exit(125);
            }
            if init == 0 {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    libc::_exit(129);
                }
                // The test runner ignores SIGPIPE; a raw exec would pass that on.
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
                for (i, fd) in stdio.iter().enumerate() {
                    libc::dup2(*fd, i as c_int);
                }
                libc::execve(sh.as_ptr(), argv.as_ptr(), envp.as_ptr());
                libc::_exit(127);
            }
            libc::close(up_w);
            let mut st: c_int = 0;
            libc::waitpid(init, &mut st, 0);
            libc::_exit(if libc::WIFEXITED(st) { libc::WEXITSTATUS(st) } else { 126 });
        }
    }
    // SAFETY: closing our copies of the child's ends.
    unsafe {
        libc::close(go_r);
        libc::close(up_w);
    }
    let mut b = [0u8; 1];
    // SAFETY: reading one byte into b.
    let n = unsafe { libc::read(up_r, b.as_mut_ptr().cast(), 1) };
    assert_eq!(n, 1, "sandbox child failed before unshare");
    for (tool, host, sub) in [("newuidmap", uid, subuid), ("newgidmap", gid, subgid)] {
        let st = Command::new(tool)
            .arg(pid.to_string())
            .args(["0", &host.to_string(), "1", "1", &sub.to_string(), "65536"])
            .status()
            .unwrap_or_else(|e| panic!("{tool}: {e}"));
        assert!(st.success(), "{tool} failed");
    }
    // SAFETY: writing one byte from a static buffer, then closing.
    unsafe {
        libc::write(go_w, b"g".as_ptr().cast(), 1);
        libc::close(go_w);
        libc::close(up_r);
    }
    pid as u32
}

/// waitpid with a timeout; the status as text.
fn wait(pid: u32, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let mut st: c_int = 0;
        // SAFETY: st is a valid out-pointer.
        let r = unsafe { libc::waitpid(pid as i32, &mut st, libc::WNOHANG) };
        if r == pid as i32 {
            return if libc::WIFEXITED(st) { format!("exit {}", libc::WEXITSTATUS(st)) } else { "killed".into() };
        }
        if Instant::now() > deadline {
            // SAFETY: killing and reaping our own child; its death takes the pid
            // namespace with it.
            unsafe {
                libc::kill(pid as i32, libc::SIGKILL);
                libc::waitpid(pid as i32, &mut st, 0);
            }
            return "timeout".into();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Shell-quote a word.
pub fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The system calls traced.
const TRACE: &str = "execve,open,openat,chdir,fchdir,getcwd,statfs,access,faccessat,faccessat2,newfstatat,\
fstat,lstat,readlink,readlinkat,mount,umount2,setfsuid,setfsgid,setreuid,setuid,setresuid,setresgid,umask,\
clone,clone3,wait4,sendmsg,recvfrom,close_range,listmount,statmount,dup2,dup3,fcntl,flock,setsid,\
rt_sigprocmask,uname,close,socket,connect,mkdir,unlink,rename,exit_group,prctl,capget,capset,setgid,\
setgroups";

/// The pid-1 script.
fn script(case: &Case, r: &Path) -> String {
    let ref_dir = reference_dir();
    let at_t = |a: &str| a.replace("@T@", r.to_str().unwrap()).replace("@REF@", ref_dir.to_str().unwrap());
    let args: Vec<String> = case.args.iter().map(|a| q(&at_t(a))).collect();
    let mut env: Vec<String> = vec!["PATH=/usr/sbin:/usr/bin:/sbin:/bin".into()];
    if !case.env.iter().any(|e| e.starts_with("LANG=") || e.starts_with("LC_ALL=")) {
        env.push("LANG=C".into());
    }
    env.extend(case.env.iter().map(|e| at_t(e)));
    let env: Vec<String> = env.iter().map(|e| q(e)).collect();
    let rd = ref_dir.display();
    let rs = r.display();
    let mut s = format!(
        r#"set -u
R={rs}
REF={rd}
mount -t proc proc /proc || exit 90
mount -t tmpfs -o mode=755 tmpfs /run || exit 91
mkdir -p /run/mount && : >/run/mount/utab || exit 92
# /etc: links to the host's files, then the case's own.
mkdir -p "$R/hostetc" && mount --bind /etc "$R/hostetc" || exit 93
mount -t tmpfs -o mode=755 tmpfs /etc || exit 94
for f in "$R"/hostetc/* "$R"/hostetc/.[!.]*; do
  [ -e "$f" ] || [ -L "$f" ] || continue
  if [ -L "$f" ]; then cp -P "$f" /etc/; else ln -s "$f" /etc/; fi
done
for f in passwd group fuse.conf; do rm -f "/etc/$f"; done
(cd "$R/etc" && for f in *; do [ -f "$f" ] || continue; rm -f "/etc/$f" && cp "$f" "/etc/$f" && chmod 644 "/etc/$f" || exit 95; done) || exit 95
mkdir -p "$R/x" && cp "$R/bin/{p}" "$R/x/{n}" && chown {o} "$R/x/{n}" && chmod {m} "$R/x/{n}" || exit 96
cp "$R/bin/ref-{p}" "$R/x/ref-{p}" && chmod 4755 "$R/x/ref-{p}" || exit 96
{bind}cd "$R"
"#,
        p = case.prog,
        n = case.installed_as,
        bind = if case.prog == "fusermount3" {
            "mount --bind \"$R/x/fusermount3\" /usr/bin/fusermount3 || exit 97\n"
        } else {
            ""
        },
        o = case.owner,
        m = case.mode
    );
    for l in &case.setup {
        s.push_str(&at_t(l));
        s.push('\n');
    }
    s.push_str("cat /proc/self/mountinfo >\"$R/out/mi.before\"\n");
    s.push_str(": >\"$R/out/report\"\n");
    let mut cmd = if case.command.is_some() || !case.use_drv {
        String::new()
    } else {
        format!(
            "\"$R/bin/fusedrv\" \"$R/out/report\" {} -- ",
            case.drv.iter().map(|d| q(&at_t(d))).collect::<Vec<_>>().join(" ")
        )
    };
    if !case.drop_bounding.is_empty() {
        let caps: Vec<String> = case.drop_bounding.iter().map(|c| c.to_string()).collect();
        cmd.push_str(&format!("\"$R/bin/dropbnd\" {} ", caps.join(",")));
    }
    if !case.no_trace {
        cmd.push_str(&format!("/usr/bin/strace -ff -qq -y -s 4096 -e trace={TRACE} -o \"$R/out/st/t\" "));
    }
    if let Some(u) = &case.user {
        let groups = if u.groups.is_empty() {
            "-".to_string()
        } else {
            u.groups.iter().map(|g| g.to_string()).collect::<Vec<_>>().join(",")
        };
        cmd.push_str(&format!("\"$R/bin/runas\" {} {} {} ", u.uid, u.gid, groups));
    }
    if !case.sig_ignore.is_empty() {
        let s: Vec<String> = case.sig_ignore.iter().map(|n| n.to_string()).collect();
        cmd.push_str(&format!("\"$R/bin/sigign\" {} ", s.join(",")));
    }
    if let Some(l) = &case.rlimits {
        cmd.push_str(&format!("\"$R/bin/rlimit\" {} ", q(l)));
    }
    if let Some(a) = &case.argv0 {
        cmd.push_str(&format!("\"$R/bin/argv0\" {} ", q(&at_t(a))));
    }
    let pre: String = case.pre.iter().map(|p| format!("{}; ", at_t(p))).collect();
    let (prog, args) = match &case.command {
        Some(c) => (q(&at_t(&c[0])), c[1..].iter().map(|a| q(&at_t(a))).collect::<Vec<_>>()),
        None => (format!("\"$R/x/{}\"", case.installed_as), args),
    };
    s.push_str(&format!(
        r#"mkdir -p "$R/out/st"
(cd / && {pre}env -i {env} {cmd}{prog} {args}) <"$R/stdin" >"$R/out/stdout" 2>"$R/out/stderr"
echo "exit $?" >"$R/out/status"
"#,
        env = env.join(" "),
        args = args.join(" "),
    ));
    s.push_str("(:\n");
    for l in &case.post {
        s.push_str(&at_t(l));
        s.push('\n');
    }
    s.push_str(") >\"$R/out/post\" 2>&1\n");
    s.push_str("cat /proc/self/mountinfo >\"$R/out/mi.after\"\n");
    s.push_str(
        r#"(for f in /etc/mtab /etc/mtab.fuselock /run/mount/utab; do
  if [ -L "$f" ]; then echo "== $f -> $(readlink "$f")"
  elif [ -e "$f" ]; then echo "== $f $(stat -c '%A %u:%g' "$f")"; sed 's/^/   /' "$f"
  fi
done) >"$R/out/files" 2>&1
chown -R 0:0 "$R/out" 2>/dev/null
chmod -R u+rwX "$R/out" 2>/dev/null
exit 0
"#,
    );
    s
}

/// Remove a previous run's directory. Files a sandbox left owned by its other users
/// are given back first, from a sandbox.
fn clean(t: &Path) {
    if !t.exists() || std::fs::remove_dir_all(t).is_ok() {
        return;
    }
    let null = std::fs::File::open("/dev/null").unwrap();
    use std::os::fd::AsRawFd;
    let fd = null.as_raw_fd();
    let script = format!("chown -R 0:0 {p} && chmod -R u+rwX {p}", p = q(t.to_str().unwrap()));
    let pid = spawn_in_sandbox(&[], &script, [fd, fd, fd]);
    wait(pid, Duration::from_secs(30));
    std::fs::remove_dir_all(t).unwrap_or_else(|e| panic!("can't clean {}: {e}", t.display()));
}

fn read(t: &Path, f: &str) -> String {
    String::from_utf8_lossy(&std::fs::read(t.join(f)).unwrap_or_default()).to_string()
}

/// Write `files` under `dir`.
fn write_files(dir: &Path, files: &[(String, Vec<u8>)]) {
    std::fs::create_dir_all(dir).unwrap();
    for (p, c) in files {
        let f = dir.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    }
}

/// A mountinfo line without the mount ids and device numbers: root, mount point,
/// mount options, then after `-` the type, source and super block options.
fn mountinfo_key(line: &str) -> String {
    let f: Vec<&str> = line.split(' ').collect();
    let Some(dash) = f.iter().position(|x| *x == "-") else { return line.to_string() };
    let mut v: Vec<&str> =
        vec![f.get(3).copied().unwrap_or(""), f.get(4).copied().unwrap_or(""), f.get(5).copied().unwrap_or("")];
    v.push("-");
    v.extend(&f[dash + 1..]);
    v.join(" ")
}

/// The mounts that appeared (`+`) and went away (`-`), in mountinfo order.
fn render_mounts(before: &str, after: &str) -> String {
    let b: Vec<String> = before.lines().map(mountinfo_key).collect();
    let a: Vec<String> = after.lines().map(mountinfo_key).collect();
    let mut out = String::new();
    for l in &b {
        if !a.contains(l) {
            out.push_str(&format!("- {l}\n"));
        }
    }
    for l in &a {
        if !b.contains(l) {
            out.push_str(&format!("+ {l}\n"));
        }
    }
    out
}

/// Replace hex addresses (`0x` and 8 or more digits) with `0xADDR`, 64-bit mount ids
/// (10 or more digits) with `MNTID`, and the inode numbers of sockets and pipes
/// (`socket:[N]`) with `I`.
fn normalize_numbers(s: &str) -> String {
    let mut s = s.to_string();
    for kind in ["socket:[", "pipe:["] {
        let mut out = String::with_capacity(s.len());
        let mut rest = s.as_str();
        while let Some(p) = rest.find(kind) {
            out.push_str(&rest[..p + kind.len()]);
            rest = &rest[p + kind.len()..];
            let n = rest.bytes().take_while(u8::is_ascii_digit).count();
            out.push('I');
            rest = &rest[n..];
        }
        out.push_str(rest);
        s = out;
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'0' && b.get(i + 1) == Some(&b'x') {
            let mut j = i + 2;
            while j < b.len() && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j - i - 2 >= 8 {
                out.push_str("0xADDR");
                i = j;
                continue;
            }
        }
        if b[i].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) {
            let mut j = i;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j - i >= 10 {
                out.push_str("MNTID");
                i = j;
                continue;
            }
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

/// The strace logs (`out/st/t.<pid>`), a process at a time in pid order, each line
/// prefixed with the process's index. A process that execs `/bin/mount` or
/// `/bin/umount` is followed only to the exec, one that execs `/bin/sh` (`mount.fuse3`)
/// too, and its descendants (which come after it) not at all; the dynamic loader's
/// calls (the C program and the port link different libraries) are dropped.
fn render_ops(t: &Path, root: &str) -> String {
    let Ok(dir) = std::fs::read_dir(t.join("out/st")) else { return String::new() };
    let mut logs: Vec<(u32, PathBuf)> = dir
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.strip_prefix("t.").and_then(|p| p.parse().ok()).map(|p| (p, e.path()))
        })
        .collect();
    logs.sort();
    // (The reference mount.fuse3 has a RUNPATH of $ORIGIN/../lib, for libfuse in
    // the build tree: the loader's search of it goes too.)
    let loader = |l: &str| {
        l.contains("/etc/ld.so.")
            || (l.contains("/lib") && l.contains(".so"))
            || l.contains("/../lib/")
            || l.starts_with("readlinkat(AT_FDCWD</>, \"/proc/self/exe\"")
    };
    let mut out = String::new();
    'logs: for (i, (_, p)) in logs.iter().enumerate() {
        let text = String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).to_string();
        for line in text.lines() {
            if loader(line) {
                continue;
            }
            let mut line = line.replace(root, "@T@");
            // statfs() results: only the type is the program's business.
            if let (Some(a), Some(b)) = (line.find("{f_type="), line.find("}) = ")) {
                let ty = line[a + 8..].split(',').next().unwrap_or("").to_string();
                line = format!("{}{{f_type={ty}, ...}}{}", &line[..a], &line[b + 1..]);
            }
            out.push_str(&format!("{i} {}\n", normalize_numbers(&line)));
            if line.starts_with("execve(\"/bin/mount\"") || line.starts_with("execve(\"/bin/umount\"") {
                break;
            }
            if line.starts_with("execve(\"/bin/sh\"") {
                break 'logs;
            }
        }
    }
    out
}

/// Run one implementation of the case's program.
pub fn run(case: &Case, label: &str, bin: &Path) -> Outcome {
    let base = workspace_dir().join("target/difftest").join(&case.name);
    let t = base.join(label);
    clean(&t);
    for d in ["bin", "out", "etc"] {
        std::fs::create_dir_all(t.join(d)).unwrap();
    }
    // Hard links, not copies: a copy is open for writing for a moment, and a parallel
    // test's fork() in that moment makes exec fail with ETXTBSY. The sandbox makes its
    // own copy to set the owner and mode.
    let link = |src: &Path, dst: &str| {
        let src = &src.canonicalize().unwrap();
        let d = t.join(dst);
        if std::fs::hard_link(src, &d).is_err() {
            std::fs::copy(src, &d).unwrap();
        }
    };
    link(bin, &format!("bin/{}", case.prog));
    link(&reference_binary(&case.prog), &format!("bin/ref-{}", case.prog));
    link(&runas(), "bin/runas");
    link(&fusedrv(), "bin/fusedrv");
    link(&secbits(), "bin/secbits");
    link(&dropbnd(), "bin/dropbnd");
    link(&argv0(), "bin/argv0");
    link(&rlimit(), "bin/rlimit");
    link(&sigign(), "bin/sigign");
    let mut etc: Vec<(String, Vec<u8>)> = ETC_FILES.iter().map(|f| (f.to_string(), fixture(f))).collect();
    for (f, c) in &case.etc {
        etc.retain(|(g, _)| g != f);
        if let Some(c) = c {
            etc.push((f.clone(), c.clone()));
        }
    }
    write_files(&t.join("etc"), &etc);
    write_files(&t, &case.files);
    std::fs::write(t.join("stdin"), &case.stdin).unwrap();
    let root = fixed_root();
    let binds = vec![(path_c(&t), path_c(&root))];

    let err = std::fs::File::create(t.join("out/sandbox")).unwrap();
    let null = std::fs::File::open("/dev/null").unwrap();
    use std::os::fd::AsRawFd;
    let pid = spawn_in_sandbox(&binds, &script(case, &root), [null.as_raw_fd(), err.as_raw_fd(), err.as_raw_fd()]);
    let st = wait(pid, Duration::from_secs(120));
    assert_eq!(st, "exit 0", "{}/{label}: sandbox {st}:\n{}", case.name, read(&t, "out/sandbox"));

    let root_s = root.to_str().unwrap().to_string();
    let fix = |s: String| s.replace(&root_s, "@T@");
    Outcome {
        status: read(&t, "out/status").trim().to_string(),
        stdout: fix(read(&t, "out/stdout")),
        stderr: fix(read(&t, "out/stderr")),
        report: fix(read(&t, "out/report")),
        mounts: fix(render_mounts(&read(&t, "out/mi.before"), &read(&t, "out/mi.after"))),
        files: fix(read(&t, "out/files")),
        post: fix(read(&t, "out/post")),
        ops: render_ops(&t, &root_s),
    }
}

/// The C outcome of a case, from `$FUSE_C_CACHE/<case>/` if a previous run saved it
/// there (for mutation testing, where only the port changes between runs).
fn c_outcome(case: &Case) -> Outcome {
    let Some(dir) = std::env::var_os("FUSE_C_CACHE").map(PathBuf::from) else {
        return run(case, "c", &reference_binary(&case.prog));
    };
    // Keyed by everything in the case, so a changed case runs C again.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&format!("{case:?}"), &mut h);
    let d = dir.join(format!("{}-{:016x}", case.name, std::hash::Hasher::finish(&h)));
    let names = ["status", "stdout", "stderr", "report", "mounts", "files", "post", "ops"];
    if d.join("done").exists() {
        let f = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        return Outcome {
            status: f("status"),
            stdout: f("stdout"),
            stderr: f("stderr"),
            report: f("report"),
            mounts: f("mounts"),
            files: f("files"),
            post: f("post"),
            ops: f("ops"),
        };
    }
    let c = run(case, "c", &reference_binary(&case.prog));
    std::fs::create_dir_all(&d).unwrap();
    let v = [&c.status, &c.stdout, &c.stderr, &c.report, &c.mounts, &c.files, &c.post, &c.ops];
    for (n, x) in names.iter().zip(v) {
        std::fs::write(d.join(n), x).unwrap();
    }
    std::fs::write(d.join("done"), "").unwrap();
    c
}

/// Run both and compare; returns the C outcome.
pub fn check(case: Case) -> Outcome {
    let c = c_outcome(&case);
    let r = run(&case, "r", &rust_binary(&case.prog));
    if std::env::var_os("FUSE_DIFF_SHOW").is_some() {
        eprintln!("=== {} ===\n{c:#?}", case.name);
    }
    compare(&case.name, &c, &r);
    c
}

fn compare(name: &str, c: &Outcome, r: &Outcome) {
    if c == r {
        return;
    }
    let mut msg = format!("case {name} differs:\n");
    let mut field = |f: &str, a: &str, b: &str| {
        if a == b {
            return;
        }
        msg.push_str(&format!("--- {f}\n"));
        let (al, bl): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
        let first = al.iter().zip(&bl).position(|(x, y)| x != y).unwrap_or(al.len().min(bl.len()));
        for i in first.saturating_sub(2)..(first + 6).min(al.len().max(bl.len())) {
            let (x, y) = (al.get(i).copied().unwrap_or("<none>"), bl.get(i).copied().unwrap_or("<none>"));
            if x == y {
                msg.push_str(&format!("    {x}\n"));
            } else {
                msg.push_str(&format!("  C {x}\n  R {y}\n"));
            }
        }
    };
    field("status", &c.status, &r.status);
    field("stdout", &c.stdout, &r.stdout);
    field("stderr", &c.stderr, &r.stderr);
    field("report", &c.report, &r.report);
    field("mounts", &c.mounts, &r.mounts);
    field("files", &c.files, &r.files);
    field("post", &c.post, &r.post);
    field("ops", &c.ops, &r.ops);
    panic!("{msg}");
}
